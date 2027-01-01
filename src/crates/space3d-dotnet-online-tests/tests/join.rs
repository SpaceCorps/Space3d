//! The way into a room, matches, lobbies, the player's saved data and the leaderboards: a real server on this
//! machine, and players whose C# is played by Rust.
#![cfg(not(target_arch = "wasm32"))]

mod common;
#[path = "join/deletion.rs"]
mod deletion;
#[path = "join/lobbies.rs"]
mod lobbies;
#[path = "join/matches.rs"]
mod matches;
#[path = "join/player_data.rs"]
mod player_data;
#[path = "join/scores.rs"]
mod scores;

use common::{Answer, Fake, Server, free_port, tokens};
use space3d::platform::ActionMap;
use space3d::prelude::*;
use space3d_db::Db;
use space3d_dotnet_client::Hooks;
use space3d_dotnet_host::{Bridge, BridgePlugin, Reader, Rules, Writer, call};
use space3d_dotnet_schema::{MovementHost, Pose, Protocol, install};
use space3d_dotnet_wire as wire;
use space3d_replication::PlayerId;
use space3d_replication::client::{ConnectionState, NetClient};
use space3d_replication::server::PlayerJoined;
use space3d_server::config::QueueConfig;
use space3d_server::game::{GameDefinition, RecoveryPolicy, RoomSpec};
use space3d_server::gs::room::{PlayerDataLoaded, RoomControl};
use std::ffi::c_void;
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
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
    /// The ticks of the game so far: what is here is what the engine said at the last one.
    ticks: u64,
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
        game.ticks += 1;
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

/// C# samples the connection once per update. A local handshake may finish between two samples.
fn entered_room(seen: &[u32], from: u32) -> bool {
    seen.ends_with(&[from, wire::NET_CONNECTING, wire::NET_ONLINE]) || seen.ends_with(&[from, wire::NET_ONLINE])
}

#[test]
fn entering_a_room_needs_the_expected_origin_and_a_successful_handshake() {
    use wire::{NET_CONNECTING, NET_LOBBY, NET_OFFLINE, NET_ONLINE, NET_SEARCHING};
    for from in [NET_SEARCHING, NET_LOBBY] {
        assert!(entered_room(&[NET_OFFLINE, from, NET_CONNECTING, NET_ONLINE], from));
        assert!(entered_room(&[NET_OFFLINE, from, NET_ONLINE], from));
        assert!(!entered_room(&[NET_CONNECTING, NET_ONLINE], from));
        assert!(!entered_room(&[from, NET_OFFLINE, NET_ONLINE], from));
        assert!(!entered_room(&[from, NET_CONNECTING], from));
    }
    assert!(!entered_room(&[NET_LOBBY, NET_ONLINE], NET_SEARCHING));
    assert!(!entered_room(&[NET_SEARCHING, NET_ONLINE], NET_LOBBY));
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
    // A service of the test's own, which holds its answer to every try after the first until the game was seen on the
    // way: a try that is refused at once can be over between two ticks of the game, which then never sees it.
    let (answer, held) = std::sync::mpsc::channel::<()>();
    let asked = AtomicUsize::new(0);
    let server = Fake::start(move |path| match path {
        "/v1/play/quick" => {
            if asked.fetch_add(1, Relaxed) > 0 {
                let _ = held.recv_timeout(SOON);
            }
            Answer::json(404, r#"{"code":"unknown_mode","message":"no server hosts this mode"}"#)
        }
        // The sign-in, with tokens that last until 2100.
        _ => Answer::json(200, tokens("ann", 4_102_444_800_000)),
    });
    let folder = tempfile::tempdir().unwrap();
    let mut player = Player::new(protocol(false));
    let connecting = |g: &[&Game]| g[0].status == wire::NET_CONNECTING;
    let given_up = |g: &[&Game]| gave_up(g[0]);
    player.sign_in(&server.url, "", folder.path(), "duel");
    run_until(&mut [&mut player], "given up", SOON, given_up);
    player.sign_in(&server.url, "", folder.path(), "duel");
    // Looked at while the second try waits for its room, not while it waits to start. The game hears of the sign-in
    // only at its ticks, so one has to come after the request.
    let rooms_asked = || server.asked().iter().filter(|path| *path == "/v1/play/quick").count();
    run_until(&mut [&mut player], "asking again", SOON, |_| rooms_asked() == 2);
    let ticks = player.game().ticks;
    run_until(&mut [&mut player], "trying again", SOON, |g| {
        g[0].ticks > ticks && connecting(g)
    });
    assert_eq!(player.game().why, "the server has no mode 'duel'");
    answer.send(()).unwrap();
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
    // When each request came.
    let came = Arc::new(Mutex::new(Vec::new()));
    let kept = came.clone();
    let server = Fake::start(move |_| {
        kept.lock().unwrap().push(Instant::now());
        Answer::json(
            429,
            r#"{"code":"rate_limited","message":"slow down","retry_after_ms":0}"#,
        )
    });
    let folder = tempfile::tempdir().unwrap();
    let mut player = Player::new(protocol(false));
    player.sign_in(&server.url, "", folder.path(), "play");
    // The three seconds start with the first request: a new device makes its secret before it asks.
    let started = Instant::now();
    while came.lock().unwrap().is_empty() {
        assert!(started.elapsed() < SOON, "it never asked");
        run_for(&mut [&mut player], Duration::from_millis(4));
    }
    let first = came.lock().unwrap()[0];
    let three = Duration::from_secs(3);
    run_for(&mut [&mut player], three.saturating_sub(first.elapsed()));
    let asked = came.lock().unwrap().iter().filter(|&&at| at - first < three).count();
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
