//! The world of one room as C# changes it during a call: things, their structs, messages, saved data, results.

use crate::abi::MatchPlayer;
use crate::data::{Data, key_of};
use space3d_core::{Entity, Name, Transform, World};
use space3d_dotnet_schema::{
    Look, MessageSlot, Pose, Protocol, input_of, message_slot, remove_state, set_state, state_of,
};
use space3d_replication::protocol::handshake::DisconnectCode;
use space3d_replication::server::NetServer;
use space3d_replication::{ControlledBy, MatchId, NetId, PlayerId, Replicated, RoomId, Simulated, Target};
use space3d_server::clock::{SystemUnixClock, UnixClock};
use space3d_server::gs::room::{MatchResult, PlayerResult, RoomControl};
use std::collections::{HashMap, VecDeque};

/// The most bytes of the scene file that a thing is drawn as.
const MOST_LOOK: usize = 128;
/// The most bytes of a thing's name, which is a player's unless the game gives one. A longer one is cut: a player
/// chose it, and it must not stop the room.
const MOST_NAME: usize = 128;
/// Ticks a message waits at most for a new thing it names to get its number.
const MOST_WAIT: u32 = 10;

/// On every thing that C# made. A room that is restored after a crash keeps no others.
pub(crate) struct CsThing;

/// What a room tells the player service of its match and its scores, and remembers of that.
pub(crate) struct Results {
    /// Matchmaking's, else one of this room's own: the same however often the match ends, so that the player service
    /// records it once.
    pub match_id: MatchId,
    pub room_id: RoomId,
    pub mode: String,
    pub started_ms: i64,
    /// The room of a lobby: its match changes no rating.
    pub lobby: bool,
    /// The match ended: the room takes no new players any more.
    pub ended: bool,
    /// The best score that went out, by player and board.
    pub best: HashMap<(u64, String), i64>,
}

/// What the `s3ds_*` functions act on.
pub(crate) struct RoomCtx<'a> {
    pub(crate) world: &'a mut World,
    pub(crate) server: &'a mut NetServer,
    pub(crate) protocol: &'a Protocol,
    pub(crate) outbox: &'a mut Outbox,
    pub(crate) data: &'a mut Data,
    pub(crate) control: &'a mut RoomControl,
    pub(crate) results: &'a mut Results,
    /// The server stops: the room takes no new players any more.
    pub(crate) draining: bool,
}

impl RoomCtx<'_> {
    fn thing(&self, bits: u64) -> Option<Entity> {
        Entity::from_bits(bits).filter(|e| self.world.satisfies::<&CsThing>(*e))
    }

    pub(crate) fn spawn(&mut self, look: &[u8], pose: &Pose, owner: u64, name: &[u8]) -> u64 {
        let (Ok(look), Ok(name)) = (std::str::from_utf8(look), std::str::from_utf8(name)) else {
            return 0;
        };
        if look.len() > MOST_LOOK || !pose.is_finite() {
            return 0;
        }
        let name = &name[..name.floor_char_boundary(MOST_NAME)];
        let mut transform = Transform::IDENTITY;
        pose.apply(&mut transform);
        let thing = self
            .world
            .spawn((Replicated, transform, Look(look.to_owned()), CsThing));
        if !name.is_empty() {
            let _ = self.world.insert_one(thing, Name(name.to_owned()));
        }
        if owner != 0 {
            let _ = self.world.insert(thing, (ControlledBy(PlayerId(owner)), Simulated));
        }
        thing.to_bits().get()
    }

    pub(crate) fn despawn(&mut self, thing: u64) -> bool {
        self.thing(thing).is_some_and(|e| self.world.despawn(e).is_ok())
    }

    /// Remove the things that a player controls.
    pub(crate) fn despawn_owned(&mut self, player: u64) {
        let owned: Vec<Entity> = self
            .world
            .query::<(Entity, &ControlledBy)>()
            .with::<&CsThing>()
            .iter()
            .filter(|(_, c)| c.0 == PlayerId(player))
            .map(|(e, _)| e)
            .collect();
        for e in owned {
            let _ = self.world.despawn(e);
        }
    }

    pub(crate) fn pose(&self, thing: u64) -> Option<Pose> {
        let e = self.thing(thing)?;
        self.world.get::<&Transform>(e).ok().map(|t| Pose::from(*t))
    }

    pub(crate) fn set_pose(&mut self, thing: u64, pose: &Pose) -> bool {
        let Some(e) = self.thing(thing) else { return false };
        if !pose.is_finite() {
            return false;
        }
        self.world
            .get::<&mut Transform>(e)
            .map(|mut t| pose.apply(&mut t))
            .is_ok()
    }

    pub(crate) fn state(&self, thing: u64, state: u32, to: &mut [u8]) -> bool {
        let Some(e) = self.thing(thing) else { return false };
        match state_of(self.world, e, state as usize) {
            Some(bytes) if bytes.len() == to.len() => {
                to.copy_from_slice(&bytes);
                true
            }
            _ => false,
        }
    }

    pub(crate) fn set_state(&mut self, thing: u64, state: u32, bytes: &[u8]) -> bool {
        let Some(e) = self.thing(thing) else { return false };
        let Some(kind) = self.protocol.states.get(state as usize) else {
            return false;
        };
        if bytes.len() != kind.size {
            return false;
        }
        let mut bytes = bytes.to_vec();
        kind.layout.sanitize(&mut bytes);
        set_state(self.world, e, state as usize, &kind.layout, bytes)
    }

    pub(crate) fn remove_state(&mut self, thing: u64, state: u32) -> bool {
        let Some(e) = self.thing(thing) else { return false };
        remove_state(self.world, e, state as usize)
    }

    pub(crate) fn input(&self, thing: u64, to: &mut [u8]) -> bool {
        let Some(e) = self.thing(thing) else { return false };
        match input_of(self.world, e) {
            Some(input) if to.len() == self.protocol.input_size => {
                input.value(&self.protocol.input, to);
                // The player named things by their numbers in the network.
                let server = &*self.server;
                self.protocol.input.map_entities(to, |id| here(server, id));
                true
            }
            _ => false,
        }
    }

    pub(crate) fn send(&mut self, message: u32, to: u64, except: u64, bytes: &[u8]) -> bool {
        let Some(kind) = self.protocol.messages.get(message as usize) else {
            return false;
        };
        if !kind.from_server || kind.layout.check(bytes).is_err() {
            return false;
        }
        let target = match (to, except) {
            (0, 0) => Target::All,
            (0, except) => Target::AllExcept(PlayerId(except)),
            (to, _) => Target::Player(PlayerId(to)),
        };
        self.outbox.0.push_back(Outgoing {
            message: message as usize,
            target,
            bytes: bytes.to_vec(),
            since: self.server.tick().0,
        });
        self.outbox.flush(self.world, self.server, self.protocol);
        true
    }

    pub(crate) fn submit_score(&mut self, player: u64, board: &[u8], score: i64) -> bool {
        let Some(board) = key_of(board).filter(|_| player != 0) else {
            return false;
        };
        // A board keeps each player's highest, so only a higher score goes out: each one is a write of the player
        // service's database.
        let key = (player, board);
        if self.results.best.get(&key).is_none_or(|best| score > *best) {
            self.control.submit_score(&key.1, PlayerId(player), score);
            self.results.best.insert(key, score);
        }
        true
    }

    /// The match is over: its result goes out after this tick, and no new players come from now on.
    pub(crate) fn end_match(&mut self, players: &[MatchPlayer], winning_team: i32) -> bool {
        let winner_team = u16::try_from(winning_team).ok();
        let Some(mut players) = players.iter().map(result_of).collect::<Option<Vec<_>>>() else {
            return false;
        };
        if winner_team.is_none() && winning_team != -1 {
            return false;
        }
        // Anyone can gather accounts of their own in a lobby, so its match must rate nobody: with all of them on one
        // team, the player service records it and changes no rating.
        if self.results.lobby {
            players.iter_mut().for_each(|line| line.team = Some(0));
        }
        self.control.end_match(MatchResult {
            match_id: self.results.match_id,
            room_id: self.results.room_id,
            mode: self.results.mode.clone(),
            started_ms: self.results.started_ms,
            ended_ms: SystemUnixClock.now_ms(),
            winner_team,
            players,
            scores: Vec::new(),
            data: serde_json::Value::Null,
        });
        self.results.ended = true;
        self.server.set_joinable(false);
        true
    }

    pub(crate) fn close(&mut self, why: &[u8]) {
        let why = String::from_utf8_lossy(why);
        self.control
            .close(if why.is_empty() { "closed by the game" } else { &why });
    }

    pub(crate) fn is_open(&self) -> bool {
        self.server.is_joinable()
    }

    pub(crate) fn set_open(&mut self, open: bool) {
        // A server that stops closed its rooms, and a match that ended closed its own: they stay closed.
        if self.draining || (open && self.results.ended) {
            return;
        }
        self.server.set_joinable(open);
    }

    pub(crate) fn kick(&mut self, player: u64, reason: &[u8]) -> bool {
        let player = PlayerId(player);
        if self.server.client_of(player).is_none() {
            return false;
        }
        self.server
            .kick(player, DisconnectCode::Kicked, &String::from_utf8_lossy(reason), false);
        true
    }
}

/// A line of C#'s results as the engine takes it: `None` without a player, or with a place or a team out of range.
fn result_of(line: &MatchPlayer) -> Option<PlayerResult> {
    let team = match line.team {
        -1 => None,
        team => Some(u16::try_from(team).ok()?),
    };
    let place = u16::try_from(line.place).ok()?;
    (line.player != 0).then(|| PlayerResult {
        player: PlayerId(line.player),
        team,
        score: line.score,
        placement: (place > 0).then_some(place),
        stats: serde_json::Value::Null,
    })
}

/// The thing that a client calls `id`, as this room has it: 0 if it has none.
pub(crate) fn here(server: &NetServer, id: u64) -> u64 {
    let entity = u32::try_from(id).ok().and_then(|id| server.entity(NetId(id)));
    entity.map_or(0, |e| e.to_bits().get())
}

struct Outgoing {
    message: usize,
    target: Target,
    /// With this room's entities.
    bytes: Vec<u8>,
    since: u32,
}

/// Messages of the room on their way out, in the order C# sent them. One that names a thing made just now waits for
/// the thing to get its number (at the next snapshot), and the ones after it wait with it.
#[derive(Default)]
pub(crate) struct Outbox(VecDeque<Outgoing>);

impl Outbox {
    pub(crate) fn flush(&mut self, world: &World, server: &mut NetServer, protocol: &Protocol) {
        while let Some(next) = self.0.front() {
            let Some(kind) = protocol.messages.get(next.message) else {
                self.0.pop_front();
                continue;
            };
            let mut bytes = next.bytes.clone();
            let mut waiting = false;
            kind.layout.map_entities(&mut bytes, |bits| {
                let Some(e) = Entity::from_bits(bits) else { return 0 };
                if let Some(id) = server.net_id(e) {
                    return u64::from(id.0);
                }
                waiting |= world.satisfies::<&Replicated>(e);
                0
            });
            if waiting && server.tick().0.saturating_sub(next.since) < MOST_WAIT {
                return;
            }
            let Some(next) = self.0.pop_front() else { return };
            message_slot!(next.message, I => server.send(next.target, &MessageSlot::<I>(bytes)));
        }
    }
}
