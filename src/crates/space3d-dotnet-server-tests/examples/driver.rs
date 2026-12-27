//! For the C# tests (`dotnet/tests/Space3d.Tests/Net/*.cs`), built as a library (`space3d_dotnet_server_driver`):
//! the server of a C# game in memory with virtual clients, and real clients that connect over a WebSocket. The C#
//! server code is called exactly as the server calls it, and this library exports the server's `s3ds_*` functions:
//! point `SPACE3D_SERVER_NATIVE` at it.
//!
//! Clients are driven one call at a time. A virtual server's client is number 0, 1, …; a real client is number 0.
//! A virtual server keeps what its rooms save and answers their loads; the key `broken` cannot be read. What else the
//! rooms ask of the engine (scores, results, closing) it keeps as lines for [`s3dt_asked`].
#![cfg(not(target_arch = "wasm32"))]

use space3d_core::{App, Entity, EventReader, Events, Name, Transform};
use space3d_dotnet_schema::{
    CsInput, Look, MESSAGE_SLOTS, MessageSlot, MoveFn, MovementHost, Pose, Protocol, STATE_SLOTS, install,
    message_slot, state_of,
};
use space3d_dotnet_server::CsGame;
use space3d_dotnet_server::abi::Callbacks;
use space3d_replication::api::PlayerDataEntry;
use space3d_replication::client::{ClientConfig, ClientReplicationPlugin, ConnectTarget, ConnectionState, NetClient};
use space3d_replication::harness::{ClientHandle, ClientSpec, HarnessConfig, NetHarness};
use space3d_replication::{AppReplicationExt, FromServer, Simulated};
use space3d_server::game::GameDefinition;
use space3d_server::gs::room::{PlayerDataLoaded, RoomControl, RoomRequest};
use std::collections::HashMap;
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::time::Duration;

/// What a client holds down.
#[derive(Default)]
struct Keys(CsInput);

/// What one client got since it was last asked.
#[derive(Default)]
struct Heard {
    readers: Vec<EventReader>,
    /// Records of `u32 message · u32 length · bytes`.
    inbox: Vec<u8>,
}

impl Heard {
    fn collect(&mut self, app: &App) {
        self.readers.resize(MESSAGE_SLOTS, EventReader::default());
        for (index, reader) in self.readers.iter_mut().enumerate() {
            message_slot!(index, I => {
                if let Some(events) = app.resources.get::<Events<FromServer<MessageSlot<I>>>>() {
                    for received in reader.read(events) {
                        let bytes = &received.message.0;
                        self.inbox.extend_from_slice(&(index as u32).to_le_bytes());
                        self.inbox.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
                        self.inbox.extend_from_slice(bytes);
                    }
                }
            });
        }
    }
}

/// What the rooms saved, by player and key.
type Saved = HashMap<(u64, String), serde_json::Value>;

/// Do what the room asked the player service for, and keep the rest in `asked`.
fn serve(server: &mut App, saved: &mut Saved, asked_for: &mut String) {
    let asked = server.resources.get_mut::<RoomControl>().map(RoomControl::take);
    for request in asked.unwrap_or_default() {
        match request {
            RoomRequest::WritePlayerData { player, key, value } => {
                saved.insert((player.0, key), value);
            }
            RoomRequest::LoadPlayerData { player, keys } => {
                let failed = keys.iter().any(|key| key == "broken");
                let entries = keys.iter().filter(|_| !failed).filter_map(|key| {
                    saved.get(&(player.0, key.clone())).map(|value| PlayerDataEntry {
                        key: key.clone(),
                        value: value.clone(),
                        version: 1,
                    })
                });
                let loaded = PlayerDataLoaded {
                    player,
                    entries: entries.collect(),
                    keys,
                    failed,
                };
                server.resources.expect_mut::<Events<PlayerDataLoaded>>().send(loaded);
            }
            RoomRequest::SubmitScore { board, player, score } => {
                asked_for.push_str(&format!("score {} {board} {score}\n", player.0));
            }
            RoomRequest::EndMatch(result) => {
                let players: Vec<String> = result
                    .players
                    .iter()
                    .map(|p| {
                        let team = p.team.map_or(-1, i32::from);
                        format!("{} {team} {} {}", p.player.0, p.score, p.placement.unwrap_or(0))
                    })
                    .collect();
                let winner = result.winner_team.map_or(-1, i32::from);
                let (match_id, room) = (result.match_id.0, result.room_id.0);
                asked_for.push_str(&format!("end {match_id} {room} {winner} [{}]\n", players.join(", ")));
            }
            RoomRequest::Close(why) => asked_for.push_str(&format!("close {why}\n")),
            RoomRequest::Checkpoint => {}
        }
    }
}

enum Net {
    Server {
        game: CsGame,
        harness: Box<NetHarness>,
        clients: Vec<(ClientHandle, Heard)>,
        saved: Saved,
        asked: String,
    },
    Remote {
        app: Box<App>,
        heard: Heard,
    },
}

impl Net {
    fn app(&mut self, client: u32) -> Option<&mut App> {
        match self {
            Net::Server { harness, clients, .. } => clients.get(client as usize).map(|(c, _)| harness.client_mut(*c)),
            Net::Remote { app, .. } => (client == 0).then_some(app),
        }
    }

    fn heard(&mut self, client: u32) -> Option<&mut Heard> {
        match self {
            Net::Server { clients, .. } => clients.get_mut(client as usize).map(|(_, h)| h),
            Net::Remote { heard, .. } => (client == 0).then_some(heard),
        }
    }
}

/// # Safety
///
/// `bytes` is valid for `len` bytes, or `len` is 0.
unsafe fn slice<'a>(bytes: *const u8, len: u32) -> &'a [u8] {
    if len == 0 {
        return &[];
    }
    // SAFETY: promised by the caller.
    unsafe { std::slice::from_raw_parts(bytes, len as usize) }
}

/// Copy `from` to `to` if it fits; the length it has.
///
/// # Safety
///
/// `to` is valid for writing `room` bytes, or `room` is 0.
unsafe fn give(from: &[u8], to: *mut u8, room: u32) -> u32 {
    if from.len() <= room as usize && !from.is_empty() {
        // SAFETY: promised by the caller.
        unsafe { std::ptr::copy_nonoverlapping(from.as_ptr(), to, from.len()) };
    }
    from.len() as u32
}

/// What a client of the game registers: its protocol, its movement function and its input.
fn prepare(app: &mut App, protocol: &Arc<Protocol>, movement: MoveFn, context: *mut c_void) {
    install(protocol, app);
    // SAFETY: the C# tests give a movement function that may run on this thread for as long as the client lives.
    app.insert_resource(unsafe { MovementHost::new(movement, context) });
    app.init_resource::<Keys>();
    app.set_input_sampler::<CsInput>(|ctx| {
        ctx.resources
            .get::<Keys>()
            .map_or_else(CsInput::default, |keys| keys.0.clone())
    });
}

/// # Safety
///
/// As [`slice`].
unsafe fn protocol_of(bytes: *const u8, len: u32) -> Option<Result<Arc<Protocol>, String>> {
    // SAFETY: promised by the caller.
    (len != 0).then(|| Protocol::parse(unsafe { slice(bytes, len) }))
}

/// A server with one room of the game, and no clients yet. Null if the game is no game.
///
/// # Safety
///
/// `callbacks` is as `s3ds_run` wants it, and its functions live as long as the server.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3dt_server(callbacks: *const Callbacks) -> *mut c_void {
    // SAFETY: promised by the caller.
    let game = match unsafe { CsGame::new(*callbacks) } {
        Ok(game) => game,
        Err(error) => {
            eprintln!("{error}");
            return std::ptr::null_mut();
        }
    };
    let spec = game.dev_room_spec();
    let mut config = HarnessConfig::default();
    config.server.game_id = game.game_id().to_owned();
    let harness = NetHarness::new(config, |app| {
        game.protocol(app);
        game.build_room(app, &spec);
    });
    Box::into_raw(Box::new(Net::Server {
        game,
        harness: Box::new(harness),
        clients: Vec::new(),
        saved: Saved::new(),
        asked: String::new(),
    }))
    .cast()
}

/// Join a virtual client; `protocol_len` 0: with the server's protocol, otherwise with another. Its number, or
/// `u32::MAX`.
///
/// # Safety
///
/// `net` came from [`s3dt_server`]; the other pointers are valid for their lengths; the movement function and its
/// context live as long as the client.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3dt_join(
    net: *mut c_void,
    name: *const u8,
    name_len: u32,
    protocol: *const u8,
    protocol_len: u32,
    movement: MoveFn,
    context: *mut c_void,
) -> u32 {
    // SAFETY: promised by the caller.
    let (net, name, other) = unsafe {
        (
            &mut *net.cast::<Net>(),
            String::from_utf8_lossy(slice(name, name_len)).into_owned(),
            protocol_of(protocol, protocol_len),
        )
    };
    let Net::Server {
        game, harness, clients, ..
    } = net
    else {
        return u32::MAX;
    };
    let schema = match other {
        Some(Ok(other)) => other,
        Some(Err(error)) => {
            eprintln!("{error}");
            return u32::MAX;
        }
        None => game.schema().clone(),
    };
    let client = harness.add_client(ClientSpec::named(&name), |app| prepare(app, &schema, movement, context));
    clients.push((client, Heard::default()));
    clients.len() as u32 - 1
}

/// Connect a real client to a server over a WebSocket, with a development name. Null if the protocol is none.
///
/// # Safety
///
/// As [`s3dt_join`]; the protocol must be given.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3dt_connect(
    url: *const u8,
    url_len: u32,
    name: *const u8,
    name_len: u32,
    protocol: *const u8,
    protocol_len: u32,
    movement: MoveFn,
    context: *mut c_void,
) -> *mut c_void {
    // SAFETY: promised by the caller.
    let (url, name, protocol) = unsafe {
        (
            String::from_utf8_lossy(slice(url, url_len)).into_owned(),
            String::from_utf8_lossy(slice(name, name_len)).into_owned(),
            protocol_of(protocol, protocol_len),
        )
    };
    let Some(Ok(protocol)) = protocol else {
        return std::ptr::null_mut();
    };
    let mut app = App::new().with_tickrate(60.0);
    app.add_plugin(ClientReplicationPlugin {
        config: ClientConfig {
            game_id: protocol.game.clone(),
            ..ClientConfig::default()
        },
    });
    prepare(&mut app, &protocol, movement, context);
    app.resources
        .expect_mut::<NetClient>()
        .connect(ConnectTarget::Dev { url, name });
    Box::into_raw(Box::new(Net::Remote {
        app: Box::new(app),
        heard: Heard::default(),
    }))
    .cast()
}

/// Run `ticks` ticks: of a virtual server and its clients, or of a real client (in real time). 0, or the length of
/// the message of a panic (a room that failed), written to `to`.
///
/// # Safety
///
/// `net` came from [`s3dt_server`] or [`s3dt_connect`]; no other call of it runs; `to` is valid for `room` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3dt_step(net: *mut c_void, ticks: u32, to: *mut u8, room: u32) -> u32 {
    // SAFETY: promised by the caller.
    let net = unsafe { &mut *net.cast::<Net>() };
    let Err(panic) = catch_unwind(AssertUnwindSafe(|| step(net, ticks))) else {
        return 0;
    };
    let text = panic.downcast_ref::<String>().map_or("a panic", String::as_str);
    let n = text.len().min(room as usize);
    // SAFETY: promised by the caller.
    unsafe { give(&text.as_bytes()[..n], to, room) }
}

fn step(net: &mut Net, ticks: u32) {
    for _ in 0..ticks {
        match net {
            Net::Server {
                harness,
                clients,
                saved,
                asked,
                ..
            } => {
                harness.step();
                serve(harness.server_mut(), saved, asked);
                for (client, heard) in clients {
                    heard.collect(harness.client(*client));
                }
            }
            Net::Remote { app, heard } => {
                let tick = Duration::from_secs_f64(1.0 / 60.0);
                app.update(tick);
                heard.collect(app);
                std::thread::sleep(tick);
            }
        }
    }
}

/// Hold down an input (packed bytes) from now on.
///
/// # Safety
///
/// As [`s3dt_step`]; `bytes` is valid for `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3dt_input(net: *mut c_void, client: u32, bytes: *const u8, len: u32) {
    // SAFETY: promised by the caller.
    let (net, bytes) = unsafe { (&mut *net.cast::<Net>(), slice(bytes, len)) };
    if let Some(app) = net.app(client) {
        app.resources.insert(Keys(CsInput::new(bytes)));
    }
}

/// Send a message of the protocol as this client. 1 if it went.
///
/// # Safety
///
/// As [`s3dt_input`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3dt_send(net: *mut c_void, client: u32, message: u32, bytes: *const u8, len: u32) -> u32 {
    // SAFETY: promised by the caller.
    let (net, bytes) = unsafe { (&mut *net.cast::<Net>(), slice(bytes, len)) };
    let Some(app) = net.app(client) else { return 0 };
    let client = app.resources.expect_mut::<NetClient>();
    let sent = message_slot!(message as usize, I => client.send(&MessageSlot::<I>(bytes.to_vec())).is_ok());
    u32::from(sent == Some(true))
}

/// Take what the client received: records of `u32 message · u32 length · bytes`. Their length; if that is more than
/// `room`, nothing is copied and they stay.
///
/// # Safety
///
/// As [`s3dt_step`]; `to` is valid for writing `room` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3dt_messages(net: *mut c_void, client: u32, to: *mut u8, room: u32) -> u32 {
    // SAFETY: promised by the caller.
    let net = unsafe { &mut *net.cast::<Net>() };
    let Some(heard) = net.heard(client) else { return 0 };
    // SAFETY: promised by the caller.
    let n = unsafe { give(&heard.inbox, to, room) };
    if n <= room {
        heard.inbox.clear();
    }
    n
}

/// The things a client sees, each as `u32 NetId · u8 its own (1) · Pose · u8 length · name · u8 length · look ·
/// u8 n × (u8 struct · u16 length · bytes)`. Their length; if that is more than `room`, nothing is copied.
///
/// # Safety
///
/// As [`s3dt_messages`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3dt_things(net: *mut c_void, client: u32, to: *mut u8, room: u32) -> u32 {
    // SAFETY: promised by the caller.
    let net = unsafe { &mut *net.cast::<Net>() };
    let Some(app) = net.app(client) else { return 0 };
    let mut things: Vec<Entity> = app.world.query::<(Entity, &Look)>().iter().map(|(e, _)| e).collect();
    things.sort_by_key(|e| e.to_bits());
    let client = app.resources.expect::<NetClient>();
    let mut out = Vec::new();
    for e in things {
        let Ok(pose) = app.world.get::<&Transform>(e).map(|t| Pose::from(*t)) else {
            continue;
        };
        let id = client.net_id(e).map_or(0, |id| id.0);
        out.extend_from_slice(&id.to_le_bytes());
        out.push(u8::from(app.world.satisfies::<&Simulated>(e)));
        for v in pose.position.iter().chain(&pose.rotation).chain(&pose.scale) {
            out.extend_from_slice(&v.to_le_bytes());
        }
        let name = app.world.get::<&Name>(e).map(|n| n.0.clone()).unwrap_or_default();
        let look = app.world.get::<&Look>(e).map(|l| l.0.clone()).unwrap_or_default();
        for text in [name, look] {
            out.push(text.len() as u8);
            out.extend_from_slice(text.as_bytes());
        }
        let states: Vec<(usize, Vec<u8>)> = (0..STATE_SLOTS)
            .filter_map(|i| state_of(&app.world, e, i).map(|bytes| (i, bytes)))
            .collect();
        out.push(states.len() as u8);
        for (index, bytes) in states {
            out.push(index as u8);
            out.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(&bytes);
        }
    }
    // SAFETY: promised by the caller.
    unsafe { give(&out, to, room) }
}

/// Take what a virtual server's rooms asked of the engine, one line each: `score <player> <board> <score>`,
/// `end <match> <room> <winning team> [<player> <team> <score> <place>, ...]` (-1: none; place 0: not placed) and
/// `close <why>`. The length of the text; if that is more than `room`, nothing is copied and it stays.
///
/// # Safety
///
/// As [`s3dt_messages`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3dt_asked(net: *mut c_void, to: *mut u8, room: u32) -> u32 {
    // SAFETY: promised by the caller.
    let net = unsafe { &mut *net.cast::<Net>() };
    let Net::Server { asked, .. } = net else { return 0 };
    // SAFETY: promised by the caller.
    let n = unsafe { give(asked.as_bytes(), to, room) };
    if n <= room {
        asked.clear();
    }
    n
}

/// What the connection is: `connected`, `connecting`, or why it failed. The length of the text.
///
/// # Safety
///
/// As [`s3dt_messages`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3dt_status(net: *mut c_void, client: u32, to: *mut u8, room: u32) -> u32 {
    // SAFETY: promised by the caller.
    let net = unsafe { &mut *net.cast::<Net>() };
    let Some(app) = net.app(client) else { return 0 };
    let text = match app.resources.expect::<NetClient>().state() {
        ConnectionState::Connected => "connected".to_owned(),
        ConnectionState::Failed(reason) => format!("failed: {reason:?}"),
        _ => "connecting".to_owned(),
    };
    // SAFETY: promised by the caller.
    unsafe { give(text.as_bytes(), to, room) }
}

/// End a virtual server or a real client.
///
/// # Safety
///
/// `net` came from [`s3dt_server`] or [`s3dt_connect`] and is not used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3dt_free(net: *mut c_void) {
    // SAFETY: promised by the caller.
    drop(unsafe { Box::from_raw(net.cast::<Net>()) });
}
