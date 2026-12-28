//! The way into a room, matches, lobbies, the player's saved data and the leaderboards: a real server on this
//! machine, and players whose C# is played by Rust.
#![cfg(not(target_arch = "wasm32"))]

mod common;

use common::{Answer, Fake, Proxy, Server, free_port};
use space3d::platform::ActionMap;
use space3d::prelude::*;
use space3d_db::Db;
use space3d_dotnet_client::Hooks;
use space3d_dotnet_host::{Bridge, BridgePlugin, Reader, Rules, Writer, call};
use space3d_dotnet_schema::{MovementHost, Pose, Protocol, install};
use space3d_dotnet_wire as wire;
use space3d_net::Http;
use space3d_replication::PlayerId;
use space3d_replication::client::{ConnectionState, NetClient};
use space3d_replication::server::PlayerJoined;
use space3d_replication::services::{DeviceCredentials, PlayerServiceClient};
use space3d_server::config::QueueConfig;
use space3d_server::game::{GameDefinition, RecoveryPolicy, RoomSpec};
use space3d_server::gs::room::{PlayerDataLoaded, RoomControl};
use std::ffi::c_void;
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed, Ordering::SeqCst};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The game's description as C# writes it: two floats of input and one replicated struct. `other` gives the struct
/// one more field, as another build of the game has it.
fn protocol(other: bool) -> Arc<Protocol> {
    const U32: u8 = 7;
    const F32: u8 = 10;
    let mut bytes = b"S3NP\x01".to_vec();
    let text = |bytes: &mut Vec<u8>, s: &str| {
        bytes.push(s.len() as u8);
        bytes.extend_from_slice(s.as_bytes());
    };
    let field = |bytes: &mut Vec<u8>, name: &str, kind: u8| {
        text(bytes, name);
        bytes.extend_from_slice(&[kind, 0]);
    };
    text(&mut bytes, "Demo");
    bytes.push(2);
    field(&mut bytes, "x", F32);
    field(&mut bytes, "z", F32);
    bytes.push(1);
    text(&mut bytes, "Demo.Score");
    bytes.extend_from_slice(&[0, 1 + u8::from(other)]);
    field(&mut bytes, "points", U32);
    if other {
        field(&mut bytes, "lives", U32);
    }
    // No messages, no movement functions.
    bytes.extend_from_slice(&[0, 0]);
    Protocol::parse(&bytes).expect("a protocol")
}

unsafe extern "C" fn stand(
    _context: *mut c_void,
    _movement: u32,
    _input: *const u8,
    _input_len: u32,
    _pose: *mut Pose,
    _state: *mut u8,
    _state_len: u32,
    _dt: f32,
    _error: *mut u8,
    _error_room: u32,
) -> u32 {
    0
}

fn host() -> MovementHost {
    // SAFETY: the function needs no context and does not unwind.
    unsafe { MovementHost::new(stand, std::ptr::null_mut()) }
}

/// What a room was told of saved data: the keys asked for, how many of them are saved, and whether reading failed.
type Told = Arc<Mutex<Vec<(Vec<String>, usize, bool)>>>;

/// Who joined a room of the server, and on which team.
type Seats = Arc<Mutex<Vec<(PlayerId, Option<u16>)>>>;

/// The game of the server: rooms in the modes "play" and "versus", with nothing in them. With a [`Told`], a room asks
/// for the "progress" of each player who joins.
struct Arena(Arc<Protocol>, Option<Told>, Seats);

impl GameDefinition for Arena {
    fn game_id(&self) -> &str {
        "Demo"
    }

    fn modes(&self) -> Vec<String> {
        vec!["play".into(), "versus".into()]
    }

    fn protocol(&self, app: &mut App) {
        install(&self.0, app);
        app.insert_resource(host());
    }

    fn build_room(&self, app: &mut App, _spec: &RoomSpec) {
        let (seats, mut seated) = (self.2.clone(), EventReader::default());
        app.add_system_named(Stage::Update, "seats", move |ctx| {
            let joined = seated.read(ctx.resources.expect::<Events<PlayerJoined>>());
            let joined = joined.map(|joined: &PlayerJoined| (joined.identity.player, joined.identity.team));
            seats.lock().unwrap().extend(joined);
        });
        let Some(told) = self.1.clone() else {
            return;
        };
        let (mut joined, mut loaded) = (EventReader::default(), EventReader::default());
        app.add_event::<PlayerDataLoaded>();
        app.add_system_named(Stage::Update, "progress", move |ctx| {
            let players: Vec<PlayerId> = joined
                .read(ctx.resources.expect::<Events<PlayerJoined>>())
                .map(|joined: &PlayerJoined| joined.identity.player)
                .collect();
            let control = ctx.resources.expect_mut::<RoomControl>();
            for player in players {
                control.load_player_data(player, &["progress"]);
            }
            let answers = loaded.read(ctx.resources.expect::<Events<PlayerDataLoaded>>());
            let mut told = told.lock().unwrap();
            told.extend(answers.map(|a: &PlayerDataLoaded| (a.keys.clone(), a.entries.len(), a.failed)));
        });
    }

    fn recovery_policy(&self, _spec: &RoomSpec) -> RecoveryPolicy {
        RecoveryPolicy::Abandon
    }
}

fn server(port: u16, db: Db) -> Server {
    Server::start(Arena(protocol(false), None, Seats::default()), port, db)
}

/// A server with one queue of matches in the mode "versus": `teams` of `size`, which start after `wait` with two.
fn matching(port: u16, db: Db, teams: u16, size: u16, wait: Duration, seats: Seats) -> Server {
    let queue = QueueConfig {
        name: "versus".into(),
        mode: "versus".into(),
        teams,
        team_size: size,
        min_players: 2,
        max_wait: wait,
        ..Default::default()
    };
    Server::matching(Arena(protocol(false), None, seats), port, db, vec![queue])
}

/// What the C# side of one player knows, as `Net` puts it together.
#[derive(Default)]
struct Game {
    /// Commands for the engine, done after the next tick.
    commands: Vec<(u32, Vec<u8>)>,
    owns: bool,
    status: u32,
    /// Each status after another.
    statuses: Vec<u32>,
    why: String,
    name: String,
    /// How long the search for a match has been, as `Net.Waited` has it.
    waited: f32,
    /// The number that the lobby had when it was last asked about, and what it said, as `Net.Lobby` has it.
    lobby_number: u32,
    lobby: Option<Roster>,
    player: u64,
    /// The answers of loads, saves and leaderboards, by their numbers: the outcome, and its text or rows.
    answers: Vec<(u32, u32, String)>,
}

/// A lobby: its code, whether the player hosts it, and who is in it: the account, whether ready, and whether host.
#[derive(Debug)]
struct Roster {
    code: String,
    hosting: bool,
    me: u64,
    members: Vec<(u64, bool, bool)>,
}

/// What `NET_LOBBY_STATE` answered.
fn roster(answer: &[u8]) -> Option<Roster> {
    let mut reply = Reader(answer);
    if reply.u32().unwrap() == 0 {
        return None;
    }
    let code = reply.text().unwrap().to_owned();
    let hosting = reply.u32().unwrap() != 0;
    let _most = reply.u32().unwrap();
    let long = |reply: &mut Reader| u64::from(reply.u32().unwrap()) | u64::from(reply.u32().unwrap()) << 32;
    let me = long(&mut reply);
    let members = (0..reply.u32().unwrap()).map(|_| {
        let account = long(&mut reply);
        let (ready, host) = (reply.u32().unwrap() != 0, reply.u32().unwrap() != 0);
        assert!(!reply.text().unwrap().is_empty(), "a member has a name");
        (account, ready, host)
    });
    Some(Roster {
        code,
        hosting,
        me,
        members: members.collect(),
    })
}

struct Csharp {
    /// The bridge's memory, there once its plugin is.
    region: Arc<AtomicUsize>,
    game: Arc<Mutex<Game>>,
}

/// A direct call without a request: the answer is in the call part of the memory.
fn ask(region: *mut u8, op: u32) -> Vec<u8> {
    // SAFETY: the region lives as long as the app, and the engine waits while the rules run.
    unsafe {
        let length = call(op, 0);
        assert!(length >= 0, "call {op}");
        std::slice::from_raw_parts(region.add(wire::CALL_AT as usize), length as usize).to_vec()
    }
}

impl Csharp {
    fn step(&mut self) -> i32 {
        let region = self.region.load(Relaxed) as *mut u8;
        let mut game = self.game.lock().expect("not poisoned");
        let (mut status, mut why) = loop {
            let reply = ask(region, wire::NET_POLL);
            let mut reply = Reader(&reply);
            let status = reply.u32().unwrap();
            let more = reply.u32().unwrap() != 0;
            game.player = u64::from(reply.u32().unwrap()) | u64::from(reply.u32().unwrap()) << 32;
            let why = reply.text().unwrap().to_owned();
            if !more {
                break (status, why);
            }
        };
        let reply = ask(region, wire::NET_ACCOUNT);
        let mut reply = Reader(&reply);
        game.owns = reply.u32().unwrap() != 0;
        let (own_status, own_why) = (reply.u32().unwrap(), reply.text().unwrap());
        game.name = reply.text().unwrap().to_owned();
        game.waited = reply.f32().unwrap();
        let lobby = reply.u32().unwrap();
        if game.owns {
            (status, why) = (own_status, own_why.to_owned());
        }
        if lobby != game.lobby_number {
            game.lobby_number = lobby;
            game.lobby = (lobby != 0)
                .then(|| roster(&ask(region, wire::NET_LOBBY_STATE)))
                .flatten();
        }
        loop {
            let reply = ask(region, wire::NET_DATA);
            let mut reply = Reader(&reply);
            if reply.u32().unwrap() == 0 {
                break;
            }
            let (id, outcome) = (reply.u32().unwrap(), reply.u32().unwrap());
            let text = if outcome == wire::DATA_SCORES {
                rows(&mut reply)
            } else {
                reply.text().unwrap().to_owned()
            };
            game.answers.push((id, outcome, text));
        }
        (game.status, game.why) = (status, why);
        if game.statuses.last() != Some(&status) {
            game.statuses.push(status);
        }
        for (op, words) in std::mem::take(&mut game.commands) {
            // SAFETY: as above; a tick's commands of these tests are far from the room there is.
            unsafe {
                let out = &mut *region.add(wire::OUT_AT as usize).cast::<wire::Out>();
                let at = region.add((wire::COMMANDS_AT + out.commands_used) as usize);
                let first = op | (words.len() as u32 / 4) << 16;
                let command = [&first.to_le_bytes()[..], &words].concat();
                std::ptr::copy_nonoverlapping(command.as_ptr(), at, command.len());
                out.commands_used += command.len() as u32;
            }
        }
        0
    }
}

/// The rows of a leaderboard as `rank name score`, the player's own marked with `*`.
fn rows(reply: &mut Reader) -> String {
    let count = reply.u32().unwrap();
    let rows = (0..count).map(|_| {
        let mut long = || u64::from(reply.u32().unwrap()) | u64::from(reply.u32().unwrap()) << 32;
        let (rank, score) = (long(), long() as i64);
        let me = if reply.u32().unwrap() != 0 { "*" } else { "" };
        format!("{rank} {} {score}{me}", reply.text().unwrap())
    });
    rows.collect::<Vec<_>>().join(", ")
}

impl Rules for Csharp {
    fn start(&mut self) -> i32 {
        self.step()
    }

    fn tick(&mut self) -> i32 {
        self.step()
    }
}

/// A player of the game, stepped in real time as the server runs.
struct Player {
    app: App,
    game: Arc<Mutex<Game>>,
    last: Instant,
}

impl Player {
    fn new(protocol: Arc<Protocol>) -> Self {
        let mut plugins = DefaultPlugins::headless(1, 1);
        plugins.headless = None;
        plugins.ui = None;
        plugins.assets = None;
        let mut app = App::new();
        app.add_plugin(plugins);
        app.resources.init::<ActionMap>();
        let hooks = Hooks {
            movement: host(),
            input: Box::new(|to: &mut [u8]| {
                to[..8].fill(0);
                8
            }),
        };
        space3d_dotnet_client::add(&mut app, protocol, hooks);
        space3d_dotnet_online::add(&mut app);
        let game = Arc::new(Mutex::new(Game::default()));
        let region = Arc::new(AtomicUsize::new(0));
        app.add_plugin(BridgePlugin::new(Csharp {
            region: region.clone(),
            game: game.clone(),
        }));
        let bridge = app.resources.expect_mut::<Bridge>();
        region.store(bridge.region.address() as usize, Relaxed);
        bridge.begin();
        Self {
            app,
            game,
            last: Instant::now(),
        }
    }

    fn command(&self, op: u32, texts: &[&str]) {
        let mut words = Writer::default();
        for text in texts {
            words.text(text);
        }
        self.game().commands.push((op, words.0));
    }

    fn sign_in(&self, url: &str, profile: &str, folder: &Path, mode: &str) {
        let folder = folder.to_str().unwrap();
        self.command(wire::NET_SIGN_IN, &[url, "", profile, folder, mode]);
    }

    /// Look for a match, as `Net.Match` does.
    fn look_for(&self, url: &str, profile: &str, folder: &Path, mode: &str) {
        let folder = folder.to_str().unwrap();
        self.command(wire::NET_MATCH, &[url, "", profile, folder, mode]);
    }

    /// Make a lobby of at most `most` players, as `Net.Host` does.
    fn host(&self, url: &str, folder: &Path, mode: &str, most: u32) {
        let mut words = Writer::default();
        for text in [url, "", "", folder.to_str().unwrap(), mode] {
            words.text(text);
        }
        words.u32(most);
        self.game().commands.push((wire::NET_HOST, words.0));
    }

    /// Go into a lobby, as `Net.Join` does.
    fn join(&self, url: &str, folder: &Path, code: &str) {
        let folder = folder.to_str().unwrap();
        self.command(wire::NET_JOIN, &[url, "", "", folder, code]);
    }

    fn ready(&self, ready: bool) {
        let mut words = Writer::default();
        words.u32(ready.into());
        self.game().commands.push((wire::NET_READY, words.0));
    }

    fn start_lobby(&self) {
        self.command(wire::NET_START_LOBBY, &[]);
    }

    /// The code of the lobby that the player is in.
    fn code(&self) -> String {
        self.game().lobby.as_ref().expect("in a lobby").code.clone()
    }

    /// A load, a save (`id`, then `texts`) or a new name (`id` 0): who it is for, as `Net` writes it.
    fn data(&self, op: u32, url: &str, name: &str, folder: &Path, id: u32, texts: &[&str]) {
        let mut words = Writer::default();
        for text in [url, name, "", folder.to_str().unwrap()] {
            words.text(text);
        }
        if id > 0 {
            words.u32(id);
        }
        for text in texts {
            words.text(text);
        }
        self.game().commands.push((op, words.0));
    }

    /// [`Self::data`] of a copy that runs with `--name kim`, which is its profile: copies with one name have one
    /// account, as the tabs of a browser have.
    fn data_of_kim(&self, op: u32, url: &str, folder: &Path, id: u32, texts: &[&str]) {
        let mut words = Writer::default();
        for text in [url, "kim", "kim", folder.to_str().unwrap()] {
            words.text(text);
        }
        words.u32(id);
        for text in texts {
            words.text(text);
        }
        self.game().commands.push((op, words.0));
    }

    /// The best `top` of a board, asked as `Net.Leaderboard` asks.
    fn leaderboard(&self, url: &str, folder: &Path, id: u32, board: &str, top: u32) {
        let mut words = Writer::default();
        for text in [url, "", "", folder.to_str().unwrap()] {
            words.text(text);
        }
        words.u32(id);
        words.text(board);
        words.u32(top);
        self.game().commands.push((wire::NET_LEADERBOARD, words.0));
    }

    /// Run until `count` calls are answered, and give the answers.
    fn answers(&mut self, count: usize) -> Vec<(u32, u32, String)> {
        run_until(&mut [self], "answered", SOON, |g| g[0].answers.len() >= count);
        std::mem::take(&mut self.game().answers)
    }

    fn update(&mut self) {
        let now = Instant::now();
        self.app.update(now - self.last);
        self.last = now;
    }

    fn game(&self) -> MutexGuard<'_, Game> {
        self.game.lock().unwrap()
    }

    fn client(&self) -> &NetClient {
        self.app.resources.expect::<NetClient>()
    }
}

/// Run the players until `done`, which must happen within `limit`.
fn run_until(players: &mut [&mut Player], what: &str, limit: Duration, done: impl Fn(&[&Game]) -> bool) {
    let started = Instant::now();
    loop {
        for player in players.iter_mut() {
            player.update();
        }
        let games: Vec<_> = players.iter().map(|player| player.game()).collect();
        let games: Vec<&Game> = games.iter().map(|game| &**game).collect();
        if done(&games) {
            return;
        }
        assert!(
            started.elapsed() < limit,
            "not {what}: {:?}",
            games
                .iter()
                .map(|g| (g.owns, g.status, &g.statuses, &g.why))
                .collect::<Vec<_>>()
        );
        drop(games);
        std::thread::sleep(Duration::from_millis(4));
    }
}

/// Run the players for a while.
fn run_for(players: &mut [&mut Player], time: Duration) {
    let started = Instant::now();
    while started.elapsed() < time {
        for player in players.iter_mut() {
            player.update();
        }
        std::thread::sleep(Duration::from_millis(4));
    }
}

const SOON: Duration = Duration::from_secs(30);

fn gave_up(game: &Game) -> bool {
    game.owns && game.status == wire::NET_OFFLINE
}

#[test]
fn two_copies_share_a_room_and_are_back_after_the_server_restarts() {
    let (port, db) = (free_port(), Db::open_in_memory());
    let first = server(port, db.clone());
    let folder = tempfile::tempdir().unwrap();
    let (mut one, mut two) = (Player::new(protocol(false)), Player::new(protocol(false)));
    one.sign_in(&first.url, "", folder.path(), "play");
    two.sign_in(&first.url, "", folder.path(), "play");
    let online = |games: &[&Game]| games.iter().all(|g| g.status == wire::NET_ONLINE);
    run_until(&mut [&mut one, &mut two], "both in a room", SOON, online);
    let players = [one.game().player, two.game().player];
    assert!(players[0] != players[1] && !players.contains(&0), "{players:?}");
    let (name, other) = (one.game().name.clone(), two.game().name.clone());
    assert!(name.starts_with("Guest-") && name != other, "{name} {other}");
    assert_eq!(one.client().room_id(), two.client().room_id());
    for player in [&one, &two] {
        assert!(
            !player.game().owns
                && player
                    .game()
                    .statuses
                    .ends_with(&[wire::NET_CONNECTING, wire::NET_ONLINE])
        );
    }

    let url = first.url.clone();
    drop(first);
    let returning = |games: &[&Game]| games.iter().all(|g| g.status == wire::NET_RECONNECTING);
    run_until(&mut [&mut one, &mut two], "on their way back", SOON, returning);
    one.game().statuses.clear();
    two.game().statuses.clear();
    let second = server(port, db);
    assert_eq!(second.url, url);
    run_until(&mut [&mut one, &mut two], "both back", SOON, online);
    assert_eq!([one.game().player, two.game().player], players);
    assert_eq!(one.client().room_id(), two.client().room_id());
    for player in [&one, &two] {
        assert_eq!(player.game().statuses, [wire::NET_RECONNECTING, wire::NET_ONLINE]);
        assert_eq!(player.game().why, "");
    }

    // Signing out leaves the room.
    one.command(wire::NET_SIGN_OUT, &[]);
    run_until(&mut [&mut one, &mut two], "out", SOON, |g| {
        g[0].status == wire::NET_OFFLINE && !g[0].owns
    });
    assert_eq!(*one.client().state(), ConnectionState::Idle);
    assert_eq!(one.game().why, "");
}

/// The player looks for a match, and has for a while.
fn searching(game: &Game) -> bool {
    game.owns && game.status == wire::NET_SEARCHING && game.waited > 1.0
}

#[test]
fn two_who_look_for_a_match_get_a_room_of_teams_that_quick_play_keeps_out_of() {
    // Two teams of two that start with two players after some seconds: a matched room with seats to spare.
    let seats = Seats::default();
    let server = matching(
        free_port(),
        Db::open_in_memory(),
        2,
        2,
        Duration::from_secs(4),
        seats.clone(),
    );
    let folder = tempfile::tempdir().unwrap();
    let (mut one, mut two) = (Player::new(protocol(false)), Player::new(protocol(false)));
    one.look_for(&server.url, "", folder.path(), "versus");
    run_until(&mut [&mut one], "searching", SOON, |g| searching(g[0]));
    two.look_for(&server.url, "", folder.path(), "versus");
    let online = |games: &[&Game]| games.iter().all(|g| g.status == wire::NET_ONLINE);
    run_until(&mut [&mut one, &mut two], "matched", SOON, online);
    assert_eq!(one.client().room_id(), two.client().room_id());
    for player in [&one, &two] {
        let game = player.game();
        assert!(!game.owns && game.waited == 0.0, "{}", game.waited);
        let way = [wire::NET_SEARCHING, wire::NET_CONNECTING, wire::NET_ONLINE];
        assert!(game.statuses.ends_with(&way), "{:?}", game.statuses);
    }
    run_until(&mut [&mut one, &mut two], "seated", SOON, |_| {
        seats.lock().unwrap().len() == 2
    });
    let mut teams: Vec<_> = seats.lock().unwrap().iter().map(|(_, team)| *team).collect();
    teams.sort();
    assert_eq!(teams, [Some(0), Some(1)]);

    let mut three = Player::new(protocol(false));
    three.sign_in(&server.url, "", folder.path(), "versus");
    run_until(&mut [&mut one, &mut two, &mut three], "in a room", SOON, |g| {
        g[2].status == wire::NET_ONLINE
    });
    assert_ne!(three.client().room_id(), one.client().room_id());
}

#[test]
fn a_search_that_is_given_up_matches_nobody() {
    let server = matching(
        free_port(),
        Db::open_in_memory(),
        2,
        1,
        Duration::from_secs(60),
        Seats::default(),
    );
    let folder = tempfile::tempdir().unwrap();
    let mut one = Player::new(protocol(false));
    one.look_for(&server.url, "", folder.path(), "versus");
    run_until(&mut [&mut one], "searching", SOON, |g| searching(g[0]));
    one.command(wire::NET_SIGN_OUT, &[]);
    run_until(&mut [&mut one], "out", SOON, |g| !g[0].owns);
    // The one who has looked longest is matched first: the first ticket would get one of these two, were it still there.
    let (mut two, mut three) = (Player::new(protocol(false)), Player::new(protocol(false)));
    two.look_for(&server.url, "", folder.path(), "versus");
    three.look_for(&server.url, "", folder.path(), "versus");
    run_until(&mut [&mut one, &mut two, &mut three], "matched", SOON, |g| {
        g[1].status == wire::NET_ONLINE && g[2].status == wire::NET_ONLINE
    });
    assert_eq!(two.client().room_id(), three.client().room_id());
    let game = one.game();
    assert_eq!(
        (game.owns, game.status, game.why.as_str()),
        (false, wire::NET_OFFLINE, "")
    );
}

#[test]
fn a_search_that_finds_nobody_ends_offline() {
    let server = matching(
        free_port(),
        Db::open_in_memory(),
        2,
        1,
        Duration::from_secs(2),
        Seats::default(),
    );
    let folder = tempfile::tempdir().unwrap();
    let mut player = Player::new(protocol(false));
    player.look_for(&server.url, "", folder.path(), "versus");
    run_until(&mut [&mut player], "given up", SOON, |g| gave_up(g[0]));
    let game = player.game();
    assert_eq!((game.why.as_str(), game.waited), ("no match found", 0.0));
    assert!(
        game.statuses.ends_with(&[wire::NET_SEARCHING, wire::NET_OFFLINE]),
        "{:?}",
        game.statuses
    );
}

#[test]
fn a_match_that_is_lost_is_over() {
    let (port, db) = (free_port(), Db::open_in_memory());
    let first = matching(port, db.clone(), 2, 1, Duration::from_secs(60), Seats::default());
    let folder = tempfile::tempdir().unwrap();
    let (mut one, mut two) = (Player::new(protocol(false)), Player::new(protocol(false)));
    one.look_for(&first.url, "", folder.path(), "versus");
    two.look_for(&first.url, "", folder.path(), "versus");
    let online = |games: &[&Game]| games.iter().all(|g| g.status == wire::NET_ONLINE);
    run_until(&mut [&mut one, &mut two], "matched", SOON, online);
    drop(first);
    let _second = matching(port, db, 2, 1, Duration::from_secs(60), Seats::default());
    let over = |games: &[&Game]| games.iter().all(|g| g.status == wire::NET_OFFLINE && !g.why.is_empty());
    run_until(&mut [&mut one, &mut two], "over", Duration::from_secs(60), over);
    // Quick play would ask for another room after two seconds.
    run_for(&mut [&mut one, &mut two], Duration::from_secs(5));
    for player in [&one, &two] {
        let game = player.game();
        assert_eq!(
            (game.owns, game.status),
            (false, wire::NET_OFFLINE),
            "{:?} {}",
            game.statuses,
            game.why
        );
        drop(game);
        assert!(matches!(player.client().state(), ConnectionState::Failed(_)));
    }
}

/// The player is in a lobby with so many in it.
fn gathered(game: &Game, count: usize) -> bool {
    game.status == wire::NET_LOBBY && game.lobby.as_ref().is_some_and(|lobby| lobby.members.len() == count)
}

fn all_online(games: &[&Game]) -> bool {
    games.iter().all(|g| g.status == wire::NET_ONLINE)
}

#[test]
fn two_gather_in_a_lobby_by_its_code_and_get_a_room_that_is_theirs_alone() {
    let (port, db, seats) = (free_port(), Db::open_in_memory(), Seats::default());
    let first = Server::start(Arena(protocol(false), None, seats.clone()), port, db.clone());
    let folder = tempfile::tempdir().unwrap();
    let (mut one, mut two) = (Player::new(protocol(false)), Player::new(protocol(false)));
    one.host(&first.url, folder.path(), "play", 4);
    run_until(&mut [&mut one], "hosting", SOON, |g| gathered(g[0], 1));
    // A code counts in small letters too.
    two.join(&first.url, folder.path(), &one.code().to_lowercase());
    run_until(&mut [&mut one, &mut two], "gathered", SOON, |g| {
        gathered(g[0], 2) && gathered(g[1], 2)
    });
    {
        let (host, guest) = (one.game(), two.game());
        let (host, guest) = (host.lobby.as_ref().unwrap(), guest.lobby.as_ref().unwrap());
        assert!(host.hosting && !guest.hosting);
        assert_eq!(host.members, guest.members);
        assert_eq!(host.members, [(host.me, false, true), (guest.me, false, false)]);
    }
    let ready = |games: &[&Game], ready: bool| {
        let lobbies = games.iter().map(|g| g.lobby.as_ref().unwrap());
        lobbies.into_iter().all(|lobby| lobby.members[1].1 == ready)
    };
    two.ready(true);
    run_until(&mut [&mut one, &mut two], "ready", SOON, |g| ready(g, true));
    two.ready(false);
    run_until(&mut [&mut one, &mut two], "not ready", SOON, |g| ready(g, false));
    // Only the host starts it.
    two.start_lobby();
    run_for(&mut [&mut one, &mut two], Duration::from_secs(2));
    assert!(gathered(&one.game(), 2) && gathered(&two.game(), 2));

    one.start_lobby();
    run_until(&mut [&mut one, &mut two], "in the room", SOON, all_online);
    assert_eq!(one.client().room_id(), two.client().room_id());
    for player in [&one, &two] {
        let game = player.game();
        assert!(!game.owns && game.lobby.is_none(), "{:?}", game.lobby);
        // Connecting may take less than a tick, and then C# does not see it.
        let way = [wire::NET_LOBBY, wire::NET_CONNECTING, wire::NET_ONLINE];
        let seen = &game.statuses;
        assert!(
            seen.ends_with(&way) || seen.ends_with(&[wire::NET_LOBBY, wire::NET_ONLINE]),
            "{seen:?}"
        );
    }
    run_until(&mut [&mut one, &mut two], "seated", SOON, |_| {
        seats.lock().unwrap().len() == 2
    });
    assert!(seats.lock().unwrap().iter().all(|(_, team)| team.is_none()));

    // The room is the lobby's: once it is lost, there is no other one like it.
    drop(first);
    let _second = server(port, db);
    let over = |games: &[&Game]| games.iter().all(|g| g.status == wire::NET_OFFLINE && !g.why.is_empty());
    run_until(&mut [&mut one, &mut two], "over", Duration::from_secs(60), over);
    run_for(&mut [&mut one, &mut two], Duration::from_secs(5));
    for player in [&one, &two] {
        assert_eq!(player.game().status, wire::NET_OFFLINE);
        assert!(matches!(player.client().state(), ConnectionState::Failed(_)));
    }
}

#[test]
fn a_lobby_is_left_and_closed_and_says_why_one_cannot_get_in() {
    let server = server(free_port(), Db::open_in_memory());
    let folder = tempfile::tempdir().unwrap();
    let [mut one, mut two, mut three] = [(); 3].map(|()| Player::new(protocol(false)));
    one.host(&server.url, folder.path(), "play", 2);
    run_until(&mut [&mut one], "hosting", SOON, |g| gathered(g[0], 1));
    let code = one.code();
    two.join(&server.url, folder.path(), &code);
    run_until(&mut [&mut one, &mut two], "gathered", SOON, |g| gathered(g[0], 2));
    three.join(&server.url, folder.path(), &code);
    run_until(&mut [&mut one, &mut two, &mut three], "full", SOON, |g| gave_up(g[2]));
    assert_eq!(three.game().why, "lobby full");

    // A guest leaves, and the host has the lobby to themselves again.
    two.command(wire::NET_SIGN_OUT, &[]);
    run_until(&mut [&mut one, &mut two], "left", SOON, |g| {
        gathered(g[0], 1) && !g[1].owns
    });
    assert!(two.game().lobby.is_none() && two.game().why.is_empty());

    // The host leaves, and it closes.
    two.join(&server.url, folder.path(), &code);
    run_until(&mut [&mut one, &mut two], "back", SOON, |g| {
        gathered(g[0], 2) && gathered(g[1], 2)
    });
    one.command(wire::NET_SIGN_OUT, &[]);
    run_until(&mut [&mut one, &mut two], "closed", SOON, |g| gave_up(g[1]));
    assert_eq!(two.game().why, "the lobby was closed");
    assert!(two.game().lobby.is_none());
    three.join(&server.url, folder.path(), &code);
    run_until(&mut [&mut three], "refused", SOON, |g| {
        gave_up(g[0]) && g[0].why == "lobby not found"
    });
}

#[test]
fn a_guest_who_gets_ready_as_the_host_starts_gets_into_the_room() {
    let server = server(free_port(), Db::open_in_memory());
    let folder = tempfile::tempdir().unwrap();
    let (mut one, mut two) = (Player::new(protocol(false)), Player::new(protocol(false)));
    one.host(&server.url, folder.path(), "play", 4);
    run_until(&mut [&mut one], "hosting", SOON, |g| gathered(g[0], 1));
    two.join(&server.url, folder.path(), &one.code());
    run_until(&mut [&mut one, &mut two], "gathered", SOON, |g| {
        gathered(g[0], 2) && gathered(g[1], 2)
    });
    // The guest presses Ready, and before their program says so to the server, the host has started.
    two.ready(true);
    run_until(&mut [&mut two], "pressed", SOON, |g| g[0].commands.is_empty());
    one.start_lobby();
    run_until(&mut [&mut one], "the host in the room", SOON, all_online);
    run_until(&mut [&mut one, &mut two], "both in the room", SOON, all_online);
    assert_eq!(one.client().room_id(), two.client().room_id());
}

#[test]
fn a_start_that_no_server_takes_says_why_and_the_lobby_goes_on() {
    let server = server(free_port(), Db::open_in_memory());
    let folder = tempfile::tempdir().unwrap();
    // Another build of the game, of which the server has no room.
    let (mut one, mut two) = (Player::new(protocol(true)), Player::new(protocol(true)));
    one.host(&server.url, folder.path(), "play", 4);
    run_until(&mut [&mut one], "hosting", SOON, |g| gathered(g[0], 1));
    one.start_lobby();
    let why = "no room on the server for the lobby: it may be full, or run another version of the game";
    run_until(&mut [&mut one], "told", SOON, |g| g[0].why == why);
    assert!(gathered(&one.game(), 1));
    // The lobby goes on: another comes into it.
    two.join(&server.url, folder.path(), &one.code());
    run_until(&mut [&mut one, &mut two], "gathered", SOON, |g| {
        gathered(g[0], 2) && gathered(g[1], 2)
    });
}

/// What a player service that has one lobby answers: the session of its host, and the lobby.
const SESSION: &str = r#"{"access_token":"a","access_expires_ms":9999999999999,"refresh_token":"r",
    "refresh_expires_ms":9999999999999,"profile":{"player_id":"0000000000000007","display_name":"ann","kind":"guest",
    "rating":1500,"created_ms":0}}"#;
const LOBBY: &str = r#"{"lobby_id":"L1","code":"ABCDEF","host":"0000000000000007","mode":"play","max_players":4,
    "members":[{"player_id":"0000000000000007","display_name":"ann","ready":false}],"phase":"open"}"#;

#[test]
fn a_refused_start_is_not_sent_again_in_every_frame() {
    let server = Fake::start(|path| match path {
        "/v1/auth/guest" => Answer::json(200, SESSION),
        "/v1/lobbies/L1/start" => Answer::json(429, r#"{"code":"rate_limited","message":"slow down"}"#),
        _ => Answer::json(200, LOBBY),
    });
    let folder = tempfile::tempdir().unwrap();
    let mut player = Player::new(protocol(false));
    player.host(&server.url, folder.path(), "play", 4);
    run_until(&mut [&mut player], "hosting", SOON, |g| gathered(g[0], 1));
    // A game that asks for the start in every tick.
    let from = Instant::now();
    while from.elapsed() < Duration::from_secs(5) {
        player.start_lobby();
        run_for(&mut [&mut player], Duration::from_millis(16));
    }
    assert_eq!(player.game().why, "too many tries, wait a moment");
    let asked = server.asked();
    let starts = asked.iter().filter(|path| path.ends_with("/start")).count();
    let questions = asked.iter().filter(|path| path.contains("?wait=")).count();
    assert!((2..=4).contains(&starts), "{starts} starts in 5 seconds");
    assert!(questions >= 6, "{questions} questions about the lobby in 5 seconds");
}

#[test]
fn a_lobby_is_kept_while_the_server_does_not_answer() {
    let down = Arc::new(AtomicBool::new(false));
    let seen = down.clone();
    let server = Fake::start(move |path| match path {
        "/v1/auth/guest" => Answer::json(200, SESSION),
        _ if seen.load(Relaxed) => Answer::json(503, r#"{"code":"unavailable","message":"not now"}"#),
        _ => Answer::json(200, LOBBY),
    });
    let folder = tempfile::tempdir().unwrap();
    let mut player = Player::new(protocol(false));
    player.host(&server.url, folder.path(), "play", 4);
    run_until(&mut [&mut player], "hosting", SOON, |g| gathered(g[0], 1));
    down.store(true, Relaxed);
    run_until(&mut [&mut player], "told", SOON, |g| g[0].why == "not now");
    assert!(gathered(&player.game(), 1));
    down.store(false, Relaxed);
    run_until(&mut [&mut player], "heard again", SOON, |g| {
        g[0].why.is_empty() && gathered(g[0], 1)
    });
}

#[test]
fn a_lobby_is_gone_with_the_server_that_had_it() {
    let (port, db) = (free_port(), Db::open_in_memory());
    let first = server(port, db.clone());
    let folder = tempfile::tempdir().unwrap();
    let mut player = Player::new(protocol(false));
    player.host(&first.url, folder.path(), "play", 4);
    run_until(&mut [&mut player], "hosting", SOON, |g| gathered(g[0], 1));
    drop(first);
    let _second = server(port, db);
    run_until(&mut [&mut player], "over", Duration::from_secs(60), |g| gave_up(g[0]));
    assert_eq!(
        player.game().why,
        "the lobby is gone, or this player was away from it too long"
    );
    assert!(player.game().lobby.is_none());
}

#[test]
fn a_lobby_that_is_still_being_made_is_left_once_it_is_there() {
    let server = Fake::start(|path| match path {
        "/v1/auth/guest" => Answer::json(200, SESSION),
        "/v1/lobbies" => {
            std::thread::sleep(Duration::from_secs(1));
            Answer::json(200, LOBBY)
        }
        _ => Answer::json(200, LOBBY),
    });
    let folder = tempfile::tempdir().unwrap();
    let mut player = Player::new(protocol(false));
    player.host(&server.url, folder.path(), "play", 4);
    run_until(&mut [&mut player], "asked", SOON, |_| {
        server.asked().iter().any(|path| path == "/v1/lobbies")
    });
    player.command(wire::NET_SIGN_OUT, &[]);
    run_until(&mut [&mut player], "left", SOON, |g| {
        !g[0].owns && server.asked().iter().any(|path| path == "/v1/lobbies/L1/leave")
    });
    assert!(player.game().lobby.is_none());
}

#[test]
fn going_elsewhere_or_loading_the_game_again_leaves_the_lobby() {
    let server = server(free_port(), Db::open_in_memory());
    let folder = tempfile::tempdir().unwrap();
    let (mut one, mut two) = (Player::new(protocol(false)), Player::new(protocol(false)));
    one.host(&server.url, folder.path(), "play", 4);
    run_until(&mut [&mut one], "hosting", SOON, |g| gathered(g[0], 1));
    let code = one.code();
    two.join(&server.url, folder.path(), &code);
    run_until(&mut [&mut one, &mut two], "gathered", SOON, |g| gathered(g[0], 2));
    // The guest asks for a room of quick play instead.
    two.sign_in(&server.url, "", folder.path(), "play");
    run_until(&mut [&mut one, &mut two], "elsewhere", SOON, |g| {
        gathered(g[0], 1) && g[1].status == wire::NET_ONLINE
    });
    two.join(&server.url, folder.path(), &code);
    run_until(&mut [&mut one, &mut two], "back", SOON, |g| {
        gathered(g[0], 2) && gathered(g[1], 2)
    });
    // The host's program loads its game again, as after a change of its code.
    one.app.resources.expect_mut::<Bridge>().begin();
    run_until(&mut [&mut one, &mut two], "closed", SOON, |g| gave_up(g[1]));
    assert_eq!(two.game().why, "the lobby was closed");
}

#[test]
fn another_build_finds_no_room() {
    let server = server(free_port(), Db::open_in_memory());
    let folder = tempfile::tempdir().unwrap();
    let mut player = Player::new(protocol(true));
    player.sign_in(&server.url, "", folder.path(), "play");
    run_until(&mut [&mut player], "given up", Duration::from_secs(45), |g| {
        gave_up(g[0])
    });
    assert_eq!(
        player.game().why,
        "no room on the server: it may be full, or run another version of the game"
    );
    assert!(
        player
            .game()
            .statuses
            .ends_with(&[wire::NET_CONNECTING, wire::NET_OFFLINE])
    );
}

#[test]
fn what_is_wrong_is_said_to_the_game() {
    let server = server(free_port(), Db::open_in_memory());
    let folder = tempfile::tempdir().unwrap();
    let why = |url: &str, mode: &str| {
        let mut player = Player::new(protocol(false));
        player.sign_in(url, "", folder.path(), mode);
        run_until(&mut [&mut player], "given up", SOON, |g| gave_up(g[0]));
        let why = player.game().why.clone();
        (why, player)
    };
    assert_eq!(why(&server.url, "duel").0, "the server has no mode 'duel'");
    // Looking for a match of an unknown mode says the same.
    let mut player = Player::new(protocol(false));
    player.look_for(&server.url, "", folder.path(), "duel");
    run_until(&mut [&mut player], "given up", SOON, |g| gave_up(g[0]));
    assert_eq!(player.game().why, "the server has no mode 'duel'");
    let nobody = format!("http://127.0.0.1:{}", free_port());
    assert_eq!(why(&nobody, "play").0, format!("cannot reach {nobody}"));
    let (said, player) = why("http://192.168.0.2", "play");
    assert!(said.ends_with("Write https://host or https://host:port"), "{said}");
    let problems = &player.app.resources.expect::<Bridge>().problems;
    assert!(problems.contains(&said), "{problems:?}");
}

#[test]
fn signing_out_while_a_request_is_out_leaves_nothing() {
    // A server that takes the request and never answers.
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", silent.local_addr().unwrap());
    let server = server(free_port(), Db::open_in_memory());
    let folder = tempfile::tempdir().unwrap();
    for url in [url.as_str(), server.url.as_str()] {
        let mut player = Player::new(protocol(false));
        player.sign_in(url, "", folder.path(), "play");
        run_until(&mut [&mut player], "asking", SOON, |g| {
            g[0].owns && g[0].status == wire::NET_CONNECTING
        });
        // The request goes in the frame after the command.
        run_for(&mut [&mut player], Duration::from_millis(40));
        player.command(wire::NET_SIGN_OUT, &[]);
        run_until(&mut [&mut player], "out", SOON, |g| !g[0].owns);
        run_for(&mut [&mut player], Duration::from_millis(1500));
        let game = player.game();
        assert_eq!(
            (game.owns, game.status, game.why.as_str()),
            (false, wire::NET_OFFLINE, "")
        );
        drop(game);
        assert_eq!(*player.client().state(), ConnectionState::Idle, "{url}");
    }
}

#[test]
fn the_same_profile_twice_is_connected_elsewhere() {
    let server = server(free_port(), Db::open_in_memory());
    let folder = tempfile::tempdir().unwrap();
    let (mut one, mut two) = (Player::new(protocol(false)), Player::new(protocol(false)));
    one.sign_in(&server.url, "carol", folder.path(), "play");
    run_until(&mut [&mut one], "in a room", SOON, |g| g[0].status == wire::NET_ONLINE);
    two.sign_in(&server.url, "carol", folder.path(), "play");
    run_until(&mut [&mut one, &mut two], "taken over", SOON, |g| {
        g[0].status == wire::NET_OFFLINE && g[1].status == wire::NET_ONLINE
    });
    // Meant by the server: the first does not ask for another place.
    run_for(&mut [&mut one, &mut two], Duration::from_secs(3));
    let game = one.game();
    assert_eq!(
        (game.owns, game.status, game.why.as_str()),
        (false, wire::NET_OFFLINE, "Superseded: connected elsewhere")
    );
    assert_eq!(two.game().status, wire::NET_ONLINE);
}

const NEEDS_ACCOUNTS: &str = "this server needs accounts: connect with https://host";

#[test]
fn a_server_with_accounts_refuses_a_name_alone() {
    // The developer's way, at a server without dev auth: the answer says what to write instead.
    let server = server(free_port(), Db::open_in_memory());
    let url = format!("{}/play", server.url.replace("http://", "ws://"));
    let mut player = Player::new(protocol(false));
    let started = Instant::now();
    player.command(wire::NET_CONNECT, &[&url, "eve"]);
    let refused = |g: &[&Game]| g[0].status == wire::NET_OFFLINE && !g[0].why.is_empty();
    run_until(&mut [&mut player], "refused", SOON, refused);
    assert_eq!(player.game().why, NEEDS_ACCOUNTS);
    assert!(!player.game().owns);
    // Asked again at once, as by `if (!Net.Online) Net.Connect(...)`: it waits its turn and still says why.
    player.command(wire::NET_CONNECT, &[&url, "eve"]);
    run_until(&mut [&mut player], "waiting", SOON, |g| {
        g[0].status == wire::NET_CONNECTING
    });
    assert_eq!(player.game().why, NEEDS_ACCOUNTS);
    run_until(&mut [&mut player], "refused again", SOON, refused);
    assert!(
        started.elapsed() >= Duration::from_millis(1800),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn a_refused_address_does_not_stand_in_the_way_of_ws() {
    let server = server(free_port(), Db::open_in_memory());
    let folder = tempfile::tempdir().unwrap();
    let mut player = Player::new(protocol(false));
    player.sign_in("https://[", "", folder.path(), "play");
    run_until(&mut [&mut player], "refused", SOON, |g| gave_up(g[0]));
    // The developer's way after it, as `Net` does it: the client says where things stand again.
    let url = format!("{}/play", server.url.replace("http://", "ws://"));
    player.command(wire::NET_SIGN_OUT, &[]);
    player.command(wire::NET_CONNECT, &[&url, "eve"]);
    run_until(&mut [&mut player], "answered by the room", SOON, |g| {
        !g[0].owns && g[0].why == NEEDS_ACCOUNTS
    });
}

#[test]
fn trying_again_keeps_saying_why_the_last_try_failed() {
    let server = server(free_port(), Db::open_in_memory());
    let folder = tempfile::tempdir().unwrap();
    let mut player = Player::new(protocol(false));
    let connecting = |g: &[&Game]| g[0].status == wire::NET_CONNECTING;
    let given_up = |g: &[&Game]| gave_up(g[0]);
    player.sign_in(&server.url, "", folder.path(), "duel");
    run_until(&mut [&mut player], "given up", SOON, given_up);
    player.sign_in(&server.url, "", folder.path(), "duel");
    run_until(&mut [&mut player], "trying again", SOON, connecting);
    assert_eq!(player.game().why, "the server has no mode 'duel'");
    run_until(&mut [&mut player], "given up again", SOON, given_up);
    // Something else is a new matter.
    player.sign_in(&server.url, "", folder.path(), "play");
    run_until(&mut [&mut player], "trying another", SOON, connecting);
    assert_eq!(player.game().why, "");
}

#[test]
fn a_redirect_is_not_followed() {
    // Where the redirect points: it would get the secret of the account.
    let elsewhere = Fake::start(|_| Answer::json(200, ""));
    let to = elsewhere.url.clone();
    let server = Fake::start(move |path| Answer {
        status: 307,
        location: Some(format!("{to}{path}")),
        body: String::new(),
    });
    let folder = tempfile::tempdir().unwrap();
    let mut player = Player::new(protocol(false));
    player.sign_in(&server.url, "", folder.path(), "play");
    run_until(&mut [&mut player], "given up", SOON, |g| gave_up(g[0]));
    assert_eq!(
        player.game().why,
        format!(
            "{} redirects elsewhere (HTTP 307): write the address of the server itself",
            server.url
        )
    );
    assert_eq!(server.asked(), ["/v1/auth/guest"]);
    assert_eq!(elsewhere.asked(), Vec::<String>::new());
}

#[test]
fn a_server_that_says_to_ask_at_once_is_not_hammered() {
    let server = Fake::start(|_| {
        Answer::json(
            429,
            r#"{"code":"rate_limited","message":"slow down","retry_after_ms":0}"#,
        )
    });
    let folder = tempfile::tempdir().unwrap();
    let mut player = Player::new(protocol(false));
    player.sign_in(&server.url, "", folder.path(), "play");
    run_for(&mut [&mut player], Duration::from_secs(3));
    let asked = server.asked().len();
    assert!((2..=7).contains(&asked), "{asked} requests in 3 seconds");
}

#[test]
fn this_machine_is_reached_without_a_proxy() {
    const SERVER: &str = "SPACE3D_TEST_SERVER";
    if let Ok(url) = std::env::var(SERVER) {
        let folder = tempfile::tempdir().unwrap();
        let mut player = Player::new(protocol(false));
        player.sign_in(&url, "", folder.path(), "play");
        run_until(&mut [&mut player], "in a room", SOON, |g| {
            assert!(!gave_up(g[0]), "{}", g[0].why);
            g[0].status == wire::NET_ONLINE
        });
        return;
    }
    let server = server(free_port(), Db::open_in_memory());
    // A program of its own, whose environment names a proxy that is not there.
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", "this_machine_is_reached_without_a_proxy", "--nocapture"])
        .env(SERVER, &server.url)
        .env("HTTP_PROXY", format!("http://127.0.0.1:{}", free_port()))
        .env_remove("NO_PROXY")
        .env_remove("no_proxy");
    // Without a window of its own on Windows.
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
    let run = command.output().unwrap();
    assert!(
        run.status.success(),
        "{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
}

fn done(id: u32) -> (u32, u32, String) {
    (id, wire::DATA_DONE, String::new())
}

fn value(id: u32, value: &str) -> (u32, u32, String) {
    (id, wire::DATA_VALUE, value.into())
}

fn failed(id: u32, why: &str) -> (u32, u32, String) {
    (id, wire::DATA_FAILED, why.into())
}

#[test]
fn saved_data_is_there_in_the_next_run() {
    let server = server(free_port(), Db::open_in_memory());
    let (url, folder) = (&server.url, tempfile::tempdir().unwrap());
    let mut player = Player::new(protocol(false));
    // No room is needed, and the calls are answered in their order.
    let data = |player: &Player, op, id, texts: &[&str]| player.data(op, url, "", folder.path(), id, texts);
    data(&player, wire::NET_LOAD, 1, &["settings"]);
    data(&player, wire::NET_SAVE, 2, &["settings", "dark"]);
    data(&player, wire::NET_LOAD, 3, &["settings"]);
    data(&player, wire::NET_SAVE, 4, &["progress", "9"]);
    data(&player, wire::NET_SAVE, 5, &["settings", &"v".repeat(16 * 1024 + 1)]);
    assert_eq!(
        player.answers(5),
        [
            done(1),
            done(2),
            value(3, "dark"),
            failed(4, "only the server writes this key"),
            failed(5, "a value is at most 16 KiB of text"),
        ]
    );
    // The same account in the next run, with the longest value.
    drop(player);
    let mut player = Player::new(protocol(false));
    data(&player, wire::NET_LOAD, 1, &["settings"]);
    assert_eq!(player.answers(1), [value(1, "dark")]);
    let long = "é".repeat(8 * 1024);
    data(&player, wire::NET_SAVE, 2, &["settings", &long]);
    data(&player, wire::NET_LOAD, 3, &["settings"]);
    assert_eq!(player.answers(2), [done(2), value(3, &long)]);
}

#[test]
fn a_new_name_is_kept_and_saved_data_goes_with_the_sign_in() {
    let server = server(free_port(), Db::open_in_memory());
    let (url, folder) = (&server.url, tempfile::tempdir().unwrap());
    let mut player = Player::new(protocol(false));
    // Asked while the sign-in is under way: it waits for that session.
    player.sign_in(url, "", folder.path(), "play");
    player.data(wire::NET_SAVE, url, "", folder.path(), 1, &["settings", "mine"]);
    assert_eq!(player.answers(1), [done(1)]);
    run_until(&mut [&mut player], "in a room", SOON, |g| {
        g[0].status == wire::NET_ONLINE
    });
    player.data(wire::NET_NAME, url, "Dana", folder.path(), 0, &[]);
    run_until(&mut [&mut player], "renamed", SOON, |g| g[0].name == "Dana");
    drop(player);

    // Without a room too: the session of a load takes the new name.
    let mut player = Player::new(protocol(false));
    player.data(wire::NET_LOAD, url, "", folder.path(), 1, &["settings"]);
    assert_eq!(player.answers(1), [value(1, "mine")]);
    assert_eq!(player.game().name, "Dana");
    player.data(wire::NET_NAME, url, "Eve", folder.path(), 0, &[]);
    player.data(wire::NET_LOAD, url, "", folder.path(), 2, &["settings"]);
    assert_eq!(player.answers(1), [value(2, "mine")]);
    drop(player);

    let mut player = Player::new(protocol(false));
    player.sign_in(url, "", folder.path(), "play");
    run_until(&mut [&mut player], "in a room", SOON, |g| {
        g[0].status == wire::NET_ONLINE
    });
    assert_eq!(player.game().name, "Eve");
}

#[test]
fn what_cannot_be_read_says_why() {
    let folder = tempfile::tempdir().unwrap();
    let mut player = Player::new(protocol(false));
    let nobody = format!("http://127.0.0.1:{}", free_port());
    for (id, url) in [(1, "ws://127.0.0.1:1/play"), (2, "http://192.168.0.2"), (3, &nobody)] {
        player.data(wire::NET_LOAD, url, "", folder.path(), id, &["settings"]);
    }
    let answers = player.answers(3);
    assert_eq!(
        answers[0],
        failed(1, "saved data needs a server with accounts: connect with https://host")
    );
    assert_eq!((answers[1].0, answers[1].1), (2, wire::DATA_FAILED));
    assert!(
        answers[1].2.ends_with("Write https://host or https://host:port"),
        "{}",
        answers[1].2
    );
    assert_eq!(answers[2], failed(3, &format!("cannot reach {nobody}")));
}

#[test]
fn a_reason_from_a_server_is_cut_to_what_an_answer_holds() {
    // Longer than the 64 KiB that an answer to C# has room for.
    let body = format!(r#"{{"code":"broken","message":"{}"}}"#, "é".repeat(50_000));
    let server = Fake::start(move |_| Answer::json(400, body.clone()));
    let folder = tempfile::tempdir().unwrap();
    let mut player = Player::new(protocol(false));
    player.data(wire::NET_LOAD, &server.url, "", folder.path(), 1, &["settings"]);
    assert_eq!(player.answers(1), [failed(1, &"é".repeat(512))]);
}

#[test]
fn new_names_take_no_room_from_loads_and_saves() {
    let server = server(free_port(), Db::open_in_memory());
    let (url, folder) = (&server.url, tempfile::tempdir().unwrap());
    let mut player = Player::new(protocol(false));
    // All in one tick, as of `Net.Name` set again and again while a load is under way.
    player.data(wire::NET_LOAD, url, "", folder.path(), 1, &["settings"]);
    for n in 1..=100 {
        player.data(wire::NET_NAME, url, &format!("Name{n}"), folder.path(), 0, &[]);
    }
    player.data(wire::NET_LOAD, url, "", folder.path(), 2, &["settings"]);
    assert_eq!(player.answers(2), [done(1), done(2)]);
    assert_eq!(player.game().name, "Name100");
}

/// Only the newest of the new names counts. It goes after what was asked before it, which `Net` wrote with the name of
/// that time: a load that signs in first would else name the account as it was called then.
#[test]
fn a_name_set_after_a_load_is_the_one_kept() {
    let server = server(free_port(), Db::open_in_memory());
    let (url, folder) = (&server.url, tempfile::tempdir().unwrap());
    let mut player = Player::new(protocol(false));
    // All in one tick, before the first sign-in.
    player.data(wire::NET_NAME, url, "Ann", folder.path(), 0, &[]);
    player.data(wire::NET_LOAD, url, "Ann", folder.path(), 1, &["settings"]);
    player.data(wire::NET_NAME, url, "Bob", folder.path(), 0, &[]);
    player.data(wire::NET_LOAD, url, "Bob", folder.path(), 2, &["settings"]);
    assert_eq!(player.answers(2), [done(1), done(2)]);
    assert_eq!(player.game().name, "Bob");
}

/// Two sign-ins at once on a new device would each make a secret, so one waits for the session of the other.
#[test]
fn a_load_and_a_sign_in_into_a_room_sign_in_once_between_them() {
    for load_first in [false, true] {
        // A server that takes requests and never answers them.
        let silent = TcpListener::bind("127.0.0.1:0").unwrap();
        silent.set_nonblocking(true).unwrap();
        let url = format!("http://{}", silent.local_addr().unwrap());
        let folder = tempfile::tempdir().unwrap();
        let mut player = Player::new(protocol(false));
        for load in [load_first, !load_first] {
            if load {
                player.data(wire::NET_LOAD, &url, "", folder.path(), 1, &["settings"]);
            } else {
                player.sign_in(&url, "", folder.path(), "play");
            }
            run_for(&mut [&mut player], Duration::from_millis(700));
        }
        let requests: Vec<_> = std::iter::from_fn(|| silent.accept().ok()).collect();
        assert_eq!(requests.len(), 1, "the load first: {load_first}");
    }
}

/// Fault 5 of the design: what could not be read must not look like nothing saved, or a room would write its defaults
/// over the player's progress.
#[test]
fn a_room_is_told_when_saved_data_cannot_be_read() {
    let (db, told) = (Db::open_in_memory(), Told::default());
    let arena = Arena(protocol(false), Some(told.clone()), Seats::default());
    let server = Server::start(arena, free_port(), db.clone());
    let folder = tempfile::tempdir().unwrap();
    let join = |name: &str, joins: usize| {
        let mut player = Player::new(protocol(false));
        player.sign_in(&server.url, name, folder.path(), "play");
        run_until(&mut [&mut player], "answered", SOON, |g| {
            g[0].status == wire::NET_ONLINE && told.lock().unwrap().len() == joins
        });
        player
    };
    let _one = join("one", 1);
    let progress = vec!["progress".to_owned()];
    assert_eq!(*told.lock().unwrap(), [(progress.clone(), 0, false)]);
    db.blocking().execute_batch("DROP TABLE player_data").unwrap();
    let _two = join("two", 2);
    assert_eq!(told.lock().unwrap()[1], (progress, 0, true));
}

/// How many accounts the server has.
fn accounts(db: &Db) -> i64 {
    let count = db.blocking().query_one("SELECT COUNT(*) FROM accounts", ());
    count.unwrap().unwrap()
}

/// How many secrets the device of `folder` keeps.
fn secrets(folder: &Path) -> i64 {
    let device = Db::open(folder.join("online.db"));
    let count = device.blocking().query_one("SELECT COUNT(*) FROM space3d_kv", ());
    count.unwrap().unwrap()
}

#[test]
fn a_deleted_account_leaves_the_room_and_the_device_forgets_it() {
    let db = Db::open_in_memory();
    let server = server(free_port(), db.clone());
    let (url, folder) = (&server.url, tempfile::tempdir().unwrap());
    let mut player = Player::new(protocol(false));
    player.sign_in(url, "", folder.path(), "play");
    let online = |g: &[&Game]| g[0].status == wire::NET_ONLINE;
    run_until(&mut [&mut player], "in a room", SOON, online);
    let first = player.game().player;
    player.data(wire::NET_SAVE, url, "", folder.path(), 1, &["settings", "loud"]);
    assert_eq!(player.answers(1), [done(1)]);
    assert_eq!((accounts(&db), secrets(folder.path())), (1, 1));

    // A save asked for while the account is being deleted would bring the data back: it fails.
    player.data(wire::NET_DELETE_ACCOUNT, url, "", folder.path(), 2, &[]);
    player.data(wire::NET_SAVE, url, "", folder.path(), 3, &["settings", "quiet"]);
    assert_eq!(player.answers(2), [failed(3, "the account is being deleted"), done(2)]);
    assert_eq!((accounts(&db), secrets(folder.path())), (0, 0));
    run_until(&mut [&mut player], "out of the room", SOON, |g| {
        !g[0].owns && g[0].status == wire::NET_OFFLINE
    });
    run_for(&mut [&mut player], Duration::from_millis(500));
    assert_eq!(accounts(&db), 0, "nothing signs in again by itself");
    assert_eq!(*player.client().state(), ConnectionState::Idle);

    // The next sign-in is a new account.
    player.sign_in(url, "", folder.path(), "play");
    run_until(&mut [&mut player], "in a room again", SOON, online);
    let second = player.game().player;
    assert!(second != first && second != 0, "{first} {second}");

    // Deleted and connected again in one tick: the old account goes first, and the room is a new account's.
    player.data(wire::NET_DELETE_ACCOUNT, url, "", folder.path(), 4, &[]);
    player.sign_in(url, "", folder.path(), "play");
    assert_eq!(player.answers(1), [done(4)]);
    run_until(&mut [&mut player], "in a room as another", SOON, |g| {
        g[0].status == wire::NET_ONLINE && g[0].player != second
    });
    assert_eq!((accounts(&db), secrets(folder.path())), (1, 1));
}

#[test]
fn a_deletion_that_does_not_reach_the_server_leaves_the_account() {
    let (port, db) = (free_port(), Db::open_in_memory());
    let first = server(port, db.clone());
    let (url, folder) = (first.url.clone(), tempfile::tempdir().unwrap());
    let mut player = Player::new(protocol(false));
    player.data(wire::NET_LOAD, &url, "", folder.path(), 1, &["settings"]);
    assert_eq!(player.answers(1), [done(1)]);
    drop(first);

    // Asked twice before there is an answer: both are told the same.
    player.data(wire::NET_DELETE_ACCOUNT, &url, "", folder.path(), 2, &[]);
    player.data(wire::NET_DELETE_ACCOUNT, &url, "", folder.path(), 3, &[]);
    let why = format!("cannot reach {url}");
    assert_eq!(player.answers(2), [failed(2, &why), failed(3, &why)]);
    assert_eq!((accounts(&db), secrets(folder.path())), (1, 1));

    let _second = server(port, db.clone());
    player.data(wire::NET_DELETE_ACCOUNT, &url, "", folder.path(), 4, &[]);
    let ws = "ws://127.0.0.1:1/play";
    player.data(wire::NET_DELETE_ACCOUNT, ws, "", folder.path(), 5, &[]);
    let needs = "deleting an account needs a server with accounts: connect with https://host";
    assert_eq!(player.answers(2), [done(4), failed(5, needs)]);
    assert_eq!((accounts(&db), secrets(folder.path())), (0, 0));
}

/// Two running copies with one account, as two browser tabs have: the one that did not delete it does not make it anew.
#[test]
fn another_running_copy_does_not_bring_a_deleted_account_back() {
    let db = Db::open_in_memory();
    let server = server(free_port(), db.clone());
    let (url, folder) = (&server.url, tempfile::tempdir().unwrap());
    let (mut one, mut two) = (Player::new(protocol(false)), Player::new(protocol(false)));
    one.data_of_kim(wire::NET_SAVE, url, folder.path(), 1, &["settings", "loud"]);
    assert_eq!(one.answers(1), [done(1)]);
    two.data_of_kim(wire::NET_LOAD, url, folder.path(), 2, &["settings"]);
    assert_eq!(two.answers(1), [value(2, "loud")]);
    assert_eq!((accounts(&db), secrets(folder.path())), (1, 1));

    one.data_of_kim(wire::NET_DELETE_ACCOUNT, url, folder.path(), 3, &[]);
    assert_eq!(one.answers(1), [done(3)]);
    // The other one saves by itself, as a game does: it does not sign in again, nor for a deletion of its own.
    two.data_of_kim(wire::NET_SAVE, url, folder.path(), 4, &["settings", "quiet"]);
    two.data_of_kim(wire::NET_DELETE_ACCOUNT, url, folder.path(), 5, &[]);
    let gone = "the account was deleted on this device";
    assert_eq!(two.answers(2), [failed(4, gone), failed(5, gone)]);
    assert_eq!((accounts(&db), secrets(folder.path())), (0, 0));

    // Connecting anew is a sign-in of its own, with a new account.
    two.sign_in(url, "kim", folder.path(), "play");
    run_until(&mut [&mut two], "in a room", SOON, |g| g[0].status == wire::NET_ONLINE);
    two.data_of_kim(wire::NET_LOAD, url, folder.path(), 6, &["settings"]);
    assert_eq!(two.answers(1), [done(6)]);
    assert_eq!((accounts(&db), secrets(folder.path())), (1, 1));
}

/// Two copies with one account, and the one that does not delete it saves while the deletion is under way: the server
/// gives its device no new account, which nothing could delete once the first copy has forgotten the secret.
#[test]
fn a_copy_that_saves_while_the_account_is_deleted_does_not_make_it_anew() {
    let db = Db::open_in_memory();
    let server = server(free_port(), db.clone());
    let proxy = Proxy::start(&server.url);
    let (url, folder) = (&proxy.url, tempfile::tempdir().unwrap());
    let (mut one, mut two) = (Player::new(protocol(false)), Player::new(protocol(false)));
    one.data_of_kim(wire::NET_SAVE, url, folder.path(), 1, &["settings", "loud"]);
    assert_eq!(one.answers(1), [done(1)]);
    two.data_of_kim(wire::NET_LOAD, url, folder.path(), 2, &["settings"]);
    assert_eq!(two.answers(1), [value(2, "loud")]);

    // The server has deleted the account, and the first copy does not know it yet: it keeps the secret.
    proxy.hold.store(true, SeqCst);
    one.data_of_kim(wire::NET_DELETE_ACCOUNT, url, folder.path(), 3, &[]);
    run_until(&mut [&mut one], "deleted at the server", SOON, |_| accounts(&db) == 0);
    two.data_of_kim(wire::NET_SAVE, url, folder.path(), 4, &["settings", "quiet"]);
    assert_eq!(two.answers(1), [failed(4, "the account of this device was deleted")]);
    assert_eq!((accounts(&db), secrets(folder.path())), (0, 1));

    proxy.hold.store(false, SeqCst);
    assert_eq!(one.answers(1), [done(3)]);
    assert_eq!((accounts(&db), secrets(folder.path())), (0, 0));
}

/// Deleted by somebody else (the operator, or a deletion whose answers were all lost) while the device keeps the
/// secret: a load says so, and the player's own deletion is done, with no account made to be deleted.
#[test]
fn a_device_whose_account_is_deleted_elsewhere_is_told_so_and_can_delete_it() {
    let db = Db::open_in_memory();
    let server = server(free_port(), db.clone());
    let (url, folder) = (&server.url, tempfile::tempdir().unwrap());
    let mut player = Player::new(protocol(false));
    player.data_of_kim(wire::NET_SAVE, url, folder.path(), 1, &["settings", "loud"]);
    assert_eq!(player.answers(1), [done(1)]);
    drop(player);
    delete_elsewhere(url, folder.path());
    assert_eq!((accounts(&db), secrets(folder.path())), (0, 1));

    // The next run.
    let mut player = Player::new(protocol(false));
    player.data_of_kim(wire::NET_LOAD, url, folder.path(), 2, &["settings"]);
    assert_eq!(player.answers(1), [failed(2, "the account of this device was deleted")]);
    player.data_of_kim(wire::NET_DELETE_ACCOUNT, url, folder.path(), 3, &[]);
    assert_eq!(player.answers(1), [done(3)]);
    assert_eq!((accounts(&db), secrets(folder.path())), (0, 0));
}

/// Delete the account whose secret the device of `folder` keeps, as another client of the server does: the device
/// hears nothing of it.
fn delete_elsewhere(url: &str, folder: &Path) {
    let device = Db::open(folder.join("online.db"));
    let secret = device
        .blocking()
        .query_one::<String>("SELECT value FROM space3d_kv", ());
    let secret: DeviceCredentials = serde_json::from_str(&secret.unwrap().unwrap()).unwrap();
    let client = PlayerServiceClient::new(&Http::new(), url);
    client.login_guest(&secret, None).block().unwrap().unwrap();
    client.delete_account(None).block().unwrap().unwrap();
}

/// A deletion asked for before the first sign-in makes no account to delete: at the wrong server, it would say "done".
#[test]
fn a_device_without_an_account_is_told_so() {
    let db = Db::open_in_memory();
    let server = server(free_port(), db.clone());
    let (url, folder) = (&server.url, tempfile::tempdir().unwrap());
    let mut player = Player::new(protocol(false));
    player.data(wire::NET_DELETE_ACCOUNT, url, "", folder.path(), 1, &[]);
    let none = format!("this device has no account at {url}: nothing was deleted");
    assert_eq!(player.answers(1), [failed(1, &none)]);
    assert_eq!((accounts(&db), secrets(folder.path())), (0, 0));
}

#[test]
fn a_deletion_during_a_search_ends_it() {
    let db = Db::open_in_memory();
    let wait = Duration::from_secs(60);
    let server = matching(free_port(), db.clone(), 2, 1, wait, Seats::default());
    let folder = tempfile::tempdir().unwrap();
    let mut player = Player::new(protocol(false));
    player.look_for(&server.url, "", folder.path(), "versus");
    run_until(&mut [&mut player], "searching", SOON, |g| searching(g[0]));
    player.data(wire::NET_DELETE_ACCOUNT, &server.url, "", folder.path(), 1, &[]);
    assert_eq!(player.answers(1), [done(1)]);
    run_until(&mut [&mut player], "not searching", SOON, |g| {
        !g[0].owns && g[0].status == wire::NET_OFFLINE
    });
    run_for(&mut [&mut player], Duration::from_millis(1500));
    assert_eq!((accounts(&db), secrets(folder.path())), (0, 0));
}

/// A game whose rooms put each player who joins on the board "points", with 10 more than the one before.
struct Scoring(Arc<Protocol>, Arc<AtomicUsize>);

impl GameDefinition for Scoring {
    fn game_id(&self) -> &str {
        "Demo"
    }

    fn modes(&self) -> Vec<String> {
        vec!["play".into()]
    }

    fn protocol(&self, app: &mut App) {
        install(&self.0, app);
        app.insert_resource(host());
    }

    fn build_room(&self, app: &mut App, _spec: &RoomSpec) {
        let (mut joined, count) = (EventReader::default(), self.1.clone());
        app.add_system_named(Stage::Update, "score", move |ctx| {
            let players: Vec<PlayerId> = joined
                .read(ctx.resources.expect::<Events<PlayerJoined>>())
                .map(|joined: &PlayerJoined| joined.identity.player)
                .collect();
            let control = ctx.resources.expect_mut::<RoomControl>();
            for player in players {
                let score = 10 * (count.fetch_add(1, Relaxed) as i64 + 1);
                control.submit_score("points", player, score);
            }
        });
    }

    fn recovery_policy(&self, _spec: &RoomSpec) -> RecoveryPolicy {
        RecoveryPolicy::Abandon
    }
}

fn scores(id: u32, rows: &str) -> (u32, u32, String) {
    (id, wire::DATA_SCORES, rows.into())
}

#[test]
fn the_scores_of_the_rooms_are_read_by_players() {
    let game = Scoring(protocol(false), Arc::default());
    let server = Server::start(game, free_port(), Db::open_in_memory());
    let (url, folder) = (&server.url, tempfile::tempdir().unwrap());
    let join = |name: &str| {
        let mut player = Player::new(protocol(false));
        let folder = folder.path().to_str().unwrap();
        player.command(wire::NET_SIGN_IN, &[url, name, "", folder, "play"]);
        run_until(&mut [&mut player], "in a room", SOON, |g| {
            g[0].status == wire::NET_ONLINE
        });
        player
    };
    // Each with an account of their own, as two copies on one computer have.
    let mut one = join("one");
    let _two = join("two");
    // The scores go by way of the rooms' outbox: in a moment.
    let started = Instant::now();
    for id in 1.. {
        one.leaderboard(url, folder.path(), id, "points", 10);
        let answer = one.answers(1).remove(0);
        if answer == scores(id, "1 two 20, 2 one 10*") {
            break;
        }
        assert!(started.elapsed() < SOON, "{answer:?}");
        run_for(&mut [&mut one], Duration::from_millis(50));
    }
    one.data(wire::NET_MY_SCORE, url, "", folder.path(), 100, &["points"]);
    one.leaderboard(url, folder.path(), 101, "points", 1);
    one.data(wire::NET_MY_SCORE, url, "", folder.path(), 102, &["empty"]);
    one.leaderboard(url, folder.path(), 103, "empty", 10);
    assert_eq!(
        one.answers(4),
        [
            scores(100, "2 one 10*"),
            scores(101, "1 two 20"),
            scores(102, ""),
            scores(103, ""),
        ]
    );

    // Without a room, on another computer: it signs in by itself, and is on no board.
    let elsewhere = tempfile::tempdir().unwrap();
    let mut viewer = Player::new(protocol(false));
    viewer.leaderboard(url, elsewhere.path(), 1, "points", 10);
    viewer.data(wire::NET_MY_SCORE, url, "", elsewhere.path(), 2, &["points"]);
    let ws = "ws://127.0.0.1:1/play";
    viewer.data(wire::NET_MY_SCORE, ws, "", elsewhere.path(), 3, &["points"]);
    assert_eq!(
        viewer.answers(3),
        [
            scores(1, "1 two 20, 2 one 10"),
            scores(2, ""),
            failed(3, "leaderboards need a server with accounts: connect with https://host"),
        ]
    );
}
