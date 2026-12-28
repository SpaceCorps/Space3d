//! The server of C# games with the engine's in-memory clients. The C# side is played by Rust functions. The results of
//! a room are tried with a real player service too (the engine's test cluster).
#![cfg(not(target_arch = "wasm32"))]

use space3d_core::{App, Entity, EventReader, Events};
use space3d_dotnet_schema::{CsInput, Look, MessageSlot, MovementHost, Pose, Protocol, StateSlot, install};
use space3d_dotnet_server::CsGame;
use space3d_dotnet_server::abi::{self, Callbacks, ModeEntry, RoomInfo};
use space3d_replication::api::{Assignment, CreateLobbyRequest, LeaderboardRow, PlayerDataEntry, SessionTokens};
use space3d_replication::client::{ConnectionState, FailReason, Mispredicted, NetClient};
use space3d_replication::harness::{ClientHandle, ClientSpec, HarnessConfig, NetHarness};
use space3d_replication::protocol::handshake::{DisconnectCode, RejectCode};
use space3d_replication::server::{PlayerJoined, PlayerLeft};
use space3d_replication::{AppReplicationExt, ControlledBy, FromServer, MatchId, NetId, PlayerId, Simulated};
use space3d_server::config::QueueConfig;
use space3d_server::game::{GameDefinition, RoomSpec};
use space3d_server::gs::room::{MatchResult, PlayerDataLoaded, RoomControl, RoomRequest};
use space3d_server::lifecycle::LifecycleHandle;
use space3d_server::testing::{TestCluster, TestClusterConfig};
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::time::Duration;

const SPEED: f32 = 5.0;
/// The messages of the game, in the order of the description.
const SAID: u32 = 0;
const SAY: usize = 1;

/// The description of the game of these tests, as C# writes it. `changed`: with one more field in the replicated
/// struct, as after an edit of the game. `aim`: with a third field in the input, the thing that a player aims at.
fn description(changed: bool, aim: bool) -> Vec<u8> {
    const U32: u8 = 7;
    const U64: u8 = 9;
    const F32: u8 = 10;
    const TEXT: u8 = 16;
    const ENTITY: u8 = 19;

    struct Writer(Vec<u8>);
    impl Writer {
        fn str(&mut self, s: &str) {
            self.0.push(s.len() as u8);
            self.0.extend_from_slice(s.as_bytes());
        }
        fn field(&mut self, name: &str, kind: u8) {
            self.str(name);
            self.0.extend_from_slice(&[kind, 0]);
        }
        fn text(&mut self, name: &str, max: u16) {
            self.field(name, TEXT);
            self.0.extend_from_slice(&max.to_le_bytes());
        }
    }

    let mut w = Writer(b"S3NP\x01".to_vec());
    w.str("Demo");
    // The input: two floats, and a thing.
    w.0.push(if aim { 3 } else { 2 });
    w.field("x", F32);
    w.field("z", F32);
    if aim {
        w.field("aim", ENTITY);
    }
    // One replicated struct.
    w.0.push(1);
    w.str("Demo.Runner");
    w.0.push(0);
    w.0.push(if changed { 2 } else { 1 });
    w.field("steps", U32);
    if changed {
        w.field("stamina", F32);
    }
    // Two messages: from the server (reliable), from a client (reliable).
    w.0.push(2);
    w.str("Demo.Said");
    w.0.extend_from_slice(&[2, 1, 3]);
    w.field("player", U64);
    w.text("text", 40);
    w.field("who", ENTITY);
    w.str("Demo.Say");
    w.0.extend_from_slice(&[1, 1, 1]);
    w.text("text", 40);
    // One movement function, moving the runner.
    w.0.push(1);
    w.str("Demo.Move.Runner");
    w.0.push(0);
    w.0
}

/// The C# room of these tests: each player has a runner; what a player says, everyone hears. `load <key>` and
/// `save <key> <value>` ask for the player's saved data; `score <board> <score>` submits a score of the sender; `end`
/// (or `end <winning team>`) ends the match with the sender first and the others second, `end-tie` with the others
/// first and the sender second; `shut`, `open` and `open?` are whether newcomers are let in; `close <why>` closes the
/// room; `who` tells the sender's team and rating, and `lobby?` whether the room is a lobby's.
#[derive(Default)]
struct Room {
    runners: Vec<(u64, u64)>,
    requests: u32,
    /// Each player's team and rating, as they joined.
    who: Vec<(u64, i32, f64)>,
    mode: String,
    lobby: u32,
}

/// Tell everyone `words` in the name of `player`. 1 if it was sent.
unsafe fn tell_all(ctx: *mut c_void, player: u64, words: &str) -> u32 {
    let said = [&player.to_le_bytes()[..], &text(words), &0u64.to_le_bytes()].concat();
    // SAFETY: the context is that of the call that runs.
    unsafe { abi::s3ds_send(ctx, SAID, 0, 0, said.as_ptr(), said.len() as u32) }
}

unsafe fn load(ctx: *mut c_void, player: u64, key: &str, request: u32) -> u32 {
    // SAFETY: the context is that of the call that runs.
    unsafe { abi::s3ds_load(ctx, player, key.as_ptr(), key.len() as u32, request) }
}

unsafe fn save(ctx: *mut c_void, player: u64, key: &str, value: &str) -> u32 {
    let (key_len, value_len) = (key.len() as u32, value.len() as u32);
    // SAFETY: the context is that of the call that runs.
    unsafe { abi::s3ds_save(ctx, player, key.as_ptr(), key_len, value.as_ptr(), value_len) }
}

/// An error of C#: the text of the exception.
unsafe fn throw(error: *mut u8, room: u32, text: &str) -> u32 {
    let n = text.len().min(room as usize);
    // SAFETY: the caller gives a buffer of `room` bytes.
    unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), error, n) };
    n as u32
}

unsafe extern "C" fn room_new(
    _context: *mut c_void,
    info: *const RoomInfo,
    room: *mut *mut c_void,
    error: *mut u8,
    error_room: u32,
) -> u32 {
    // SAFETY: the server gives both.
    unsafe {
        if (*info).tick_hz != 60.0 || (*info).max_players == 0 {
            return throw(error, error_room, "a strange room");
        }
        let mode = std::slice::from_raw_parts((*info).mode, (*info).mode_len as usize);
        let mode = String::from_utf8_lossy(mode).into_owned();
        *room = Box::into_raw(Box::new(Room {
            mode,
            lobby: (*info).lobby,
            ..Default::default()
        }))
        .cast();
    }
    0
}

unsafe extern "C" fn room_free(room: *mut c_void) {
    // SAFETY: made by `room_new` and freed once.
    drop(unsafe { Box::from_raw(room.cast::<Room>()) });
}

unsafe extern "C" fn start(_: *mut c_void, _: *mut c_void, _: u32, _: *mut u8, _: u32) -> u32 {
    0
}

unsafe extern "C" fn joined(
    room: *mut c_void,
    ctx: *mut c_void,
    player: u64,
    name: *const u8,
    name_len: u32,
    team: i32,
    rating: f64,
    error: *mut u8,
    error_room: u32,
) -> u32 {
    let look = "models/runner.glb";
    let pose = Pose {
        position: [0.0; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: [1.0; 3],
    };
    // No steps yet; a changed game's struct has a second field.
    let zero = [0u8; 8];
    // SAFETY: the room of this call, its context and the name are given by the server.
    unsafe {
        let thing = abi::s3ds_spawn(ctx, look.as_ptr(), look.len() as u32, &pose, player, name, name_len);
        let set = |len| abi::s3ds_set_state(ctx, thing, 0, zero.as_ptr(), len) == 1;
        if thing == 0 || !(set(4) || set(8)) {
            return throw(error, error_room, "no runner");
        }
        let room = &mut *room.cast::<Room>();
        room.runners.push((player, thing));
        room.who.push((player, team, rating));
    }
    0
}

unsafe extern "C" fn left(room: *mut c_void, ctx: *mut c_void, player: u64, _: *mut u8, _: u32) -> u32 {
    // SAFETY: made by `room_new`; the context is that of this call.
    unsafe {
        let room = &mut *room.cast::<Room>();
        room.runners.retain(|(p, _)| *p != player);
        room.who.retain(|(p, ..)| *p != player);
        save(ctx, player, "last", "left");
    }
    0
}

unsafe extern "C" fn loaded(
    _: *mut c_void,
    ctx: *mut c_void,
    player: u64,
    request: u32,
    found: u32,
    value: *const u8,
    len: u32,
    _: *mut u8,
    _: u32,
) -> u32 {
    // SAFETY: the server gives the value with its length, and the context of this call.
    unsafe {
        let value = String::from_utf8_lossy(std::slice::from_raw_parts(value, len as usize));
        tell_all(ctx, player, &format!("{request} {found} {value}"));
    }
    0
}

unsafe extern "C" fn message(
    room: *mut c_void,
    ctx: *mut c_void,
    player: u64,
    index: u32,
    bytes: *const u8,
    len: u32,
    error: *mut u8,
    error_room: u32,
) -> u32 {
    // SAFETY: the server gives the bytes and a checked message; the room is this call's.
    unsafe {
        let bytes = std::slice::from_raw_parts(bytes, len as usize);
        if index as usize != SAY {
            return throw(error, error_room, "a message nobody waits for");
        }
        if &bytes[2..] == b"crash" {
            return throw(error, error_room, "System.InvalidOperationException: boom");
        }
        let words = String::from_utf8_lossy(&bytes[2..]);
        if let Some(asked) = words.strip_prefix("load ") {
            let room = &mut *room.cast::<Room>();
            room.requests += 1;
            if load(ctx, player, asked, room.requests) == 0 {
                tell_all(ctx, player, "refused");
            }
            return 0;
        }
        if let Some((key, value)) = words.strip_prefix("save ").and_then(|w| w.split_once(' ')) {
            if save(ctx, player, key, value) == 0 {
                tell_all(ctx, player, "refused");
            }
            return 0;
        }
        if results(room, ctx, player, &words) {
            return 0;
        }
        // The longest value, and one byte more.
        if &bytes[2..] == b"big" {
            let most = "a".repeat(16 * 1024);
            let taken = [
                save(ctx, player, "big", &most),
                save(ctx, player, "big", &format!("{most}a")),
            ];
            tell_all(ctx, player, &format!("big {} {}", taken[0], taken[1]));
            return 0;
        }
        if &bytes[2..] == b"name" {
            let (look, name) = ("models/sign.glb", "\u{20ac}".repeat(60));
            let pose = Pose {
                position: [0.0; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: [1.0; 3],
            };
            let (look_len, name_len) = (look.len() as u32, name.len() as u32);
            if abi::s3ds_spawn(ctx, look.as_ptr(), look_len, &pose, 0, name.as_ptr(), name_len) == 0 {
                return throw(error, error_room, "a long name stopped it");
            }
            return 0;
        }
        let mut thing = (*room.cast::<Room>())
            .runners
            .iter()
            .find(|(p, _)| *p == player)
            .map_or(0, |(_, thing)| *thing);
        // Instead of the sender's own thing, the one that their input names.
        if &bytes[2..] == b"aim" {
            let mut input = [0; 16];
            if abi::s3ds_input(ctx, thing, input.as_mut_ptr(), 16) != 1 {
                return throw(error, error_room, "no input");
            }
            thing = u64::from_le_bytes([8, 9, 10, 11, 12, 13, 14, 15].map(|i| input[i]));
            let mut pose = Pose {
                position: [0.0; 3],
                rotation: [0.0; 4],
                scale: [0.0; 3],
            };
            if abi::s3ds_pose(ctx, thing, &mut pose) != 1 {
                return throw(error, error_room, "not a thing of the room");
            }
        }
        let said = [&player.to_le_bytes()[..], bytes, &thing.to_le_bytes()].concat();
        if abi::s3ds_send(ctx, SAID, 0, 0, said.as_ptr(), said.len() as u32) != 1 {
            return throw(error, error_room, "not sent");
        }
    }
    0
}

/// The words about the results of a room; false for others.
unsafe fn results(room: *mut c_void, ctx: *mut c_void, player: u64, words: &str) -> bool {
    // SAFETY: the room is this call's.
    let room = unsafe { &*room.cast::<Room>() };
    let say = |said: String| {
        // SAFETY: the context is that of the call that runs.
        unsafe { tell_all(ctx, player, &said) };
    };
    if let Some((board, score)) = words.strip_prefix("score ").and_then(|w| w.split_once(' ')) {
        let (len, score) = (board.len() as u32, score.parse().expect("a score"));
        // SAFETY: the context is that of the call that runs, and the board has its length.
        if unsafe { abi::s3ds_submit_score(ctx, player, board.as_ptr(), len, score) } == 0 {
            say("refused".into());
        }
    } else if let Some(winning) = words.strip_prefix("end") {
        let mut players: Vec<abi::MatchPlayer> = room
            .who
            .iter()
            .map(|&(id, team, _)| abi::MatchPlayer {
                player: id,
                score: i64::from(id == player),
                place: if id == player { 1 } else { 2 },
                team,
            })
            .collect();
        if winning == "-bad" {
            players[0].player = 0;
        }
        if winning == "-tie" {
            players.iter_mut().for_each(|line| line.place = 3 - line.place);
        }
        let (count, winning) = (players.len() as u32, winning.trim().parse().unwrap_or(-1));
        // SAFETY: the context is that of the call that runs, and `players` has `count` lines.
        let ended = unsafe { abi::s3ds_end_match(ctx, players.as_ptr(), count, winning) };
        say(format!("ended {ended}"));
    } else if let Some(why) = words.strip_prefix("close ") {
        // SAFETY: the context is that of the call that runs, and `why` has its length.
        unsafe { abi::s3ds_close(ctx, why.as_ptr(), why.len() as u32) };
    } else if words == "shut" || words == "open" {
        // SAFETY: the context is that of the call that runs.
        unsafe { abi::s3ds_set_open(ctx, u32::from(words == "open")) };
    } else if words == "open?" {
        // SAFETY: the context is that of the call that runs.
        say(format!("open {}", unsafe { abi::s3ds_is_open(ctx) }));
    } else if words == "mode" {
        say(room.mode.clone());
    } else if words == "lobby?" {
        say(format!("lobby {}", room.lobby));
    } else if words == "who" {
        let found = room.who.iter().find(|(id, ..)| *id == player);
        say(found.map_or_else(String::new, |(_, team, rating)| format!("{team} {rating}")));
    } else {
        return false;
    }
    true
}

unsafe extern "C" fn tick(_: *mut c_void, _: *mut c_void, _: u32, _: *mut u8, _: u32) -> u32 {
    0
}

/// The movement function: walk as pressed, and count the steps.
unsafe extern "C" fn movement(
    _context: *mut c_void,
    _movement: u32,
    input: *const u8,
    input_len: u32,
    pose: *mut Pose,
    state: *mut u8,
    state_len: u32,
    dt: f32,
    error: *mut u8,
    error_room: u32,
) -> u32 {
    // SAFETY: the engine gives each with its length.
    unsafe {
        let input = std::slice::from_raw_parts(input, input_len as usize);
        if input[8..].iter().any(|b| *b != 0) {
            return throw(error, error_room, "a thing in a movement");
        }
        let state = std::slice::from_raw_parts_mut(state, state_len as usize);
        let x = f32::from_le_bytes([input[0], input[1], input[2], input[3]]);
        let z = f32::from_le_bytes([input[4], input[5], input[6], input[7]]);
        (*pose).position[0] += x * SPEED * dt;
        (*pose).position[2] += z * SPEED * dt;
        if x != 0.0 || z != 0.0 {
            let steps = u32::from_le_bytes([state[0], state[1], state[2], state[3]]) + 1;
            state[..4].copy_from_slice(&steps.to_le_bytes());
        }
        // A rule that goes wrong for a huge input.
        if x > 100.0 && state.len() == 8 {
            state[4..].copy_from_slice(&f32::NAN.to_le_bytes());
        }
    }
    0
}

fn game() -> CsGame {
    game_of(description(false, false))
}

fn game_of(protocol: Vec<u8>) -> CsGame {
    game_with(protocol, &[])
}

/// The game with the modes that C# names, each with its teams and the players of a team.
fn game_with(protocol: Vec<u8>, modes: &[(&str, u32, u32)]) -> CsGame {
    let modes: Vec<ModeEntry> = modes
        .iter()
        .map(|(name, teams, team_size)| ModeEntry {
            name: name.as_ptr(),
            name_len: name.len() as u32,
            teams: *teams,
            team_size: *team_size,
        })
        .collect();
    let callbacks = Callbacks {
        size: size_of::<Callbacks>() as u32,
        protocol_len: protocol.len() as u32,
        protocol: protocol.as_ptr(),
        context: std::ptr::null_mut(),
        room_new,
        room_free,
        start,
        joined,
        left,
        message,
        tick,
        loaded,
        movement,
        modes: modes.as_ptr(),
        mode_count: modes.len() as u32,
    };
    // SAFETY: the protocol and the modes live during the call, and the functions are those above.
    unsafe { CsGame::new(callbacks) }.expect("a protocol")
}

/// A server with one room of the game.
fn server(game: &CsGame) -> NetHarness {
    let spec = game.dev_room_spec();
    let mut config = HarnessConfig::default();
    config.server.game_id = game.game_id().to_owned();
    NetHarness::new(config, |app| {
        game.protocol(app);
        game.build_room(app, &spec);
    })
}

/// What a client holds down.
#[derive(Default)]
struct Keys(CsInput);

fn keys(x: f32, z: f32) -> Keys {
    Keys(CsInput::new(&[x.to_le_bytes(), z.to_le_bytes()].concat()))
}

/// What a client of the game registers: its protocol, its movement function and its input.
fn client_of(app: &mut App, protocol: &Arc<Protocol>) {
    install(protocol, app);
    // SAFETY: the movement function needs no context and does not unwind.
    app.insert_resource(unsafe { MovementHost::new(movement, std::ptr::null_mut()) });
    app.init_resource::<Keys>();
    app.set_input_sampler::<CsInput>(|ctx| {
        ctx.resources
            .get::<Keys>()
            .map_or_else(CsInput::default, |k| k.0.clone())
    });
}

fn join(h: &mut NetHarness, protocol: &Arc<Protocol>, name: &str) -> ClientHandle {
    join_as(h, protocol, ClientSpec::named(name))
}

fn join_as(h: &mut NetHarness, protocol: &Arc<Protocol>, spec: ClientSpec) -> ClientHandle {
    let protocol = protocol.clone();
    h.add_client(spec, move |app| client_of(app, &protocol))
}

/// The client's own runner.
fn mine(app: &App) -> Option<Entity> {
    app.world
        .query::<(Entity, &Look)>()
        .with::<&Simulated>()
        .iter()
        .next()
        .map(|(e, _)| e)
}

fn runners(app: &App) -> usize {
    app.world.query::<&Look>().iter().count()
}

/// The server's runner of a player.
fn runner_of(h: &NetHarness, c: ClientHandle) -> Entity {
    let player = h.player(c);
    h.server()
        .world
        .query::<(Entity, &ControlledBy)>()
        .with::<&Look>()
        .iter()
        .find(|(_, by)| by.0 == player)
        .map(|(e, _)| e)
        .expect("a runner")
}

fn pose(app: &App, e: Entity) -> Pose {
    Pose::from(*app.world.get::<&space3d_core::Transform>(e).expect("a transform"))
}

fn steps(app: &App, e: Entity) -> u32 {
    let state = app.world.get::<&StateSlot<0>>(e).expect("the runner's struct");
    u32::from_le_bytes(state.bytes().try_into().expect("4 bytes"))
}

/// The newest `Said` a client has heard: who said what about which of its entities.
fn heard(app: &App) -> Option<(u64, String, u64)> {
    let events = app.resources.get::<Events<FromServer<MessageSlot<0>>>>()?;
    said(&EventReader::default().read(events).last()?.message.0)
}

/// Step `ticks` ticks and give the words that the client hears meanwhile.
fn listen(h: &mut NetHarness, c: ClientHandle, reader: &mut EventReader, ticks: u32) -> Vec<String> {
    let mut words = Vec::new();
    for _ in 0..ticks {
        h.step();
        if let Some(events) = h.client(c).resources.get::<Events<FromServer<MessageSlot<0>>>>() {
            words.extend(
                reader
                    .read(events)
                    .filter_map(|got| said(&got.message.0).map(|(_, text, _)| text)),
            );
        }
    }
    words
}

/// The parts of a `Said`.
fn said(bytes: &[u8]) -> Option<(u64, String, u64)> {
    let player = u64::from_le_bytes(bytes[..8].try_into().ok()?);
    let n = usize::from(u16::from_le_bytes([bytes[8], bytes[9]]));
    let text = String::from_utf8(bytes[10..10 + n].to_vec()).ok()?;
    let who = u64::from_le_bytes(bytes[10 + n..].try_into().ok()?);
    Some((player, text, who))
}

fn say(h: &mut NetHarness, c: ClientHandle, bytes: Vec<u8>) {
    send(h.client_mut(c), bytes);
}

fn send(client: &mut App, bytes: Vec<u8>) {
    client
        .resources
        .expect_mut::<NetClient>()
        .send(&MessageSlot::<SAY>(bytes))
        .expect("connected");
}

fn text(text: &str) -> Vec<u8> {
    [&(text.len() as u16).to_le_bytes()[..], text.as_bytes()].concat()
}

fn joined_up(h: &mut NetHarness, clients: &[ClientHandle]) {
    assert!(
        h.run_until(600, |h| clients.iter().all(|c| h.client_net(*c).is_connected()
            && mine(h.client(*c)).is_some()
            && runners(h.client(*c)) == clients.len())),
        "{:?}",
        clients.iter().map(|c| h.client_net(*c).state()).collect::<Vec<_>>()
    );
}

#[test]
fn a_room_moves_each_player_and_carries_messages() {
    let game = game();
    let mut h = server(&game);
    let alice = join(&mut h, game.schema(), "alice");
    let bob = join(&mut h, game.schema(), "bob");
    joined_up(&mut h, &[alice, bob]);

    // Alice walks to the right for a second and stands.
    h.client_mut(alice).resources.insert(keys(1.0, 0.0));
    h.step_ticks(6);
    let (on_client, on_server) = (mine(h.client(alice)).unwrap(), runner_of(&h, alice));
    assert!(
        pose(h.client(alice), on_client).position[0] > pose(h.server(), on_server).position[0],
        "her own client is ahead of the server: it predicts"
    );
    h.step_ticks(54);
    h.client_mut(alice).resources.insert(keys(0.0, 0.0));
    h.step_ticks(90);

    let at = pose(h.server(), on_server);
    assert!(at.position[0] > 4.0 && at.position[0] < 6.0, "{at:?}");
    let walked = steps(h.server(), on_server);
    assert!(walked >= 50, "{walked}");
    assert_eq!(pose(h.client(alice), on_client), at);
    assert_eq!(steps(h.client(alice), on_client), walked);
    let mispredicted = h.client(alice).resources.expect::<Events<Mispredicted>>();
    assert_eq!(EventReader::default().read(mispredicted).count(), 0);
    let seen_by_bob = h.client_entity(bob, on_server).expect("bob sees her");
    assert_eq!(pose(h.client(bob), seen_by_bob), at);
    assert_eq!(steps(h.client(bob), seen_by_bob), walked);
    assert_eq!(
        h.client(bob).world.get::<&space3d_core::Name>(seen_by_bob).unwrap().0,
        "alice"
    );
    // Bob did not move.
    assert_eq!(pose(h.server(), runner_of(&h, bob)).position, [0.0; 3]);

    say(&mut h, alice, text("hello"));
    assert!(h.run_until(120, |h| heard(h.client(bob)).is_some()));
    let (player, said, who) = heard(h.client(bob)).unwrap();
    assert_eq!((player, said.as_str()), (h.player(alice).0, "hello"));
    // The thing in the message is the same one on bob's side.
    let entity = h.client_net(bob).entity(NetId(who as u32));
    assert_eq!(entity, Some(seen_by_bob));
}

#[test]
fn a_player_who_leaves_and_comes_again_within_one_tick_keeps_a_runner() {
    let game = game();
    let mut h = server(&game);
    let first = join(&mut h, game.schema(), "alice");
    joined_up(&mut h, &[first]);
    // The second opens its link now, so that its hello arrives in the tick in which the first one's leave does.
    let second = join(&mut h, game.schema(), "alice");
    h.client_mut(second).update(Duration::from_millis(16));
    h.client_mut(first).resources.expect_mut::<NetClient>().disconnect();
    h.step();
    let happened = &h.server().resources;
    let left = EventReader::default()
        .read(happened.expect::<Events<PlayerLeft>>())
        .count();
    let came = EventReader::default()
        .read(happened.expect::<Events<PlayerJoined>>())
        .count();
    assert_eq!((left, came), (1, 1), "she left and came in one tick");
    h.step_ticks(60);
    assert!(mine(h.client(second)).is_some(), "her runner was taken away");
    assert_eq!(runners(h.client(second)), 1);
}

#[test]
fn a_game_built_from_other_code_is_refused_and_told_why() {
    let game = game();
    let mut h = server(&game);
    let other = Protocol::parse(&description(true, false)).unwrap();
    let eve = join(&mut h, &other, "eve");
    assert!(h.run_until(600, |h| matches!(h.client_net(eve).state(), ConnectionState::Failed(_))));
    let ConnectionState::Failed(FailReason::Rejected(reject)) = h.client_net(eve).state() else {
        panic!("{:?}", h.client_net(eve).state());
    };
    assert_eq!(reject.code, RejectCode::SchemaMismatch);
    assert!(
        reject
            .message
            .contains("client and server are built from different code"),
        "{}",
        reject.message
    );
}

#[test]
fn a_client_that_sends_no_message_of_the_game_is_thrown_out() {
    let game = game();
    let mut h = server(&game);
    let mallory = join(&mut h, game.schema(), "mallory");
    let alice = join(&mut h, game.schema(), "alice");
    joined_up(&mut h, &[mallory, alice]);
    // A text that says it has 30 bytes and has one.
    say(&mut h, mallory, vec![30, 0, b'a']);
    assert!(h.run_until(120, |h| matches!(
        h.client_net(mallory).state(),
        ConnectionState::Failed(_)
    )));
    assert!(matches!(
        h.client_net(mallory).state(),
        ConnectionState::Failed(FailReason::Disconnected(DisconnectCode::ProtocolViolation, _))
    ));
    // Their runner left with them.
    assert!(h.run_until(120, |h| runners(h.client(alice)) == 1));
    assert!(h.client_net(alice).is_connected());
}

#[test]
fn an_error_in_the_room_fails_the_room_with_its_text() {
    let game = game();
    let mut h = server(&game);
    let alice = join(&mut h, game.schema(), "alice");
    joined_up(&mut h, &[alice]);
    say(&mut h, alice, text("crash"));
    // The engine catches this panic and rebuilds the room.
    let panic = catch_unwind(AssertUnwindSafe(|| h.step_ticks(30))).expect_err("the room fails");
    let said = panic.downcast_ref::<String>().expect("a message");
    assert!(
        said.contains("a message handler: System.InvalidOperationException: boom"),
        "{said}"
    );
}

#[test]
fn a_thing_that_a_player_names_in_their_input_is_the_rooms_own() {
    let game = game_of(description(false, true));
    let mut h = server(&game);
    let alice = join(&mut h, game.schema(), "alice");
    let bob = join(&mut h, game.schema(), "bob");
    joined_up(&mut h, &[alice, bob]);

    // Alice aims at bob's runner by the number her client knows it by, and walks: the movement does not get it.
    let bobs = runner_of(&h, bob);
    let seen = h.client_entity(alice, bobs).expect("alice sees him");
    let number = h.client_net(alice).net_id(seen).expect("its number");
    let input = [
        &1.0f32.to_le_bytes()[..],
        &0.0f32.to_le_bytes(),
        &u64::from(number.0).to_le_bytes(),
    ]
    .concat();
    h.client_mut(alice).resources.insert(Keys(CsInput::new(&input)));
    h.step_ticks(30);
    assert!(pose(h.server(), runner_of(&h, alice)).position[0] > 1.0);

    say(&mut h, alice, text("aim"));
    assert!(h.run_until(120, |h| heard(h.client(bob)).is_some()));
    let (_, _, who) = heard(h.client(bob)).unwrap();
    assert_eq!(h.client_net(bob).entity(NetId(who as u32)), mine(h.client(bob)));
}

#[test]
fn a_long_name_is_cut_and_does_not_stop_the_room() {
    let game = game();
    let mut h = server(&game);
    let alice = join(&mut h, game.schema(), "alice");
    joined_up(&mut h, &[alice]);
    say(&mut h, alice, text("name"));
    h.step_ticks(30);
    let longest = h
        .server()
        .world
        .query::<&space3d_core::Name>()
        .iter()
        .map(|name| name.0.clone())
        .max_by_key(String::len);
    // 42 of the 60: as many whole characters as go into 128 bytes.
    assert_eq!(longest, Some("\u{20ac}".repeat(42)));
}

#[test]
fn a_number_that_the_movement_cannot_keep_does_not_stay() {
    let game = game_of(description(true, false));
    let mut h = server(&game);
    let alice = join(&mut h, game.schema(), "alice");
    joined_up(&mut h, &[alice]);
    h.client_mut(alice).resources.insert(keys(1000.0, 0.0));
    h.step_ticks(10);
    let thing = runner_of(&h, alice);
    let state = h.server().world.get::<&StateSlot<0>>(thing).unwrap().bytes().to_vec();
    assert!(u32::from_le_bytes(state[..4].try_into().unwrap()) > 0, "it moved");
    assert_eq!(state[4..], 0.0f32.to_le_bytes());
}

#[test]
fn the_limit_of_messages_is_one_for_all_kinds_together() {
    let game = game();
    let spec = game.dev_room_spec();
    let mut config = HarnessConfig::default();
    config.server.game_id = game.game_id().to_owned();
    // More than the engine's limit of one kind (30 a second, 60 at once).
    config.server.limits.messages_per_sec = 500;
    let mut h = NetHarness::new(config, |app| {
        game.protocol(app);
        game.build_room(app, &spec);
    });
    let alice = join(&mut h, game.schema(), "alice");
    let bob = join(&mut h, game.schema(), "bob");
    joined_up(&mut h, &[alice, bob]);
    let mut reader = EventReader::default();
    let mut heard = 0;
    for tick in 0..60 {
        // 100 within four ticks: a packet holds only so many.
        if tick < 4 {
            for _ in 0..25 {
                say(&mut h, alice, text("hi"));
            }
        }
        h.step();
        let events = h.client(bob).resources.expect::<Events<FromServer<MessageSlot<0>>>>();
        heard += reader.read(events).count();
    }
    assert_eq!(heard, 100);
    assert!(h.client_net(alice).is_connected());
}

#[test]
fn rooms_are_of_the_mode_play() {
    assert_eq!(game().modes(), ["play"]);
    let room = game().dev_room_spec();
    assert_eq!((room.mode.as_str(), room.max_players), ("play", 16));
}

#[test]
fn each_mode_of_a_game_is_a_queue_of_its_name() {
    let modes = [("duel", 2, 1), ("play", 0, 8), ("solo", 0, 1)];
    let game = game_with(description(false, false), &modes);
    assert_eq!(game.modes(), ["duel", "play", "solo"]);
    let queues: Vec<_> = game
        .queues()
        .into_iter()
        .map(|q| (q.name, q.mode, q.teams, q.team_size, q.min_players, q.backfill))
        .collect();
    let queue =
        |name: &str, teams: u16, size: u16, least: u16| (name.to_owned(), name.to_owned(), teams, size, least, false);
    assert_eq!(
        queues,
        [queue("duel", 2, 1, 2), queue("play", 1, 8, 2), queue("solo", 1, 1, 1)]
    );
    // The developer's room is of "play", else of the first mode.
    let room = game.dev_room_spec();
    assert_eq!((room.mode.as_str(), room.max_players), ("play", 8));
    let room = game_with(description(false, false), &[("duel", 2, 3)]).dev_room_spec();
    assert_eq!((room.mode.as_str(), room.max_players), ("duel", 6));
}

/// What the room asked of the engine since the last look.
fn asked(h: &mut NetHarness) -> Vec<(PlayerId, String)> {
    let control = h.server_mut().resources.expect_mut::<RoomControl>();
    let requests = control.take().into_iter().map(|request| match request {
        RoomRequest::LoadPlayerData { player, keys } => (player, format!("load {}", keys.join(" "))),
        RoomRequest::WritePlayerData { player, key, value } => (player, format!("save {key} {value}")),
        RoomRequest::SubmitScore { board, player, score } => (player, format!("score {board} {score}")),
        RoomRequest::Close(why) => (PlayerId(0), format!("close {why}")),
        other => panic!("{other:?}"),
    });
    requests.collect()
}

/// Answer a load of `key`, as the engine does.
fn answer(h: &mut NetHarness, player: PlayerId, key: &str, value: Option<serde_json::Value>, failed: bool) {
    let entry = value.map(|value| PlayerDataEntry {
        key: key.into(),
        value,
        version: 1,
    });
    let loaded = PlayerDataLoaded {
        player,
        keys: vec![key.into()],
        entries: entry.into_iter().collect(),
        failed,
    };
    let events = h.server_mut().resources.expect_mut::<Events<PlayerDataLoaded>>();
    events.send(loaded);
}

/// Say each of `words` and give what comes back within a second.
fn exchange(h: &mut NetHarness, c: ClientHandle, reader: &mut EventReader, words: &[&str]) -> Vec<String> {
    for words in words {
        say(h, c, text(words));
    }
    listen(h, c, reader, 60)
}

#[test]
fn a_room_loads_one_key_of_a_player_at_a_time_and_is_told_what_is_there() {
    let game = game();
    let mut h = server(&game);
    let alice = join(&mut h, game.schema(), "alice");
    joined_up(&mut h, &[alice]);
    let player = h.player(alice);
    let mut reader = EventReader::default();
    let words = ["load settings", "load progress", "load nothing", "load settings"];
    assert_eq!(exchange(&mut h, alice, &mut reader, &words), [] as [&str; 0]);
    // One at a time: the engine's answer names the key, not the request.
    assert_eq!(asked(&mut h), [(player, "load settings".to_owned())]);
    let answers = [
        ("settings", Some("dark".into()), false, "1 0 dark"),
        (
            "progress",
            Some(serde_json::json!({ "level": 3 })),
            false,
            "2 0 {\"level\":3}",
        ),
        ("nothing", None, false, "3 1 "),
        // Not read: that is not the same as nothing saved.
        ("settings", None, true, "4 2 "),
    ];
    for (key, value, failed, told) in answers {
        // An answer for another key is not this load's.
        answer(&mut h, player, "other", None, false);
        answer(&mut h, player, key, value, failed);
        assert_eq!(listen(&mut h, alice, &mut reader, 60), [told]);
        asked(&mut h);
    }
}

#[test]
fn a_load_that_nothing_answers_fails_after_a_while() {
    let game = game();
    let mut h = server(&game);
    let alice = join(&mut h, game.schema(), "alice");
    joined_up(&mut h, &[alice]);
    let mut reader = EventReader::default();
    say(&mut h, alice, text("load settings"));
    assert_eq!(listen(&mut h, alice, &mut reader, 14 * 60), [] as [&str; 0]);
    assert_eq!(listen(&mut h, alice, &mut reader, 3 * 60), ["1 2 "]);
}

#[test]
fn a_player_who_left_is_told_nothing_and_their_answer_is_no_later_ones() {
    let game = game();
    let mut h = server(&game);
    let alice = join(&mut h, game.schema(), "alice");
    let bob = join(&mut h, game.schema(), "bob");
    joined_up(&mut h, &[alice, bob]);
    let player = h.player(alice);
    say(&mut h, alice, text("load settings"));
    h.step_ticks(30);
    assert_eq!(asked(&mut h), [(player, "load settings".to_owned())]);
    h.client_mut(alice).resources.expect_mut::<NetClient>().disconnect();
    let mut reader = EventReader::default();
    assert_eq!(listen(&mut h, bob, &mut reader, 30), [] as [&str; 0]);
    // What `left` saved for her is written all the same.
    assert_eq!(asked(&mut h), [(player, "save last \"left\"".to_owned())]);

    // She is back before the answer of before came: that one is not the answer of her new load.
    let again = join(&mut h, game.schema(), "alice");
    joined_up(&mut h, &[again, bob]);
    assert_eq!(h.player(again), player);
    say(&mut h, again, text("load settings"));
    assert_eq!(listen(&mut h, bob, &mut reader, 30), [] as [&str; 0]);
    assert_eq!(asked(&mut h), [], "it waits");
    answer(&mut h, player, "settings", Some("old".into()), false);
    assert_eq!(listen(&mut h, bob, &mut reader, 30), [] as [&str; 0]);
    assert_eq!(asked(&mut h), [(player, "load settings".to_owned())]);
    answer(&mut h, player, "settings", Some("new".into()), false);
    assert_eq!(listen(&mut h, bob, &mut reader, 30), ["2 0 new"]);
}

#[test]
fn a_room_saves_what_it_is_told_and_refuses_what_is_no_key_or_too_long() {
    let game = game();
    let mut h = server(&game);
    let alice = join(&mut h, game.schema(), "alice");
    joined_up(&mut h, &[alice]);
    let player = h.player(alice);
    let mut reader = EventReader::default();
    assert_eq!(
        exchange(&mut h, alice, &mut reader, &["save progress level 3"]),
        [] as [&str; 0]
    );
    assert_eq!(asked(&mut h), [(player, "save progress \"level 3\"".to_owned())]);
    let words = ["save bad/key x", "load bad/key", "load ", "save . x", "load .."];
    assert_eq!(exchange(&mut h, alice, &mut reader, &words), ["refused"; 5]);
    assert_eq!(asked(&mut h), []);
    assert_eq!(exchange(&mut h, alice, &mut reader, &["big"]), ["big 1 0"]);
    let most = "a".repeat(16 * 1024);
    assert_eq!(asked(&mut h), [(player, format!("save big \"{most}\""))]);
}

/// The result that the room asked the engine to record.
fn result(h: &mut NetHarness) -> MatchResult {
    let control = h.server_mut().resources.expect_mut::<RoomControl>();
    match &control.take()[..] {
        [RoomRequest::EndMatch(result)] => result.clone(),
        other => panic!("{other:?}"),
    }
}

fn is_refused(h: &mut NetHarness, c: ClientHandle) {
    assert!(h.run_until(600, |h| matches!(h.client_net(c).state(), ConnectionState::Failed(_))));
    let state = h.client_net(c).state();
    assert!(
        matches!(state, ConnectionState::Failed(FailReason::Rejected(reject)) if reject.code == RejectCode::RoomClosed),
        "{state:?}"
    );
}

#[test]
fn a_room_submits_scores_and_lets_newcomers_in_or_not() {
    let game = game();
    let mut h = server(&game);
    let alice = join(&mut h, game.schema(), "alice");
    joined_up(&mut h, &[alice]);
    let player = h.player(alice);
    let mut reader = EventReader::default();
    // A board keeps each player's highest, so a score that is not higher than an earlier one does not go out.
    let words = [
        "score arena.points 12",
        "score bad/board 1",
        "score .. 2",
        "score arena.points 12",
        "score arena.points 5",
        "score arena.points 13",
        "score arena.wins 1",
        "who",
        "open?",
    ];
    assert_eq!(
        exchange(&mut h, alice, &mut reader, &words),
        ["refused", "refused", "-1 1500", "open 1"]
    );
    let sent = ["score arena.points 12", "score arena.points 13", "score arena.wins 1"];
    assert_eq!(asked(&mut h), sent.map(|score| (player, score.to_owned())));

    assert_eq!(exchange(&mut h, alice, &mut reader, &["shut", "open?"]), ["open 0"]);
    let bob = join(&mut h, game.schema(), "bob");
    is_refused(&mut h, bob);
    assert_eq!(exchange(&mut h, alice, &mut reader, &["open", "open?"]), ["open 1"]);
    let carol = join(&mut h, game.schema(), "carol");
    joined_up(&mut h, &[alice, carol]);
    // Each player has their own best.
    let mut other = EventReader::default();
    assert!(exchange(&mut h, carol, &mut other, &["score arena.points 5"]).is_empty());
    assert_eq!(asked(&mut h), [(h.player(carol), "score arena.points 5".to_owned())]);

    assert_eq!(
        exchange(&mut h, alice, &mut reader, &["close bye", "close "]),
        [] as [&str; 0]
    );
    let closes = ["close bye", "close closed by the game"].map(|why| (PlayerId(0), why.to_owned()));
    assert_eq!(asked(&mut h), closes);
}

#[test]
fn the_result_of_a_match_names_the_room_and_its_players_and_shuts_the_room() {
    let game = game();
    let mut h = server(&game);
    let alice = join_as(&mut h, game.schema(), ClientSpec::named("alice").with_team(3));
    let bob = join(&mut h, game.schema(), "bob");
    joined_up(&mut h, &[alice, bob]);
    let (first, second) = (h.player(alice), h.player(bob));
    let mut reader = EventReader::default();
    assert_eq!(exchange(&mut h, alice, &mut reader, &["who"]), ["3 1500"]);
    // A line without a player is no result: nothing is asked and the room stays open.
    assert_eq!(
        exchange(&mut h, alice, &mut reader, &["end-bad", "open?"]),
        ["ended 0", "open 1"]
    );
    assert_eq!(asked(&mut h), []);

    assert_eq!(exchange(&mut h, alice, &mut reader, &["end 3"]), ["ended 1"]);
    let spec = game.dev_room_spec();
    let result = result(&mut h);
    // Without one of matchmaking, the match gets a number of its own, not the room's: the player service records a
    // number once, and a room can be made again under its number.
    assert_ne!(result.match_id, MatchId(spec.room_id.0));
    assert_eq!((result.room_id, result.mode.as_str()), (spec.room_id, "play"));
    assert!(result.started_ms > 0 && result.ended_ms >= result.started_ms);
    assert_eq!(result.winner_team, Some(3));
    let lines: Vec<_> = result
        .players
        .iter()
        .map(|p| (p.player, p.team, p.score, p.placement))
        .collect();
    assert_eq!(lines, [(first, Some(3), 1, Some(1)), (second, None, 0, Some(2))]);
    assert!(result.scores.is_empty());
    assert_eq!(exchange(&mut h, alice, &mut reader, &["open?"]), ["open 0"]);
    let carol = join(&mut h, game.schema(), "carol");
    is_refused(&mut h, carol);
    // Opening again lets nobody into a match that ended.
    assert_eq!(exchange(&mut h, alice, &mut reader, &["open", "open?"]), ["open 0"]);
    let dora = join(&mut h, game.schema(), "dora");
    is_refused(&mut h, dora);
    assert!(h.client_net(alice).is_connected() && h.client_net(bob).is_connected());
}

/// Join with a ticket of the player service.
fn enter(cluster: &mut TestCluster, game: &Arc<Protocol>, assignment: &Assignment) -> ClientHandle {
    let protocol = game.clone();
    cluster.connect(assignment, move |app| client_of(app, &protocol))
}

fn connected(cluster: &mut TestCluster, clients: &[ClientHandle]) {
    assert!(
        cluster.run_until(600, |c| clients
            .iter()
            .all(|h| c.client_net(*h).is_connected() && mine(c.client(*h)).is_some())),
        "{:?}",
        clients
            .iter()
            .map(|h| cluster.client_net(*h).state())
            .collect::<Vec<_>>()
    );
}

fn hears(cluster: &mut TestCluster, c: ClientHandle, words: &str) -> String {
    let mut reader = EventReader::default();
    let read = |cluster: &TestCluster, reader: &mut EventReader| {
        let events = cluster.client(c).resources.get::<Events<FromServer<MessageSlot<0>>>>();
        events.map_or_else(Vec::new, |events| {
            reader
                .read(events)
                .filter_map(|got| said(&got.message.0).map(|(_, text, _)| text))
                .collect()
        })
    };
    read(cluster, &mut reader);
    send(cluster.client_mut(c), text(words));
    for _ in 0..120 {
        cluster.step();
        if let Some(answer) = read(cluster, &mut reader).pop() {
            return answer;
        }
    }
    panic!("no answer to {words}");
}

/// The rating of a player, as the player service has it now.
fn rating(cluster: &TestCluster, tokens: &SessionTokens) -> f64 {
    let profile = cluster.api(tokens).me().block().expect("an answer");
    profile.expect("a profile").rating
}

fn ratings_are(cluster: &mut TestCluster, players: &[SessionTokens], wanted: &[f64]) {
    let mut now = Vec::new();
    let settled = cluster.settle(Duration::from_secs(20), |c| {
        now = players.iter().map(|tokens| rating(c, tokens)).collect();
        now.iter().zip(wanted).all(|(now, wanted)| (now - wanted).abs() < 1e-6)
    });
    assert!(settled, "{now:?}, not {wanted:?}");
}

#[test]
fn a_real_player_service_keeps_the_best_scores_and_rates_a_match_once() {
    let protocol = game().schema().clone();
    let mut cluster = TestCluster::new(game(), TestClusterConfig::default());
    let players = ["alice", "bob", "carol", "dan"].map(|name| cluster.guest(name));
    let [alice, bob, carol] = [0, 1, 2].map(|i| cluster.quick_play(&players[i], "play").expect("a room"));
    assert_eq!((alice.room_id, alice.room_id), (bob.room_id, carol.room_id));
    let (a, b) = (
        enter(&mut cluster, &protocol, &alice),
        enter(&mut cluster, &protocol, &bob),
    );
    connected(&mut cluster, &[a, b]);
    assert_eq!(hears(&mut cluster, a, "who"), "-1 1500");

    for (client, words) in [
        (a, "score arena.points 5"),
        (a, "score arena.points 10"),
        (b, "score arena.points 7"),
    ] {
        send(cluster.client_mut(client), text(words));
        cluster.step_ticks(5);
    }
    // Twice: the room's match is recorded once, whatever a room does.
    for _ in 0..2 {
        assert_eq!(hears(&mut cluster, a, "end"), "ended 1");
    }
    cluster.step_ticks(30);
    // The player service takes them in any order: wait for what they come to.
    let api = cluster.api(&players[0]);
    let rows = || -> Vec<_> {
        let board = api
            .leaderboard("arena.points", 10)
            .block()
            .expect("an answer")
            .expect("a board");
        board
            .iter()
            .map(|row: &LeaderboardRow| (row.rank, row.display_name.clone(), row.score))
            .collect()
    };
    let best = [(1, "alice".to_owned(), 10), (2, "bob".to_owned(), 7)];
    assert!(
        cluster.settle(Duration::from_secs(20), |c| rows() == best
            && rating(c, &players[0]) != 1500.0),
        "{:?}",
        rows()
    );
    // And a moment for the second end, which changes nothing.
    cluster.settle(Duration::from_millis(300), |_| false);
    assert_eq!(rows(), best);
    let (won, lost) = (rating(&cluster, &players[0]), rating(&cluster, &players[1]));
    assert!(
        (won - 1516.0).abs() < 1e-6 && (lost - 1484.0).abs() < 1e-6,
        "{won} {lost}"
    );

    // A ticket from before the end does not get in, and quick play goes to another room.
    let late = enter(&mut cluster, &protocol, &carol);
    assert!(cluster.run_until(600, |c| matches!(
        c.client_net(late).state(),
        ConnectionState::Failed(_)
    )));
    let state = cluster.client_net(late).state();
    assert!(
        matches!(state, ConnectionState::Failed(FailReason::Rejected(reject)) if reject.code == RejectCode::RoomClosed),
        "{state:?}"
    );
    cluster.step_ticks(240);
    let dan = cluster.quick_play(&players[3], "play").expect("a room");
    assert_ne!(dan.room_id, alice.room_id);

    // The next room is told the new rating.
    cluster.client_mut(a).resources.expect_mut::<NetClient>().disconnect();
    cluster.step_ticks(30);
    let again = cluster.quick_play(&players[0], "play").expect("a room");
    let a = enter(&mut cluster, &protocol, &again);
    connected(&mut cluster, &[a]);
    assert_eq!(hears(&mut cluster, a, "who"), "-1 1516");

    // Closing sends the players away for good, with the reason.
    send(cluster.client_mut(a), text("close done for today"));
    assert!(cluster.run_until(600, |c| matches!(c.client_net(a).state(), ConnectionState::Failed(_))));
    let state = cluster.client_net(a).state();
    assert!(
        matches!(state, ConnectionState::Failed(FailReason::Disconnected(DisconnectCode::RoomClosed, why)) if why == "done for today"),
        "{state:?}"
    );
}

#[test]
fn a_room_of_a_lobby_keeps_what_its_mode_says() {
    let game = game_with(description(false, false), &[("play", 0, 4), ("duel", 2, 1)]);
    let spec = |mode: &str, max_players: u16, teams: &[&[u64]], match_id: Option<u64>| RoomSpec {
        mode: mode.into(),
        max_players,
        teams: teams
            .iter()
            .map(|team| team.iter().map(|&id| PlayerId(id)).collect())
            .collect(),
        match_id: match_id.map(MatchId),
        ..Default::default()
    };
    // A lobby's: its members on one team, and no match.
    assert!(game.validate_spec(&spec("play", 4, &[&[1, 2, 3]], None)).is_ok());
    // More players than the mode takes, a mode with teams, and one that the game does not have.
    assert!(game.validate_spec(&spec("play", 5, &[&[1, 2, 3]], None)).is_err());
    assert!(game.validate_spec(&spec("duel", 2, &[&[1, 2]], None)).is_err());
    assert!(game.validate_spec(&spec("other", 2, &[&[1, 2]], None)).is_err());
    // A match's, and a room of quick play.
    assert!(game.validate_spec(&spec("duel", 2, &[&[1], &[2]], Some(7))).is_ok());
    assert!(game.validate_spec(&spec("play", 4, &[], None)).is_ok());
}

#[test]
fn a_room_of_a_lobby_is_told_so_and_rates_nobody() {
    let protocol = game().schema().clone();
    let mut cluster = TestCluster::new(game(), TestClusterConfig::default());
    let players = ["alice", "bob", "carol"].map(|name| cluster.guest(name));
    let request = CreateLobbyRequest {
        mode: "play".into(),
        max_players: 4,
        ..Default::default()
    };
    let lobby = cluster.api(&players[0]).create_lobby(&request).block();
    let lobby = lobby.expect("an answer").expect("a lobby");
    let joined = cluster.api(&players[1]).join_lobby(&lobby.code).block();
    joined.expect("an answer").expect("in");
    let started = cluster.api(&players[0]).lobby_action(&lobby.lobby_id, "start").block();
    started.expect("an answer").expect("started");
    let tickets = [0, 1].map(|i| {
        for _ in 0..600 {
            let seen = cluster.api(&players[i]).poll_lobby(&lobby.lobby_id, 0).block();
            if let Some(assignment) = seen.expect("an answer").expect("the lobby").assignment {
                return assignment;
            }
            cluster.step();
        }
        panic!("no room");
    });
    let clients = tickets.map(|ticket| enter(&mut cluster, &protocol, &ticket));
    connected(&mut cluster, &clients);
    for client in clients {
        assert_eq!(hears(&mut cluster, client, "lobby?"), "lobby 1");
        assert_eq!(hears(&mut cluster, client, "who"), "-1 1500");
    }
    // A match that is ended there is recorded, on one team: nobody gains or loses by it.
    assert_eq!(hears(&mut cluster, clients[0], "end"), "ended 1");
    let teams = |c: &TestCluster| -> Vec<Option<i64>> {
        let rows = c
            .player_service()
            .db
            .query("SELECT team FROM match_players", ())
            .block();
        rows.expect("an answer").expect("rows")
    };
    assert!(
        cluster.settle(Duration::from_secs(20), |c| teams(c).len() == 2),
        "not recorded"
    );
    assert_eq!(teams(&cluster), [Some(0), Some(0)]);
    assert_eq!([0, 1].map(|i| rating(&cluster, &players[i])), [1500.0; 2]);
    // The room of quick play is none of a lobby.
    let ticket = cluster.quick_play(&players[2], "play").expect("a room");
    let carol = enter(&mut cluster, &protocol, &ticket);
    connected(&mut cluster, &[carol]);
    assert_eq!(hears(&mut cluster, carol, "lobby?"), "lobby 0");
}

#[test]
fn quick_play_keeps_out_of_a_matched_room() {
    let protocol = game().schema().clone();
    let mut config = TestClusterConfig::default();
    // Two teams of two that start with two players: a matched room with seats to spare.
    config.server.matchmaking.queues = vec![QueueConfig {
        name: "pairs".into(),
        mode: "play".into(),
        teams: 2,
        team_size: 2,
        min_players: 2,
        max_wait: Duration::from_secs(1),
        ..Default::default()
    }];
    let mut cluster = TestCluster::new(game(), config);
    let players = ["alice", "bob", "carol"].map(|name| cluster.guest(name));
    let matched = cluster.matchmake(&[&players[0], &players[1]], "pairs");
    assert_eq!(matched[0].room_id, matched[1].room_id);
    let clients = [0, 1].map(|i| enter(&mut cluster, &protocol, &matched[i]));
    connected(&mut cluster, &clients);
    let mut told = clients.map(|client| hears(&mut cluster, client, "who"));
    told.sort();
    assert_eq!(told, ["0 1500", "1 1500"]);
    // The two free seats are the match's.
    let carol = cluster.quick_play(&players[2], "play").expect("a room");
    assert_ne!(carol.room_id, matched[0].room_id);
}

#[test]
fn a_match_of_a_mode_without_teams_is_free_for_all() {
    let game = || game_with(description(false, false), &[("ffa", 0, 4), ("coop", 1, 2)]);
    let protocol = game().schema().clone();
    let mut config = TestClusterConfig::default();
    let mut queues = game().queues();
    queues[0].max_wait = Duration::from_secs(1);
    config.server.matchmaking.queues = queues;
    let mut cluster = TestCluster::new(game(), config);
    let players = ["alice", "bob", "carol"].map(|name| cluster.guest(name));
    let matched = cluster.matchmake(&[&players[0], &players[1]], "ffa");
    assert_eq!(matched[0].room_id, matched[1].room_id);
    let clients = [0, 1].map(|i| enter(&mut cluster, &protocol, &matched[i]));
    connected(&mut cluster, &clients);
    // One team for the player service, none for the room.
    for client in clients {
        assert_eq!(hears(&mut cluster, client, "who"), "-1 1500");
        assert_eq!(hears(&mut cluster, client, "mode"), "ffa");
    }
    // It is the match's room all the same: quick play opens another.
    let carol = cluster.quick_play(&players[2], "ffa").expect("a room");
    assert_ne!(carol.room_id, matched[0].room_id);
    // The one team of a mode that names it is a team.
    let others = ["dave", "erin"].map(|name| cluster.guest(name));
    let matched = cluster.matchmake(&[&others[0], &others[1]], "coop");
    let clients = [0, 1].map(|i| enter(&mut cluster, &protocol, &matched[i]));
    connected(&mut cluster, &clients);
    for client in clients {
        assert_eq!(hears(&mut cluster, client, "who"), "0 1500");
    }
}

#[test]
fn a_tie_for_first_place_is_a_draw_between_the_winners() {
    let protocol = game().schema().clone();
    let mut cluster = TestCluster::new(game(), TestClusterConfig::default());
    let players = ["alice", "bob", "carol"].map(|name| cluster.guest(name));
    let tickets = [0, 1, 2].map(|i| cluster.quick_play(&players[i], "play").expect("a room"));
    let clients = tickets.map(|ticket| enter(&mut cluster, &protocol, &ticket));
    connected(&mut cluster, &clients);
    // Carol, who says it, is second; the two others are both first.
    assert_eq!(hears(&mut cluster, clients[2], "end-tie"), "ended 1");
    ratings_are(&mut cluster, &players, &[1508.0, 1508.0, 1484.0]);
}

#[test]
fn a_room_that_is_made_again_under_its_number_rates_its_match_too() {
    let protocol = game().schema().clone();
    let mut cluster = TestCluster::new(game(), TestClusterConfig::default());
    let players = ["alice", "bob", "carol", "dan"].map(|name| cluster.guest(name));
    // Four tickets for one room: two are used before it closes, two after.
    let tickets = [0, 1, 2, 3].map(|i| cluster.quick_play(&players[i], "play").expect("a room"));
    assert!(tickets.iter().all(|ticket| ticket.room_id == tickets[0].room_id));
    for pair in tickets.chunks(2) {
        let [a, b] = [0, 1].map(|i| enter(&mut cluster, &protocol, &pair[i]));
        connected(&mut cluster, &[a, b]);
        assert_eq!(hears(&mut cluster, a, "end"), "ended 1");
        send(cluster.client_mut(a), text("close over"));
        assert!(cluster.run_until(600, |c| matches!(c.client_net(a).state(), ConnectionState::Failed(_))));
        cluster.step_ticks(30);
    }
    ratings_are(&mut cluster, &players, &[1516.0, 1484.0, 1516.0, 1484.0]);
}

#[test]
fn a_server_that_stops_keeps_its_rooms_closed() {
    let protocol = game().schema().clone();
    let mut cluster = TestCluster::new(game(), TestClusterConfig::default());
    let alice = cluster.guest("alice");
    let ticket = cluster.quick_play(&alice, "play").expect("a room");
    let a = enter(&mut cluster, &protocol, &ticket);
    connected(&mut cluster, &[a]);
    assert_eq!(hears(&mut cluster, a, "open?"), "open 1");
    let server = cluster.game_server_app("gs-1").expect("the game server");
    server.resources.expect::<LifecycleHandle>().drain();
    cluster.step_ticks(30);
    assert_eq!(hears(&mut cluster, a, "open?"), "open 0");
    send(cluster.client_mut(a), text("open"));
    cluster.step_ticks(5);
    assert_eq!(hears(&mut cluster, a, "open?"), "open 0");
}
