//! The server of C# games with the engine's in-memory clients. The C# side is played by Rust functions.
#![cfg(not(target_arch = "wasm32"))]

use space3d_core::{App, Entity, EventReader, Events};
use space3d_dotnet_schema::{CsInput, Look, MessageSlot, MovementHost, Pose, Protocol, StateSlot, install};
use space3d_dotnet_server::CsGame;
use space3d_dotnet_server::abi::{self, Callbacks, RoomInfo};
use space3d_replication::client::{ConnectionState, FailReason, Mispredicted, NetClient};
use space3d_replication::harness::{ClientHandle, ClientSpec, HarnessConfig, NetHarness};
use space3d_replication::protocol::handshake::{DisconnectCode, RejectCode};
use space3d_replication::server::{PlayerJoined, PlayerLeft};
use space3d_replication::{AppReplicationExt, ControlledBy, FromServer, NetId, Simulated};
use space3d_server::game::GameDefinition;
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::time::Duration;

const SPEED: f32 = 5.0;
/// The messages of the game, in the order of the description.
const SAID: u32 = 0;
const SAY: usize = 1;

/// The description of the game of these tests, as C# writes it. `changed`: with one more field in the replicated
/// struct, as after an edit of the game.
fn description(changed: bool) -> Vec<u8> {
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
    // The input: two floats.
    w.0.push(2);
    w.field("x", F32);
    w.field("z", F32);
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

/// The C# room of these tests: each player has a runner; what a player says, everyone hears.
#[derive(Default)]
struct Room {
    runners: Vec<(u64, u64)>,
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
        *room = Box::into_raw(Box::new(Room::default())).cast();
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
    error: *mut u8,
    error_room: u32,
) -> u32 {
    let look = "models/runner.glb";
    let pose = Pose {
        position: [0.0; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: [1.0; 3],
    };
    let steps = 0u32.to_le_bytes();
    // SAFETY: the room of this call, its context and the name are given by the server.
    unsafe {
        let thing = abi::s3ds_spawn(ctx, look.as_ptr(), look.len() as u32, &pose, player, name, name_len);
        if thing == 0 || abi::s3ds_set_state(ctx, thing, 0, steps.as_ptr(), 4) != 1 {
            return throw(error, error_room, "no runner");
        }
        (*room.cast::<Room>()).runners.push((player, thing));
    }
    0
}

unsafe extern "C" fn left(room: *mut c_void, _: *mut c_void, player: u64, _: *mut u8, _: u32) -> u32 {
    // SAFETY: made by `room_new`.
    unsafe { (*room.cast::<Room>()).runners.retain(|(p, _)| *p != player) };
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
        let thing = (*room.cast::<Room>())
            .runners
            .iter()
            .find(|(p, _)| *p == player)
            .map_or(0, |(_, thing)| *thing);
        let said = [&player.to_le_bytes()[..], bytes, &thing.to_le_bytes()].concat();
        if abi::s3ds_send(ctx, SAID, 0, 0, said.as_ptr(), said.len() as u32) != 1 {
            return throw(error, error_room, "not sent");
        }
    }
    0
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
    _error: *mut u8,
    _error_room: u32,
) -> u32 {
    // SAFETY: the engine gives each with its length.
    unsafe {
        let input = std::slice::from_raw_parts(input, input_len as usize);
        let state = std::slice::from_raw_parts_mut(state, state_len as usize);
        let x = f32::from_le_bytes([input[0], input[1], input[2], input[3]]);
        let z = f32::from_le_bytes([input[4], input[5], input[6], input[7]]);
        (*pose).position[0] += x * SPEED * dt;
        (*pose).position[2] += z * SPEED * dt;
        if x != 0.0 || z != 0.0 {
            let steps = u32::from_le_bytes([state[0], state[1], state[2], state[3]]) + 1;
            state[..4].copy_from_slice(&steps.to_le_bytes());
        }
    }
    0
}

fn game() -> CsGame {
    let protocol = description(false);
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
        movement,
    };
    // SAFETY: the protocol lives during the call, and the functions are those above.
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

fn join(h: &mut NetHarness, protocol: &Arc<Protocol>, name: &str) -> ClientHandle {
    let protocol = protocol.clone();
    h.add_client(ClientSpec::named(name), move |app| {
        install(&protocol, app);
        // SAFETY: the movement function needs no context and does not unwind.
        app.insert_resource(unsafe { MovementHost::new(movement, std::ptr::null_mut()) });
        app.init_resource::<Keys>();
        app.set_input_sampler::<CsInput>(|ctx| {
            ctx.resources
                .get::<Keys>()
                .map_or_else(CsInput::default, |k| k.0.clone())
        });
    })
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
    let bytes = &EventReader::default().read(events).last()?.message.0;
    let player = u64::from_le_bytes(bytes[..8].try_into().ok()?);
    let n = usize::from(u16::from_le_bytes([bytes[8], bytes[9]]));
    let text = String::from_utf8(bytes[10..10 + n].to_vec()).ok()?;
    let who = u64::from_le_bytes(bytes[10 + n..].try_into().ok()?);
    Some((player, text, who))
}

fn say(h: &mut NetHarness, c: ClientHandle, bytes: Vec<u8>) {
    h.client_mut(c)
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
    let other = Protocol::parse(&description(true)).unwrap();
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
