//! Fleet registry (player-service side, pure logic): registrations, heartbeats, leases, room
//! directory, presence, allocation, orphan detection.
//!
//! Allocation: servers in the region (any region if none there) with matching `game_id` +
//! `schema_hash` (when given), `Ready`, not draining, enough free seats (capacity − players −
//! reserved) → lowest `players/capacity + tick_p99/tick_budget` → reserve seats for the ticket
//! TTL (released when the players show up in presence or the reservation expires).

use crate::game::RoomSpec;
use crate::gs::fleet::{FleetDown, FleetUp, Heartbeat, OpOrigin, ServerRegistration};
use crate::gs::rooms::{RoomOrigin, RoomStatus};
use space3d_replication::{PlayerId, RoomId};
use std::collections::{BTreeMap, BTreeSet};

/// Server liveness.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerState {
    /// Heartbeating.
    Ready,
    /// Draining (no new allocations).
    Draining,
    /// Lease expired.
    Dead,
}

impl ServerState {
    /// Metric label.
    pub fn label(self) -> &'static str {
        match self {
            ServerState::Ready => "ready",
            ServerState::Draining => "draining",
            ServerState::Dead => "dead",
        }
    }
}

/// One registered game server.
#[derive(Clone, Debug, PartialEq)]
pub struct ServerRecord {
    /// Registration.
    pub registration: ServerRegistration,
    /// Last heartbeat.
    pub heartbeat: Heartbeat,
    /// Last heartbeat time (unix ms).
    pub last_seen_ms: i64,
    /// State.
    pub state: ServerState,
    /// Seats reserved by unexpired tickets.
    pub reserved: u32,
    /// Players present in its rooms per `PlayerJoined` / `PlayerLeft` (ahead of the next
    /// heartbeat's count, which lags by up to one heartbeat interval).
    pub present: u32,
    /// Sent `Deregister`: dead until it registers again (late heartbeats do not revive it).
    pub left: bool,
}

impl ServerRecord {
    /// Players on the server: the newer of the heartbeat count and the presence events.
    pub fn players(&self) -> u32 {
        self.heartbeat.players.max(self.present)
    }

    /// Free player seats.
    pub fn free_seats(&self) -> u32 {
        self.registration
            .capacity
            .max_players
            .saturating_sub(self.players())
            .saturating_sub(self.reserved)
    }

    fn allocatable(&self) -> bool {
        self.state == ServerState::Ready && !self.heartbeat.draining
    }
}

/// `(region, state) → servers` and `region → free seats` (see [`FleetRegistry::census`]).
pub type Census = (BTreeMap<(String, &'static str), usize>, BTreeMap<String, u64>);

/// A game build: which game servers can host a room (or a client). Empty `game_id` / zero
/// `schema_hash` match any server.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Build {
    /// `GameDefinition::game_id`.
    pub game_id: String,
    /// Replication schema hash.
    pub schema_hash: u64,
}

impl Build {
    /// A specific build.
    pub fn new(game_id: &str, schema_hash: u64) -> Self {
        Self {
            game_id: game_id.to_owned(),
            schema_hash,
        }
    }

    /// The build a server registered with.
    pub fn of(registration: &ServerRegistration) -> Self {
        Self::new(&registration.game_id, registration.schema_hash)
    }

    /// Whether a server registered with `registration` can host this build.
    pub fn accepts(&self, registration: &ServerRegistration) -> bool {
        self.accepts_build(&Self::of(registration))
    }

    /// Whether a server (or a room) of build `other` can host this build.
    pub fn accepts_build(&self, other: &Build) -> bool {
        (self.game_id.is_empty() || other.game_id == self.game_id)
            && (self.schema_hash == 0 || other.schema_hash == self.schema_hash)
    }
}

/// A room known to the player service.
#[derive(Clone, Debug, PartialEq)]
pub struct RoomEntry {
    /// Hosting server.
    pub server: String,
    /// Build of the server that created the room: a restore (rejoin after a server loss) only
    /// goes to a server of the same game and schema, which can load its checkpoint.
    pub build: Build,
    /// Spec (known for rooms the player service allocated or that reported `RoomOpened`).
    pub spec: Option<RoomSpec>,
    /// Last reported status (`None` until the server reports the room).
    pub status: Option<RoomStatus>,
    /// The hosting server died; the room awaits rejoin + restore.
    pub orphaned: bool,
    /// The room is about to move (`FleetUp::RoomMoving`: a draining server froze it for a
    /// handoff, or closes it restorable at shutdown) and its final checkpoint is being stored;
    /// cleared when it is (`RoomClosed { restorable }`).
    pub moving: bool,
    /// When `moving` was set (unix ms; see [`HANDOFF_STALL_MS`]).
    pub moving_since_ms: i64,
    /// When the entry was created / orphaned (unix ms).
    pub since_ms: i64,
}

/// Side effects the supervisor must perform after feeding a message.
#[derive(Clone, Debug, PartialEq)]
pub enum FleetEffect {
    /// Send to a server.
    Send {
        /// Server id.
        server: String,
        /// Message.
        msg: FleetDown,
    },
    /// Apply an outbox op (store), then ack it; or answer a `FetchPlayerData`.
    Apply {
        /// Server id.
        server: String,
        /// The op.
        op: FleetUp,
    },
    /// A server died: its rooms are orphaned (eligible for rejoin + restore).
    Orphaned {
        /// Rooms.
        rooms: Vec<RoomId>,
    },
}

#[derive(Clone, Debug, PartialEq)]
struct Reservation {
    server: String,
    room: Option<RoomId>,
    seats: u32,
    expires_ms: i64,
    /// The one player a quick-play / rejoin seat was reserved for (a player holds at most
    /// one such reservation: a new one releases the previous).
    holder: Option<PlayerId>,
}

/// A room that moved to another server (rejoin → restore): its live copy there, and the point
/// it was restored from. Outbox ops of any other copy (one left running behind a fleet
/// partition, or replayed by a lost server that came back) made after that point are not part
/// of the live copy's history and are dropped (acked, not applied). Kept after the room entry is
/// gone (a stale outbox may replay much later), for [`FENCE_TTL_MS`].
#[derive(Clone, Debug, PartialEq)]
struct Fence {
    live: String,
    /// Reported by the live copy's status; `Unknown` until then (ops of other copies wait).
    origin: RoomOrigin,
    since_ms: i64,
}

/// How long the player service keeps a moved room's fence (the point its live copy was
/// restored from; ops of other copies made after it are dropped).
pub const FENCE_TTL_MS: i64 = 24 * 3_600_000;

/// What to do with an outbox op.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OpVerdict {
    Apply,
    /// From a stale copy, after the point the live copy was restored from: ack, don't apply.
    Stale,
    /// The live copy has not reported its restore point yet: neither apply nor ack (the
    /// outbox sends it again).
    Hold,
}

/// A room still moving this long after its server said so (`FleetUp::RoomMoving`) is given up
/// on: its final checkpoint never got stored (the room crashed or hung while frozen, its store
/// kept failing). A rejoin then restores it elsewhere from the last checkpoint that was stored,
/// and the copy left behind is closed (`FleetDown::RoomSuperseded`) instead of holding every
/// rejoin forever.
pub const HANDOFF_STALL_MS: i64 = 30_000;

/// Whether a rejoin into a room has to wait for its handoff ([`FleetRegistry::moving`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moving {
    /// Not moving: the rejoin goes to where the room is (or restores it if it was lost).
    No,
    /// Moving: wait until the room is stored (`RoomClosed { restorable }`), then restore it.
    Yes,
    /// The move stalled ([`HANDOFF_STALL_MS`]): restore from the last stored checkpoint.
    Stalled,
}

/// Why quick play cannot join a persistent room where it is (see
/// [`FleetRegistry::displaced_room_for`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Displaced {
    /// Moving ([`Moving::Yes`]): wait until its final checkpoint is stored.
    Moving,
    /// Handed off, lost with its server, or its move stalled: restore it on another server
    /// (as its players' rejoin would).
    Restorable,
}

/// Tick budget used in the load score (60 Hz).
const TICK_BUDGET_US: f64 = 16_667.0;
/// Rooms allocated but never reported are forgotten after this.
const PENDING_ROOM_TTL_MS: i64 = 120_000;

/// The registry.
#[derive(Debug)]
pub struct FleetRegistry {
    servers: BTreeMap<String, ServerRecord>,
    rooms: BTreeMap<RoomId, RoomEntry>,
    fences: BTreeMap<RoomId, Fence>,
    presence: BTreeMap<PlayerId, RoomId>,
    /// Who has been in each lobby's room, for as long as the room is known (see [`Self::has_been_in_lobby_room`]).
    lobby_visits: BTreeSet<(RoomId, PlayerId)>,
    reservations: Vec<Reservation>,
    lease_ttl_ms: i64,
    /// Orphaned rooms are forgotten after this (their checkpoints are too old to restore).
    orphan_ttl_ms: i64,
}

impl Default for FleetRegistry {
    fn default() -> Self {
        Self::new(10_000, 300_000)
    }
}

mod allocation;

impl FleetRegistry {
    /// Registry with a lease TTL and an orphan retention time.
    pub fn new(lease_ttl_ms: i64, orphan_ttl_ms: i64) -> Self {
        Self {
            servers: BTreeMap::new(),
            rooms: BTreeMap::new(),
            fences: BTreeMap::new(),
            presence: BTreeMap::new(),
            lobby_visits: BTreeSet::new(),
            reservations: Vec::new(),
            lease_ttl_ms,
            orphan_ttl_ms,
        }
    }

    fn recount_reserved(&mut self) {
        for s in self.servers.values_mut() {
            s.reserved = 0;
            s.present = 0;
        }
        for r in &self.reservations {
            if let Some(s) = self.servers.get_mut(&r.server) {
                s.reserved += r.seats;
            }
        }
        for room in self.presence.values() {
            if let Some(s) = self.rooms.get(room).and_then(|e| self.servers.get_mut(&e.server)) {
                s.present += 1;
            }
        }
    }

    /// Players present per room (presence events; see [`ServerRecord::present`]).
    fn present_per_room(&self) -> BTreeMap<RoomId, u32> {
        let mut n = BTreeMap::new();
        for room in self.presence.values() {
            *n.entry(*room).or_insert(0) += 1;
        }
        n
    }

    /// Feed a message from server `server_id` (the connection's registered id) at `now_ms`.
    pub fn on_message(&mut self, server_id: &str, msg: FleetUp, now_ms: i64) -> Vec<FleetEffect> {
        match msg {
            FleetUp::Register(reg) => {
                let id = reg.server_id.clone();
                // A (re)registration means a fresh process or a re-established link: rooms the
                // server hosted are orphaned until its next heartbeat lists them again (a
                // restarted pod with the same id has lost them; players rejoin + restore).
                for e in self.rooms.values_mut().filter(|e| e.server == id && e.status.is_some()) {
                    e.orphaned = true;
                    e.since_ms = now_ms;
                }
                self.servers.insert(
                    id.clone(),
                    ServerRecord {
                        registration: reg,
                        heartbeat: Heartbeat::default(),
                        last_seen_ms: now_ms,
                        state: ServerState::Ready,
                        reserved: 0,
                        present: 0,
                        left: false,
                    },
                );
                self.recount_reserved();
                vec![FleetEffect::Send {
                    server: id,
                    msg: FleetDown::Registered {
                        lease_ttl_ms: self.lease_ttl_ms as u64,
                        bans: Vec::new(),
                    },
                }]
            }
            FleetUp::Heartbeat(hb) => {
                // Rooms this server still runs that were restored elsewhere while its lease
                // had lapsed (a fleet-link partition): that copy is stale — close it, and never
                // let it take the room's entry or presence back.
                let mut effects = self.supersede_moved(server_id, hb.rooms.iter().map(|r| r.room_id));
                let Some(rec) = self.servers.get_mut(server_id).filter(|r| !r.left) else {
                    if !self.servers.contains_key(server_id) {
                        // Forgotten after its lease expired (the link outlived the partition):
                        // ask it to register again instead of ignoring it forever.
                        effects.push(FleetEffect::Send {
                            server: server_id.to_owned(),
                            msg: FleetDown::Reregister,
                        });
                    }
                    return effects;
                };
                if rec.state == ServerState::Dead {
                    tracing::warn!(server = %server_id, "heartbeat from a server whose lease had expired; reinstated");
                }
                rec.last_seen_ms = now_ms;
                rec.state = if hb.draining {
                    ServerState::Draining
                } else {
                    ServerState::Ready
                };
                let reported: Vec<RoomId> = hb.rooms.iter().map(|r| r.room_id).collect();
                let build = Build::of(&rec.registration);
                for status in &hb.rooms {
                    if self.moved_away(status.room_id, server_id) {
                        continue;
                    }
                    if let Some(f) = self.fences.get_mut(&status.room_id)
                        && f.live == server_id
                        && f.origin == RoomOrigin::Unknown
                    {
                        f.origin = status.origin;
                    }
                    let entry = self.rooms.entry(status.room_id).or_insert_with(|| RoomEntry {
                        server: server_id.to_owned(),
                        build: build.clone(),
                        spec: None,
                        status: None,
                        orphaned: false,
                        moving: false,
                        moving_since_ms: 0,
                        since_ms: now_ms,
                    });
                    entry.server = server_id.to_owned();
                    entry.status = Some(status.clone());
                    entry.orphaned = false;
                    for p in &status.player_ids {
                        self.presence.insert(*p, status.room_id);
                    }
                }
                // Rooms this server reported before but not now are gone — except on a draining
                // server, where a room may vanish from the heartbeat just before its
                // `RoomClosed { restorable: true }` (handoff) arrives on the same link: those
                // are settled by that message (or by the lease when the server exits).
                let draining = hb.draining;
                let gone: Vec<RoomId> = self
                    .rooms
                    .iter()
                    .filter(|(id, e)| {
                        !draining
                            && e.server == server_id
                            && e.status.is_some()
                            && !e.orphaned
                            && !reported.contains(id)
                    })
                    .map(|(id, _)| *id)
                    .collect();
                for id in gone {
                    self.forget_room(id);
                }
                if let Some(rec) = self.servers.get_mut(server_id) {
                    rec.heartbeat = hb;
                }
                self.recount_reserved();
                effects
            }
            FleetUp::RoomOpened { room_id, spec } => {
                if self.moved_away(room_id, server_id) {
                    // Opened from a stale ticket after the room moved to another server.
                    return self.supersede_moved(server_id, [room_id]);
                }
                let build = self
                    .servers
                    .get(server_id)
                    .map(|r| Build::of(&r.registration))
                    .unwrap_or_default();
                let entry = self.rooms.entry(room_id).or_insert_with(|| RoomEntry {
                    server: server_id.to_owned(),
                    build,
                    spec: None,
                    status: None,
                    orphaned: false,
                    moving: false,
                    moving_since_ms: 0,
                    since_ms: now_ms,
                });
                entry.server = server_id.to_owned();
                entry.spec = Some(spec);
                entry.orphaned = false;
                Vec::new()
            }
            FleetUp::RoomClosed {
                room_id, restorable, ..
            } => {
                if self.rooms.get(&room_id).is_some_and(|e| e.server == server_id) {
                    if restorable {
                        // Handed off (drain) with a fresh checkpoint: keep presence and spec;
                        // the players' rejoin restores the room on another server.
                        if let Some(e) = self.rooms.get_mut(&room_id) {
                            e.orphaned = true;
                            e.moving = false;
                            e.status = None;
                            e.since_ms = now_ms;
                        }
                        self.reservations.retain(|r| r.room != Some(room_id));
                        self.recount_reserved();
                    } else {
                        self.forget_room(room_id);
                    }
                }
                Vec::new()
            }
            FleetUp::RoomMoving { room_id } => {
                if let Some(e) = self.rooms.get_mut(&room_id).filter(|e| e.server == server_id)
                    && !e.moving
                {
                    e.moving = true;
                    e.moving_since_ms = now_ms;
                }
                // The room keeps its clients until this answer: from here on their rejoins are
                // held (`moving`), not sent back to the room they are leaving.
                vec![FleetEffect::Send {
                    server: server_id.to_owned(),
                    msg: FleetDown::RoomMovingAck { room_id },
                }]
            }
            FleetUp::Deregister { reason } => {
                tracing::info!(server = %server_id, %reason, "game server deregistered");
                if let Some(rec) = self.servers.get_mut(server_id) {
                    rec.left = true;
                }
                self.kill_server(server_id, now_ms).into_iter().collect()
            }
            FleetUp::PlayerJoined { room_id, .. } | FleetUp::PlayerLeft { room_id, .. }
                if self.moved_away(room_id, server_id) =>
            {
                // Presence in a stale copy (see `supersede_moved`) is not presence.
                Vec::new()
            }
            FleetUp::PlayerJoined { room_id, player } => {
                let spec = self.rooms.get(&room_id).and_then(|e| e.spec.as_ref());
                if spec.is_some_and(RoomSpec::is_lobby) {
                    self.lobby_visits.insert((room_id, player));
                }
                // A rejoin (resume / new link) is not a new seat.
                let fresh = self.presence.insert(player, room_id) != Some(room_id);
                // The seat moves from the reservation to presence (the room's own reservation
                // first, then a server-wide one).
                let i = self
                    .reservations
                    .iter()
                    .position(|r| r.server == server_id && r.room == Some(room_id))
                    .or_else(|| {
                        self.reservations
                            .iter()
                            .position(|r| r.server == server_id && r.room.is_none())
                    });
                if let Some(i) = i.filter(|_| fresh) {
                    let r = &mut self.reservations[i];
                    r.seats = r.seats.saturating_sub(1);
                    if r.seats == 0 {
                        self.reservations.remove(i);
                    }
                }
                self.recount_reserved();
                Vec::new()
            }
            FleetUp::PlayerLeft { room_id, player } => {
                if self.presence.get(&player) == Some(&room_id) {
                    self.presence.remove(&player);
                    self.recount_reserved();
                }
                Vec::new()
            }
            op @ (FleetUp::MatchResult { .. } | FleetUp::PlayerDataWrite { .. } | FleetUp::SubmitScore { .. }) => {
                match op.origin().map_or(OpVerdict::Apply, |o| self.op_verdict(server_id, o)) {
                    OpVerdict::Apply => vec![FleetEffect::Apply {
                        server: server_id.to_owned(),
                        op,
                    }],
                    OpVerdict::Stale => {
                        let op_id = op.op_id().unwrap_or_default().to_owned();
                        tracing::warn!(
                            server = %server_id,
                            %op_id,
                            kind = op.kind(),
                            "op from a stale room copy (made after the live copy's restore point); dropped"
                        );
                        vec![FleetEffect::Send {
                            server: server_id.to_owned(),
                            msg: FleetDown::Ack { op_id },
                        }]
                    }
                    OpVerdict::Hold => Vec::new(),
                }
            }
            op @ FleetUp::FetchPlayerData { .. } => vec![FleetEffect::Apply {
                server: server_id.to_owned(),
                op,
            }],
        }
    }

    /// Whether an outbox op of `server_id` is part of its room's live history (see [`Fence`]).
    fn op_verdict(&self, server_id: &str, origin: OpOrigin) -> OpVerdict {
        let Some(fence) = self.fences.get(&origin.room_id).filter(|f| f.live != server_id) else {
            return OpVerdict::Apply;
        };
        match fence.origin {
            RoomOrigin::Unknown => OpVerdict::Hold,
            // The live copy started from nothing: none of this copy's later history is in it.
            RoomOrigin::Fresh => OpVerdict::Stale,
            RoomOrigin::Restored(point) if origin.at > point => OpVerdict::Stale,
            RoomOrigin::Restored(_) => OpVerdict::Apply,
        }
    }

    /// Whether `room` is known to live on a server other than `server_id` (it was restored
    /// or re-placed there): a copy `server_id` reports is stale.
    fn moved_away(&self, room: RoomId, server_id: &str) -> bool {
        self.rooms.get(&room).is_some_and(|e| e.server != server_id)
    }

    /// `FleetDown::RoomSuperseded` for every room in `rooms` that moved away from `server_id`.
    /// A game server whose lease lapsed during a fleet-link partition keeps running its rooms
    /// (a player-service outage must not end matches), so a player who rejoined meanwhile got
    /// the room restored elsewhere; the restored copy is authoritative (its epoch is newer and
    /// only its checkpoints are stored), and the stale one closes as soon as its server is
    /// heard from again (its clients are told to rejoin, which brings them to the live copy).
    fn supersede_moved(&self, server_id: &str, rooms: impl IntoIterator<Item = RoomId>) -> Vec<FleetEffect> {
        rooms
            .into_iter()
            .filter(|room| self.moved_away(*room, server_id))
            .map(|room_id| {
                tracing::warn!(
                    room = %room_id,
                    stale = %server_id,
                    live = %self.rooms[&room_id].server,
                    "stale copy of a room that was restored elsewhere; closing it"
                );
                FleetEffect::Send {
                    server: server_id.to_owned(),
                    msg: FleetDown::RoomSuperseded { room_id },
                }
            })
            .collect()
    }

    /// Void an orphaned room (`RecoveryPolicy::Abandon`): forget it, its presence and its
    /// reservations. Returns its entry.
    pub fn abandon_room(&mut self, id: RoomId) -> Option<RoomEntry> {
        let entry = self.rooms.get(&id).cloned()?;
        self.forget_room(id);
        Some(entry)
    }

    fn forget_room(&mut self, id: RoomId) {
        self.rooms.remove(&id);
        // Moved, but its new copy never reported a restore point (never built, build failed):
        // there is no live history to fence other copies' ops against.
        self.fences
            .retain(|room, f| *room != id || f.origin != RoomOrigin::Unknown);
        self.presence.retain(|_, r| *r != id);
        self.lobby_visits.retain(|(room, _)| *room != id);
        self.reservations.retain(|r| r.room != Some(id));
        self.recount_reserved();
    }

    /// Server `id` is gone (lease expired or deregistered): orphan its rooms (rejoin restores
    /// them elsewhere) and drop its reservations.
    fn kill_server(&mut self, id: &str, now_ms: i64) -> Option<FleetEffect> {
        let s = self.servers.get_mut(id)?;
        s.state = ServerState::Dead;
        s.heartbeat.players = 0;
        s.heartbeat.draining = false;
        let mut orphaned = Vec::new();
        for (room, e) in self.rooms.iter_mut().filter(|(_, e)| e.server == id && !e.orphaned) {
            e.orphaned = true;
            e.moving = false;
            e.since_ms = now_ms;
            orphaned.push(*room);
        }
        self.reservations.retain(|r| r.server != id);
        self.recount_reserved();
        (!orphaned.is_empty()).then_some(FleetEffect::Orphaned { rooms: orphaned })
    }

    /// Expire leases, reservations and stale pending/orphaned rooms; returns effects for dead
    /// servers.
    pub fn sweep(&mut self, now_ms: i64, lease_ttl_ms: i64) -> Vec<FleetEffect> {
        let mut effects = Vec::new();
        let dead: Vec<String> = self
            .servers
            .iter()
            .filter(|(_, s)| s.state != ServerState::Dead && now_ms.saturating_sub(s.last_seen_ms) > lease_ttl_ms)
            .map(|(id, _)| id.clone())
            .collect();
        for id in dead {
            tracing::warn!(server = %id, "game server lease expired");
            effects.extend(self.kill_server(&id, now_ms));
        }
        let before = self.reservations.len();
        self.reservations.retain(|r| r.expires_ms > now_ms);
        let stale: Vec<RoomId> = self
            .rooms
            .iter()
            .filter(|(_, e)| {
                (e.orphaned && now_ms.saturating_sub(e.since_ms) > self.orphan_ttl_ms)
                    || (!e.orphaned && e.status.is_none() && now_ms.saturating_sub(e.since_ms) > PENDING_ROOM_TTL_MS)
            })
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            self.forget_room(id);
        }
        if before != self.reservations.len() {
            self.recount_reserved();
        }
        self.fences
            .retain(|_, f| now_ms.saturating_sub(f.since_ms) <= FENCE_TTL_MS);
        // Dead servers are forgotten once their rooms are gone.
        let rooms = &self.rooms;
        self.servers
            .retain(|id, s| s.state != ServerState::Dead || rooms.values().any(|e| &e.server == id));
        effects
    }

    /// Where `player` currently plays (rejoin): `(room, server)`.
    pub fn room_of(&self, player: PlayerId) -> Option<(RoomId, String)> {
        let room = self.presence.get(&player)?;
        self.rooms.get(room).map(|e| (*room, e.server.clone()))
    }

    /// Whether `player` has been in the lobby's room `room`.
    pub fn has_been_in_lobby_room(&self, room: RoomId, player: PlayerId) -> bool {
        self.lobby_visits.contains(&(room, player))
    }

    /// A room entry.
    pub fn room(&self, id: RoomId) -> Option<&RoomEntry> {
        self.rooms.get(&id)
    }

    /// All rooms.
    pub fn rooms(&self) -> impl Iterator<Item = (&RoomId, &RoomEntry)> {
        self.rooms.iter()
    }

    /// A server.
    pub fn server(&self, id: &str) -> Option<&ServerRecord> {
        self.servers.get(id)
    }

    /// All servers.
    pub fn servers(&self) -> Vec<ServerRecord> {
        self.servers.values().cloned().collect()
    }

    /// `(region, state) → count` and `region → free seats` (metrics / autoscaling).
    pub fn census(&self) -> Census {
        let mut states = BTreeMap::new();
        let mut free = BTreeMap::new();
        for s in self.servers.values() {
            *states
                .entry((s.registration.region.clone(), s.state.label()))
                .or_insert(0) += 1;
            let f = free.entry(s.registration.region.clone()).or_insert(0u64);
            if s.allocatable() {
                *f += u64::from(s.free_seats());
            }
        }
        (states, free)
    }
}

#[cfg(test)]
mod tests;
