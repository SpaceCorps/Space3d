//! The client of C# games against the engine's in-memory server. The C# library is played by Rust: it writes its
//! commands into the bridge's memory and makes its direct calls from the bridge's tick, as `Net` does.
#![cfg(not(target_arch = "wasm32"))]

use space3d::core::{App, Entity, EventReader, Events, Name, Time, Transform};
use space3d::glam::Vec3;
use space3d::platform::ActionMap;
use space3d_dotnet_client::{Hooks, add};
use space3d_dotnet_host::{Bridge, BridgePlugin, Reader, Rules, Writer, call};
use space3d_dotnet_schema::{Look, MessageSlot, MovementHost, Pose, Protocol, install, set_state};
use space3d_dotnet_wire as wire;
use space3d_replication::harness::{ClientHandle, ClientSpec, HarnessConfig, NetHarness};
use space3d_replication::server::NetServer;
use space3d_replication::{ControlledBy, FromClient, Replicated, Simulated, Target};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

const SPEED: f32 = 5.0;
/// The replicated structs, in the order of the description: the one the movement moves, and one it does not.
const RUNNER: usize = 0;
const SCORE: usize = 1;
/// The messages: from the server, and from a player.
const SAID: usize = 0;
const SAY: usize = 1;

/// The description of the game of these tests, as C# writes it.
fn description() -> Vec<u8> {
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
    // The input: two floats.
    bytes.push(2);
    field(&mut bytes, "x", F32);
    field(&mut bytes, "z", F32);
    // Two replicated structs, for everyone.
    bytes.push(2);
    for name in ["Demo.Runner", "Demo.Score"] {
        text(&mut bytes, name);
        bytes.extend_from_slice(&[0, 1]);
        field(&mut bytes, "count", U32);
    }
    // Two messages, reliable: from the server, from a player.
    bytes.push(2);
    for (name, direction) in [("Demo.Said", 2), ("Demo.Say", 1)] {
        text(&mut bytes, name);
        bytes.extend_from_slice(&[direction, 1, 1]);
        field(&mut bytes, "n", U32);
    }
    // One movement function, which moves the first struct with the thing.
    bytes.push(1);
    text(&mut bytes, "Demo.Move");
    bytes.push(0);
    bytes
}

/// The movement function of the game.
unsafe extern "C" fn movement(
    _context: *mut c_void,
    _movement: u32,
    input: *const u8,
    input_len: u32,
    pose: *mut Pose,
    _state: *mut u8,
    _state_len: u32,
    dt: f32,
    _error: *mut u8,
    _error_room: u32,
) -> u32 {
    // SAFETY: the engine gives each with its length.
    unsafe {
        let input = std::slice::from_raw_parts(input, input_len as usize);
        if let [x0, x1, x2, x3, z0, z1, z2, z3] = *input {
            (*pose).position[0] += f32::from_le_bytes([x0, x1, x2, x3]) * SPEED * dt;
            (*pose).position[2] += f32::from_le_bytes([z0, z1, z2, z3]) * SPEED * dt;
        }
    }
    0
}

fn host() -> MovementHost {
    // SAFETY: the function needs no context and does not unwind.
    unsafe { MovementHost::new(movement, std::ptr::null_mut()) }
}

/// What the C# side of one player knows, and what it still has to ask.
#[derive(Default)]
struct Game {
    /// Commands for the engine, done after the next tick.
    commands: Vec<(u32, Vec<u8>)>,
    status: u32,
    /// Each status after another.
    statuses: Vec<u32>,
    why: String,
    player: u64,
    /// The things it was told of: number, mine, name, look.
    things: Vec<(u32, bool, String, String)>,
    went: Vec<u32>,
    messages: Vec<(u32, Vec<u8>)>,
    /// The slot and generation of the entity that shows each thing.
    shows: BTreeMap<u32, (u32, u32)>,
    /// A struct to read in the next tick, and its bytes.
    ask: Option<(u32, usize)>,
    answer: Option<Option<Vec<u8>>>,
}

impl Game {
    fn command(&mut self, op: u32, write: impl FnOnce(&mut Writer)) {
        let mut words = Writer::default();
        write(&mut words);
        self.commands.push((op, words.0));
    }

    fn connect(&mut self, url: &str, name: &str) {
        self.command(wire::NET_CONNECT, |w| {
            w.text(url);
            w.text(name);
        });
    }

    fn thing(&self, name: &str) -> u32 {
        let named: Vec<_> = self.things.iter().filter(|(_, _, n, _)| n == name).collect();
        assert_eq!(named.len(), 1, "{name}: {:?}", self.things);
        named[0].0
    }
}

struct Csharp {
    /// The bridge's memory, there once its plugin is.
    region: Arc<AtomicUsize>,
    game: Arc<Mutex<Game>>,
}

/// A direct call: the request and the answer are in the call part of the memory.
fn request(region: *mut u8, op: u32, request: &[u8]) -> Vec<u8> {
    // SAFETY: the region lives as long as the app, and the engine waits while the rules run.
    unsafe {
        let buffer = region.add(wire::CALL_AT as usize);
        std::ptr::copy_nonoverlapping(request.as_ptr(), buffer, request.len());
        let length = call(op, request.len() as u32);
        assert!(length >= 0, "call {op}");
        std::slice::from_raw_parts(buffer, length as usize).to_vec()
    }
}

impl Csharp {
    fn step(&mut self) -> i32 {
        let region = self.region.load(Relaxed) as *mut u8;
        let mut game = self.game.lock().expect("not poisoned");
        loop {
            let reply = request(region, wire::NET_POLL, &[]);
            if !read(&mut game, Reader(&reply)).expect("a whole answer") {
                break;
            }
        }
        if let Some((id, index)) = game.ask.take() {
            let words = [id.to_le_bytes(), (index as u32).to_le_bytes()].concat();
            let reply = request(region, wire::NET_STATE, &words);
            let mut reply = Reader(&reply);
            let there = reply.u32() == Some(1);
            game.answer = Some(there.then(|| reply.0.to_vec()));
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

/// Take an answer of `NET_POLL`; `true` when there is more. What came is shown by a spawned entity, as C# does.
fn read(game: &mut Game, mut reply: Reader) -> Option<bool> {
    let status = reply.u32()?;
    if status != game.status {
        game.statuses.push(status);
    }
    game.status = status;
    let more = reply.u32()? != 0;
    game.player = u64::from(reply.u32()?) | u64::from(reply.u32()?) << 32;
    game.why = reply.text()?.to_owned();
    while let Some(kind) = reply.u32() {
        match kind {
            wire::NET_CAME => {
                let id = reply.u32()?;
                let mine = reply.u32()? != 0;
                let (name, look) = (reply.text()?.to_owned(), reply.text()?.to_owned());
                let at = reply.floats::<3>()?;
                reply.floats::<7>()?;
                let slot = game.things.len() as u32;
                game.things.push((id, mine, name, look.clone()));
                game.shows.insert(id, (slot, 1));
                game.command(wire::SPAWN, |w| {
                    w.text(&look);
                    w.u32(1);
                    w.floats(&at);
                    w.u32(1);
                    w.u32(slot);
                    w.u32(1);
                });
                game.command(wire::NET_BIND, |w| {
                    w.u32(id);
                    w.floats(&at);
                    w.u32(1);
                    w.u32(slot);
                    w.u32(1);
                });
            }
            wire::NET_WENT => game.went.push(reply.u32()?),
            wire::NET_MESSAGE => {
                let message = reply.u32()?;
                game.messages.push((message, reply.counted()?.to_vec()));
            }
            _ => return None,
        }
    }
    Some(more)
}

impl Rules for Csharp {
    fn start(&mut self) -> i32 {
        self.step()
    }

    fn tick(&mut self) -> i32 {
        self.step()
    }
}

const SCENE: &str = r#"(entities: [(id: "00000000-0000-0000-0000-000000000001", components: {"Name": "player",
    "Transform": {"translation": [0.0, 0.0, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]}})])"#;

/// A server room and one player whose game is written by the test.
struct Room {
    h: NetHarness,
    protocol: Arc<Protocol>,
    client: ClientHandle,
    game: Arc<Mutex<Game>>,
    keys: Arc<Mutex<[f32; 2]>>,
}

impl Room {
    fn new(url: &str) -> Self {
        let protocol = Protocol::parse(&description()).expect("a protocol");
        let mut h = NetHarness::new(HarnessConfig::default(), |app| {
            install(&protocol, app);
            app.insert_resource(host());
        });
        let game = Arc::new(Mutex::new(Game::default()));
        game.lock().unwrap().connect(url, "alice");
        let keys = Arc::new(Mutex::new([0.0; 2]));
        let client = h.add_client(ClientSpec::named("alice"), |app| {
            app.insert_resource(ActionMap::default());
            let held = keys.clone();
            let input = move |to: &mut [u8]| {
                let [x, z]: [f32; 2] = *held.lock().unwrap();
                to[..8].copy_from_slice(&[x.to_le_bytes(), z.to_le_bytes()].concat());
                8
            };
            let hooks = Hooks {
                movement: host(),
                input: Box::new(input),
            };
            add(app, protocol.clone(), hooks);
            let region = Arc::new(AtomicUsize::new(0));
            app.add_plugin(BridgePlugin::new(Csharp {
                region: region.clone(),
                game: game.clone(),
            }));
            let bridge = app.resources.expect_mut::<Bridge>();
            region.store(bridge.region.address() as usize, Relaxed);
            bridge.file("assets/player.ron", SCENE.as_bytes().to_vec());
            bridge.begin();
        });
        Self {
            h,
            protocol,
            client,
            game,
            keys,
        }
    }

    fn game(&self) -> MutexGuard<'_, Game> {
        self.game.lock().unwrap()
    }

    fn until(&mut self, what: &str, done: impl Fn(&Game) -> bool) {
        let game = self.game.clone();
        let there = self.h.run_until(600, |_| done(&game.lock().unwrap()));
        let game = self.game();
        assert!(
            there,
            "not {what}: status {}, {:?}, {:?}",
            game.status, game.why, game.things
        );
    }

    /// A thing on the server with both structs, which this player moves when `owned`.
    fn spawn(&mut self, name: &str, x: f32, owned: bool) -> Entity {
        let player = self.h.player(self.client);
        let protocol = self.protocol.clone();
        let world = &mut self.h.server_mut().world;
        let transform = Transform {
            translation: Vec3::new(x, 0.0, 0.0),
            ..Transform::IDENTITY
        };
        let look = Look("assets/player.ron".into());
        let thing = world.spawn((Replicated, transform, look, Name(name.into())));
        if owned {
            world.insert(thing, (ControlledBy(player), Simulated)).unwrap();
        }
        for index in [RUNNER, SCORE] {
            let layout = &protocol.states[index].layout;
            assert!(set_state(world, thing, index, layout, 0u32.to_le_bytes().to_vec()));
        }
        thing
    }

    fn server_x(&self, thing: Entity) -> f32 {
        self.h.server().world.get::<&Transform>(thing).unwrap().translation.x
    }

    fn move_to(&mut self, thing: Entity, x: f32) {
        let world = &mut self.h.server_mut().world;
        world.get::<&mut Transform>(thing).unwrap().translation.x = x;
    }

    fn set(&mut self, thing: Entity, index: usize, value: u32) {
        let layout = self.protocol.states[index].layout.clone();
        let world = &mut self.h.server_mut().world;
        assert!(set_state(world, thing, index, &layout, value.to_le_bytes().to_vec()));
    }

    /// Where the entity that shows a thing to this player is.
    fn shown_x(&mut self, id: u32) -> f32 {
        let (slot, generation) = self.game().shows[&id];
        let app = self.h.client_mut(self.client);
        let entity = app
            .resources
            .expect_mut::<Bridge>()
            .slots
            .get(slot, generation)
            .unwrap();
        app.world.get::<&Transform>(entity).unwrap().translation.x
    }

    /// A struct of a thing as the player's game reads it.
    fn read(&mut self, id: u32, index: usize) -> Option<u32> {
        self.game().ask = Some((id, index));
        self.until("answered", |game| game.answer.is_some());
        let answer = self.game().answer.take().unwrap();
        answer.map(|bytes| u32::from_le_bytes(bytes.try_into().unwrap()))
    }
}

#[test]
fn a_game_in_csharp_is_told_of_the_room_and_moves_in_it() {
    let mut room = Room::new("ws://room/play");
    room.until("online", |game| game.status == wire::NET_ONLINE);
    assert_eq!(room.game().player, room.h.player(room.client).0);

    let mine = room.spawn("alice", 0.0, true);
    let other = room.spawn("bob", 0.0, false);
    room.until("told of both", |game| game.things.len() == 2);
    let told = room.game().things.clone();
    let (my_id, other_id) = {
        // One guard: a second one in the same line would wait for the first for ever.
        let game = room.game();
        (game.thing("alice"), game.thing("bob"))
    };
    for (id, mine, _, look) in told {
        assert_eq!((mine, look.as_str()), (id == my_id, "assets/player.ron"));
    }

    // The own thing walks at once, ahead of the server, and ends where the server has it.
    *room.keys.lock().unwrap() = [1.0, 0.0];
    room.h.step_ticks(60);
    let (server, shown) = (room.server_x(mine), room.shown_x(my_id));
    assert!(server > 2.0, "{server}");
    assert!(shown >= server, "predicted {shown}, server {server}");
    *room.keys.lock().unwrap() = [0.0, 0.0];
    room.h.step_ticks(60);
    let (server, shown) = (room.server_x(mine), room.shown_x(my_id));
    assert!((shown - server).abs() < 1e-3, "predicted {shown}, server {server}");

    // Another's thing goes where the server puts it.
    room.move_to(other, 3.0);
    room.h.step_ticks(60);
    let shown = room.shown_x(other_id);
    assert!((shown - 3.0).abs() < 1e-3, "{shown}");

    // What the server changes on a thing arrives, on the own thing too, which is predicted.
    room.set(mine, SCORE, 7);
    room.set(other, SCORE, 9);
    room.h.step_ticks(30);
    assert_eq!(room.read(my_id, SCORE), Some(7));
    assert_eq!(room.read(other_id, SCORE), Some(9));
    assert_eq!(room.read(other_id, RUNNER), Some(0));

    // Messages both ways.
    let said = MessageSlot::<SAID>(5u32.to_le_bytes().to_vec());
    room.h
        .server_mut()
        .resources
        .expect_mut::<NetServer>()
        .send(Target::All, &said);
    room.until("told", |game| !game.messages.is_empty());
    assert_eq!(room.game().messages, [(SAID as u32, 5u32.to_le_bytes().to_vec())]);
    room.game().command(wire::NET_SEND, |w| {
        w.u32(SAY as u32);
        w.counted(&6u32.to_le_bytes());
    });
    let (mut reader, mut got) = (EventReader::default(), Vec::new());
    for _ in 0..60 {
        room.h.step_ticks(1);
        if let Some(events) = room.h.server().resources.get::<Events<FromClient<MessageSlot<SAY>>>>() {
            got.extend(reader.read(events).map(|event| event.message.0.clone()));
        }
    }
    assert_eq!(got, [6u32.to_le_bytes().to_vec()]);

    room.h.server_mut().world.despawn(other).unwrap();
    room.until("told it went", |game| !game.went.is_empty());
    assert_eq!(room.game().went, [other_id]);

    room.game().command(wire::NET_LEAVE, |_| {});
    room.until("offline", |game| game.status == wire::NET_OFFLINE);
    room.h.step_ticks(5);
    assert_eq!(room.game().why, "");
}

#[test]
fn the_way_back_after_a_broken_link_is_reconnecting_until_online() {
    let mut room = Room::new("ws://room/play");
    room.until("online", |game| game.status == wire::NET_ONLINE);
    room.game().statuses.clear();
    // Longer than the client waits for the server, much shorter than the server keeps the player.
    room.h.partition(room.client, Duration::from_secs(7));
    room.until("back", |game| game.statuses.last() == Some(&wire::NET_ONLINE));
    assert_eq!(room.game().statuses, [wire::NET_RECONNECTING, wire::NET_ONLINE]);
}

#[test]
fn a_connect_that_follows_at_once_waits_its_turn() {
    let mut room = Room::new("ws://room/play");
    room.until("online", |game| game.status == wire::NET_ONLINE);
    room.game().command(wire::NET_LEAVE, |_| {});
    room.until("offline", |game| game.status == wire::NET_OFFLINE);
    room.game().connect("ws://room/play", "alice");
    room.h.step_ticks(30);
    assert_eq!(room.game().status, wire::NET_CONNECTING);
    room.until("online", |game| game.status == wire::NET_ONLINE);
    let elapsed = room.h.client(room.client).resources.expect::<Time>().elapsed;
    assert!(elapsed >= Duration::from_secs(2), "{elapsed:?}");

    // A connect that waits goes with `Leave`.
    room.game().connect("ws://room/play", "alice");
    room.h.step_ticks(2);
    room.game().command(wire::NET_LEAVE, |_| {});
    room.h.step_ticks(200);
    assert_eq!(room.game().status, wire::NET_OFFLINE);
}

#[test]
fn an_address_that_is_no_server_is_said_to_the_game() {
    let mut room = Room::new("http://room/play");
    room.until("refused", |game| !game.why.is_empty());
    let game = room.game();
    assert_eq!(game.status, wire::NET_OFFLINE);
    assert!(game.why.contains("starts with ws:// or wss://"), "{}", game.why);
    drop(game);
    let app: &App = room.h.client(room.client);
    let problems = &app.resources.expect::<Bridge>().problems;
    assert!(problems.iter().any(|p| p.contains("http://room/play")), "{problems:?}");
}
