//! The `GameDefinition` of a game in C#: its protocol, and rooms whose rules are C# objects.

use crate::abi::{Callbacks, LOADED_FAILED, LOADED_NOTHING, LOADED_VALUE, ModeEntry, RoomInfo};
use crate::data::{Answer, Data, Found};
use crate::room::{CsThing, Outbox, Results, RoomCtx, here};
use space3d_core::{App, Entity, EventReader, Events, Resources, Stage, SystemCtx, TickRate};
use space3d_dotnet_schema::{MessageSlot, MovementHost, MovementProblem, Protocol, install, message_slot};
use space3d_replication::protocol::handshake::DisconnectCode;
use space3d_replication::server::{NetServer, PlayerIdentity, PlayerJoined, PlayerLeft};
use space3d_replication::{FromClient, MatchId, PlayerId, Replicated, RoomId};
use space3d_server::clock::{SystemUnixClock, UnixClock};
use space3d_server::config::QueueConfig;
use space3d_server::game::{GameDefinition, RecoveryPolicy, RoomSpec};
use space3d_server::gs::room::{PlayerDataLoaded, RoomContext, RoomControl};
use space3d_server::security::random_bytes;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::Arc;

/// The rating of a player whose ticket names none, as of a new account.
const UNRATED: f64 = 1500.0;

/// A game written in C#.
pub struct CsGame {
    schema: Arc<Protocol>,
    /// One at least.
    modes: Vec<Mode>,
    callbacks: Callbacks,
}

/// A mode of the game.
struct Mode {
    name: String,
    /// The teams of a room, 0 for none.
    teams: u16,
    /// The players of a team, or of a room without teams.
    team_size: u16,
}

impl Mode {
    /// How many players a room takes.
    fn seats(&self) -> u16 {
        self.teams.max(1) * self.team_size
    }
}

/// The modes that C# names, or "play" with 16 players.
///
/// # Safety
///
/// `callbacks.modes` is valid for `mode_count` entries, and each name for its length.
unsafe fn modes_of(callbacks: &Callbacks) -> Result<Vec<Mode>, String> {
    let entries = if callbacks.mode_count == 0 || callbacks.modes.is_null() {
        &[]
    } else {
        // SAFETY: promised by the caller.
        unsafe { std::slice::from_raw_parts(callbacks.modes, callbacks.mode_count as usize) }
    };
    if entries.is_empty() {
        return Ok(vec![Mode {
            name: "play".into(),
            teams: 0,
            team_size: 16,
        }]);
    }
    let mode = |entry: &ModeEntry| {
        // SAFETY: promised by the caller.
        let name = unsafe { std::slice::from_raw_parts(entry.name, entry.name_len as usize) };
        let named = |b: &u8| b.is_ascii_alphanumeric() || b"_.-".contains(b);
        if !(1..=32).contains(&name.len()) || !name.iter().all(named) {
            return Err("a mode has a name that no mode can have".to_owned());
        }
        let number = |value: u32| u16::try_from(value).ok();
        let (teams, team_size) = (number(entry.teams), number(entry.team_size));
        match (teams, team_size) {
            (Some(teams), Some(team_size)) if team_size > 0 && teams.max(1).checked_mul(team_size).is_some() => {
                Ok(Mode {
                    name: String::from_utf8_lossy(name).into_owned(),
                    teams,
                    team_size,
                })
            }
            _ => Err("a mode takes no players, or too many".to_owned()),
        }
    };
    entries.iter().map(mode).collect()
}

// SAFETY: `new`'s caller promises that the functions and their context may be used from any thread.
unsafe impl Send for CsGame {}
// SAFETY: see above.
unsafe impl Sync for CsGame {}

impl CsGame {
    /// Read the protocol and keep the functions.
    ///
    /// # Safety
    ///
    /// The protocol is valid for `protocol_len` bytes during this call. The functions and `context` are valid for as
    /// long as the game and every room it built live, and may be called from any thread.
    pub unsafe fn new(callbacks: Callbacks) -> Result<Self, String> {
        if callbacks.size as usize != size_of::<Callbacks>() || callbacks.protocol.is_null() {
            return Err("the program and the server library are not from the same build".into());
        }
        // SAFETY: promised by the caller.
        let bytes = unsafe { std::slice::from_raw_parts(callbacks.protocol, callbacks.protocol_len as usize) };
        Ok(Self {
            schema: Protocol::parse(bytes)?,
            // SAFETY: promised by the caller.
            modes: unsafe { modes_of(&callbacks) }?,
            callbacks,
        })
    }

    /// The game's protocol.
    pub fn schema(&self) -> &Arc<Protocol> {
        &self.schema
    }

    /// The queues of matches that the player service has for the game: each mode is one, by its name. A match starts
    /// when its teams are full; a mode without teams also after the longest wait, with two players or more.
    pub fn queues(&self) -> Vec<QueueConfig> {
        let queue = |mode: &Mode| QueueConfig {
            name: mode.name.clone(),
            mode: mode.name.clone(),
            teams: mode.teams.max(1),
            team_size: mode.team_size,
            min_players: if mode.teams == 0 {
                mode.team_size.min(2)
            } else {
                mode.seats()
            },
            ..Default::default()
        };
        self.modes.iter().map(queue).collect()
    }
}

impl GameDefinition for CsGame {
    fn game_id(&self) -> &str {
        &self.schema.game
    }

    /// The game's modes: quick play opens no rooms of other modes that players make up.
    fn modes(&self) -> Vec<String> {
        self.modes.iter().map(|mode| mode.name.clone()).collect()
    }

    /// The room of the developer's `ws://` address: of the mode "play", else of the first.
    fn dev_room_spec(&self) -> RoomSpec {
        let mode = self.modes.iter().find(|mode| mode.name == "play");
        let mode = mode.unwrap_or(&self.modes[0]);
        RoomSpec {
            room_id: RoomId(1),
            mode: mode.name.clone(),
            max_players: mode.seats(),
            ..Default::default()
        }
    }

    /// Teams without a match are a lobby's room. It keeps what its mode says: a mode without teams, whose room takes
    /// its members (on no team) and no more players than the mode does. A mode with teams has no lobbies: its rooms
    /// are matches, with full teams.
    fn validate_spec(&self, spec: &RoomSpec) -> Result<(), String> {
        if !spec.is_lobby() {
            return Ok(());
        }
        let Some(mode) = self.modes.iter().find(|mode| mode.name == spec.mode) else {
            return Err(format!("this game has no mode '{}'", spec.mode));
        };
        if mode.teams != 0 || spec.teams.len() != 1 {
            return Err(format!("the mode '{}' has teams, so it has no lobbies", mode.name));
        }
        if spec.max_players > mode.seats() {
            return Err(format!(
                "a room of '{}' takes {} players at most",
                mode.name,
                mode.seats()
            ));
        }
        Ok(())
    }

    fn protocol(&self, app: &mut App) {
        install(&self.schema, app);
    }

    fn build_room(&self, app: &mut App, spec: &RoomSpec) {
        let info = RoomInfo {
            room: spec.room_id.0,
            seed: spec.seed,
            tick_hz: app.resources.get::<TickRate>().map_or(60.0, |r| r.hz),
            max_players: spec.max_players.into(),
            mode: spec.mode.as_ptr(),
            mode_len: spec.mode.len() as u32,
            lobby: spec.is_lobby().into(),
        };
        let room = Room::new(self.callbacks, &info).unwrap_or_else(|e| fail(&format!("no room: {e}")));
        // SAFETY: promised to `new`.
        app.insert_resource(unsafe { MovementHost::new(self.callbacks.movement, self.callbacks.context) });
        app.init_resource::<MovementProblem>();
        // The server has these in its rooms; a harness without its plugin does not.
        app.init_resource::<RoomControl>();
        app.add_event::<PlayerDataLoaded>();
        let created = app.resources.get::<RoomContext>().map(|c| c.created_ms);
        let results = Results {
            // Without one of matchmaking, a random one. Not the room's number: a room that closed can be made again
            // under it (by a ticket from before), and its match would count as recorded already.
            match_id: spec
                .match_id
                .unwrap_or_else(|| MatchId(u64::from_le_bytes(random_bytes()))),
            room_id: spec.room_id,
            mode: spec.mode.clone(),
            started_ms: created.unwrap_or_else(|| SystemUnixClock.now_ms()),
            lobby: spec.is_lobby(),
            ended: false,
            best: HashMap::new(),
        };
        let mut rules = Rules {
            messages: vec![EventReader::default(); self.schema.messages.len()],
            protocol: self.schema.clone(),
            room,
            joined: EventReader::default(),
            left: EventReader::default(),
            loaded: EventReader::default(),
            outbox: Outbox::default(),
            data: Data::new(info.tick_hz),
            results,
            started: false,
            // A match or a lobby of a mode without teams is one team for the player service: the game is told of
            // none. Teams that a room has all the same (a queue of a config file with several) stay.
            teamless: spec.teams.len() == 1 && self.modes.iter().any(|mode| mode.name == spec.mode && mode.teams == 0),
        };
        app.add_system_named(Stage::Update, "cs::room", move |ctx| rules.run(ctx));
    }

    /// The state of a C# room is not saved, so there is nothing to restore on another server.
    fn recovery_policy(&self, _spec: &RoomSpec) -> RecoveryPolicy {
        RecoveryPolicy::Abandon
    }
}

/// The engine rebuilds a room that panics.
fn fail(message: &str) -> ! {
    tracing::error!(error = message, "a C# room failed");
    panic!("{message}");
}

/// Call a C# function; the error it wrote, if it says so.
fn call(f: impl FnOnce(*mut u8, u32) -> u32) -> Result<(), String> {
    let mut error = [0u8; 4096];
    let n = f(error.as_mut_ptr(), error.len() as u32);
    if n == 0 {
        return Ok(());
    }
    Err(String::from_utf8_lossy(&error[..(n as usize).min(error.len())]).into_owned())
}

/// The C# object of one room, freed with the room's app.
struct Room {
    handle: *mut c_void,
    callbacks: Callbacks,
}

// SAFETY: C# rooms may be called from any thread, and the app that owns this one calls it from one at a time.
unsafe impl Send for Room {}

impl Room {
    fn new(callbacks: Callbacks, info: &RoomInfo) -> Result<Self, String> {
        let mut handle = std::ptr::null_mut();
        // SAFETY: promised to `CsGame::new`.
        call(|error, room| unsafe { (callbacks.room_new)(callbacks.context, info, &mut handle, error, room) })?;
        if handle.is_null() {
            return Err("C# made no room".into());
        }
        Ok(Self { handle, callbacks })
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        // SAFETY: promised to `CsGame::new`; the handle came from `room_new` and is freed once.
        unsafe { (self.callbacks.room_free)(self.handle) }
    }
}

/// What C# is told in a tick, in this order: who came, what they sent, who left, and the loads that are answered
/// (none of a player who left before).
enum Call {
    Joined(Newcomer),
    Message(u64, usize, Vec<u8>),
    Left(u64),
    Loaded(Answer),
}

/// A player who came, as their ticket says.
struct Newcomer {
    player: u64,
    name: String,
    /// -1: no team.
    team: i32,
    rating: f64,
}

impl Newcomer {
    fn new(identity: &PlayerIdentity, teamless: bool) -> Self {
        let rating = identity.extra.get("rating").and_then(serde_json::Value::as_f64);
        let team = identity.team.filter(|_| !teamless);
        Self {
            player: identity.player.0,
            name: identity.display_name.clone(),
            team: team.map_or(-1, i32::from),
            rating: rating.unwrap_or(UNRATED),
        }
    }
}

/// The system of a room that calls C#, after the simulation of the tick.
struct Rules {
    protocol: Arc<Protocol>,
    room: Room,
    joined: EventReader,
    left: EventReader,
    /// By message.
    messages: Vec<EventReader>,
    loaded: EventReader,
    outbox: Outbox,
    data: Data,
    results: Results,
    started: bool,
    /// The room is a match's or a lobby's, of a mode without teams.
    teamless: bool,
}

impl Rules {
    fn run(&mut self, ctx: &mut SystemCtx) {
        if let Some(error) = ctx.resources.get_mut::<MovementProblem>().and_then(|p| p.0.take()) {
            fail(&format!("the movement function failed: {error}"));
        }
        if !self.started {
            // A room restored after a crash has the things of before, and a new C# room that knows nothing of them.
            let old: Vec<Entity> = ctx
                .world
                .query::<(Entity, &Replicated)>()
                .without::<&CsThing>()
                .iter()
                .map(|(e, _)| e)
                .collect();
            for e in old {
                let _ = ctx.world.despawn(e);
            }
        }
        let calls = self.collect(ctx.resources);
        // Out of the resources while C# runs, so that its calls can reach them.
        let Some(mut server) = ctx.resources.remove::<NetServer>() else {
            return;
        };
        let mut control = ctx.resources.remove::<RoomControl>().unwrap_or_default();
        let context = ctx.resources.get::<RoomContext>();
        let draining = context.is_some_and(|context| context.drain_deadline_ms.is_some());
        let tick = server.tick().0;
        let mut cx = RoomCtx {
            world: ctx.world,
            server: &mut server,
            protocol: &self.protocol,
            outbox: &mut self.outbox,
            data: &mut self.data,
            control: &mut control,
            results: &mut self.results,
            draining,
        };
        let result = tell(&self.room, &mut cx, tick, &mut self.started, calls);
        cx.outbox.flush(cx.world, cx.server, cx.protocol);
        ctx.resources.insert(server);
        // The engine takes these at the end of the tick.
        self.data.send(&mut control, tick);
        ctx.resources.insert(control);
        if let Err(error) = result {
            fail(&error);
        }
    }

    fn collect(&mut self, resources: &Resources) -> Vec<Call> {
        let mut calls = Vec::new();
        if let Some(events) = resources.get::<Events<PlayerJoined>>() {
            let joined = self.joined.read(events);
            let teamless = self.teamless;
            calls.extend(joined.map(|j| Call::Joined(Newcomer::new(&j.identity, teamless))));
        }
        for (index, reader) in self.messages.iter_mut().enumerate() {
            message_slot!(index, I => {
                if let Some(events) = resources.get::<Events<FromClient<MessageSlot<I>>>>() {
                    calls.extend(reader.read(events).map(|m| Call::Message(m.player.0, index, m.message.0.clone())));
                }
            });
        }
        if let Some(events) = resources.get::<Events<PlayerLeft>>() {
            let server = resources.get::<NetServer>();
            for left in self.left.read(events) {
                let player = left.player.0;
                // Who left and came again within one tick has a slot again: the old one goes before the new one
                // comes, or its leaving would take the new one's things.
                let again = server.is_some_and(|server| server.client_of(left.player).is_some());
                let joined = calls
                    .iter()
                    .position(|call| matches!(call, Call::Joined(new) if new.player == player));
                match joined {
                    Some(at) if again => calls.insert(at, Call::Left(player)),
                    _ => calls.push(Call::Left(player)),
                }
            }
        }
        let now = resources.get::<NetServer>().map_or(0, |server| server.tick().0);
        let loaded: Vec<&PlayerDataLoaded> = resources
            .get::<Events<PlayerDataLoaded>>()
            .map_or_else(Vec::new, |events| self.loaded.read(events).collect());
        calls.extend(self.data.answers(loaded, now).into_iter().map(Call::Loaded));
        calls
    }
}

/// The pointer C# gets for one call.
fn pointer(cx: &mut RoomCtx<'_>) -> *mut c_void {
    (&raw mut *cx).cast()
}

fn tell(room: &Room, cx: &mut RoomCtx<'_>, tick: u32, started: &mut bool, calls: Vec<Call>) -> Result<(), String> {
    let (c, handle) = (room.callbacks, room.handle);
    let named = |what: &str, result: Result<(), String>| result.map_err(|e| format!("{what}: {e}"));
    // SAFETY (every call below): promised to `CsGame::new`; `pointer(cx)` is used only during the call.
    if !std::mem::replace(started, true) {
        let cx = pointer(cx);
        named("Start", call(|e, n| unsafe { (c.start)(handle, cx, tick, e, n) }))?;
    }
    let mut thrown_out = Vec::new();
    let mut left = Vec::new();
    for next in calls {
        match next {
            Call::Joined(new) => {
                let cx = pointer(cx);
                let (name, name_len) = (new.name.as_ptr(), new.name.len() as u32);
                let result = call(|e, n| unsafe {
                    (c.joined)(handle, cx, new.player, name, name_len, new.team, new.rating, e, n)
                });
                named("Joined", result)?;
            }
            Call::Message(player, index, mut bytes) => {
                let protocol = cx.protocol;
                let Some(message) = protocol.messages.get(index) else {
                    continue;
                };
                if thrown_out.contains(&player) {
                    continue;
                }
                if let Err(why) = message.layout.check(&bytes) {
                    tracing::warn!(player, message = %message.name, why, "a client sent what is not a message");
                    cx.server
                        .kick(PlayerId(player), DisconnectCode::ProtocolViolation, why, false);
                    thrown_out.push(player);
                    continue;
                }
                let server = &*cx.server;
                message.layout.map_entities(&mut bytes, |id| here(server, id));
                let cx = pointer(cx);
                let result = call(|e, n| unsafe {
                    (c.message)(
                        handle,
                        cx,
                        player,
                        index as u32,
                        bytes.as_ptr(),
                        bytes.len() as u32,
                        e,
                        n,
                    )
                });
                named("a message handler", result)?;
            }
            Call::Left(player) => {
                let pointer = pointer(cx);
                named("Left", call(|e, n| unsafe { (c.left)(handle, pointer, player, e, n) }))?;
                cx.despawn_owned(player);
                // After Left, so that what it asked for is forgotten too.
                cx.data.forget(player);
                left.push(player);
            }
            Call::Loaded(Answer { player, request, found }) => {
                if left.contains(&player) {
                    continue;
                }
                let (found, value) = match &found {
                    Found::Value(value) => (LOADED_VALUE, value.as_str()),
                    Found::Nothing => (LOADED_NOTHING, ""),
                    Found::Failed => (LOADED_FAILED, ""),
                };
                let cx = pointer(cx);
                let result = call(|e, n| unsafe {
                    (c.loaded)(
                        handle,
                        cx,
                        player,
                        request,
                        found,
                        value.as_ptr(),
                        value.len() as u32,
                        e,
                        n,
                    )
                });
                named("the answer of a load", result)?;
            }
        }
    }
    let cx = pointer(cx);
    named("Tick", call(|e, n| unsafe { (c.tick)(handle, cx, tick, e, n) }))
}
