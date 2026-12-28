//! Seat allocation, persistent-world routing and handoff decisions.

use super::{
    Build, Displaced, Fence, FleetRegistry, HANDOFF_STALL_MS, Moving, Reservation, RoomEntry, ServerRecord,
    ServerState, TICK_BUDGET_US,
};
use crate::rooms::RoomOrigin;
use space3d_replication::{PlayerId, RoomId};
use space3d_server_security::RoomSpec;

/// Whether quick play may send a player into this room: one without teams.
fn drop_in(spec: &RoomSpec) -> bool {
    spec.teams.is_empty()
}

impl FleetRegistry {
    /// Pick a server for `seats` new players (any region if none fits in `region`; empty
    /// `game_id` / zero `schema_hash` match any server) and reserve the seats until
    /// `now_ms + reserve_ms`.
    pub fn allocate(
        &mut self,
        region: &str,
        game_id: &str,
        schema_hash: u64,
        seats: u32,
        now_ms: i64,
        reserve_ms: i64,
    ) -> Option<ServerRecord> {
        self.allocate_mode(region, &Build::new(game_id, schema_hash), "", seats, now_ms, reserve_ms)
    }

    /// Whether a server hosts rooms of `mode` (it listed the mode at registration, or listed
    /// none). An empty `mode` matches every server.
    pub fn hosts_mode(s: &ServerRecord, mode: &str) -> bool {
        mode.is_empty() || s.registration.modes.is_empty() || s.registration.modes.iter().any(|m| m == mode)
    }

    /// Whether `mode` is unknown to the fleet: allocatable servers of `build` exist and none of
    /// them hosts `mode`. (No server at all is a capacity problem, not an unknown mode.)
    pub fn mode_unknown(&self, build: &Build, mode: &str) -> bool {
        let mut any = false;
        for s in self
            .servers
            .values()
            .filter(|s| s.allocatable() && build.accepts(&s.registration))
        {
            if Self::hosts_mode(s, mode) {
                return false;
            }
            any = true;
        }
        any
    }

    /// Whether servers that take new rooms are there and none of them hosts `build`: an older or a changed game.
    /// (No server at all is a capacity problem: one may come.)
    pub fn build_unknown(&self, build: &Build) -> bool {
        let mut any = false;
        for s in self.servers.values().filter(|s| s.allocatable()) {
            if build.accepts(&s.registration) {
                return false;
            }
            any = true;
        }
        any
    }

    /// [`Self::allocate`] on servers that host `mode` (see [`Self::hosts_mode`]).
    pub fn allocate_mode(
        &mut self,
        region: &str,
        build: &Build,
        mode: &str,
        seats: u32,
        now_ms: i64,
        reserve_ms: i64,
    ) -> Option<ServerRecord> {
        let fits = |s: &ServerRecord, any_region: bool| {
            s.allocatable()
                && (any_region || region.is_empty() || s.registration.region == region)
                && build.accepts(&s.registration)
                && Self::hosts_mode(s, mode)
                && s.free_seats() >= seats
                && (s.registration.capacity.max_rooms == 0
                    || (s.heartbeat.rooms.len() as u32) < s.registration.capacity.max_rooms)
        };
        let score = |s: &ServerRecord| {
            let cap = s.registration.capacity.max_players.max(1) as f64;
            (s.players() + s.reserved) as f64 / cap + s.heartbeat.tick_p99_us as f64 / TICK_BUDGET_US
        };
        let pick = |any: bool| {
            self.servers
                .values()
                .filter(|s| fits(s, any))
                .min_by(|a, b| score(a).total_cmp(&score(b)))
                .map(|s| s.registration.server_id.clone())
        };
        let id = pick(false).or_else(|| pick(true))?;
        self.reservations.push(Reservation {
            server: id.clone(),
            room: None,
            seats,
            expires_ms: now_ms + reserve_ms,
            holder: None,
        });
        self.recount_reserved();
        self.servers.get(&id).cloned()
    }

    /// Record a room the player service created (tickets carry the spec; the server reports
    /// it with `RoomOpened` once built).
    pub fn note_room(&mut self, spec: &RoomSpec, server: &str, now_ms: i64) {
        // The seats `allocate` just reserved server-wide belong to this room: bind them, so
        // quick play counts them against the room's capacity.
        if let Some(r) = self
            .reservations
            .iter_mut()
            .rev()
            .find(|r| r.server == server && r.room.is_none())
        {
            r.room = Some(spec.room_id);
        }
        let build = self
            .servers
            .get(server)
            .map(|r| Build::of(&r.registration))
            .unwrap_or_default();
        self.rooms.insert(
            spec.room_id,
            RoomEntry {
                server: server.to_owned(),
                build,
                spec: Some(spec.clone()),
                status: None,
                orphaned: false,
                moving: false,
                moving_since_ms: 0,
                since_ms: now_ms,
            },
        );
    }

    /// An open room of `mode` with `seats` free (backfill; quick play takes [`Self::open_drop_in_room`]): the fullest
    /// one that still fits, on an allocatable server. Reserves the seats. A lobby's room is its members' alone.
    pub fn open_room(
        &mut self,
        mode: &str,
        seats: u32,
        now_ms: i64,
        reserve_ms: i64,
    ) -> Option<(ServerRecord, RoomSpec)> {
        self.open_room_for(mode, &Build::default(), seats, now_ms, reserve_ms)
    }

    /// [`Self::open_room`] on servers that can host `build` only.
    pub fn open_room_for(
        &mut self,
        mode: &str,
        build: &Build,
        seats: u32,
        now_ms: i64,
        reserve_ms: i64,
    ) -> Option<(ServerRecord, RoomSpec)> {
        self.open_room_where(mode, build, seats, now_ms, reserve_ms, |spec| !spec.is_lobby())
    }

    /// [`Self::open_room_for`] among the rooms without teams, which are the ones quick play may join: a room with
    /// teams was made for the players of a match or of a lobby.
    pub fn open_drop_in_room(
        &mut self,
        mode: &str,
        build: &Build,
        seats: u32,
        now_ms: i64,
        reserve_ms: i64,
    ) -> Option<(ServerRecord, RoomSpec)> {
        self.open_room_where(mode, build, seats, now_ms, reserve_ms, drop_in)
    }

    fn open_room_where(
        &mut self,
        mode: &str,
        build: &Build,
        seats: u32,
        now_ms: i64,
        reserve_ms: i64,
        wanted: fn(&RoomSpec) -> bool,
    ) -> Option<(ServerRecord, RoomSpec)> {
        let reserved_in = |room: RoomId| -> u32 {
            self.reservations
                .iter()
                .filter(|r| r.room == Some(room))
                .map(|r| r.seats)
                .sum()
        };
        let present = self.present_per_room();
        let best = self
            .rooms
            .iter()
            .filter_map(|(id, e)| {
                let spec = e.spec.as_ref()?;
                let server = self.servers.get(&e.server)?;
                // A moving room (its server drains) is not joinable where it is: see
                // `displaced_room_for`.
                if e.orphaned
                    || e.moving
                    || spec.mode != mode
                    || !wanted(spec)
                    || !server.allocatable()
                    || !build.accepts(&server.registration)
                {
                    return None;
                }
                let (reported, joinable) = e
                    .status
                    .as_ref()
                    .map_or((0, true), |s| (u32::from(s.players), s.joinable));
                // Presence events are ahead of the 1 Hz room status; reservations of players
                // who already joined are released on their `PlayerJoined`.
                let players = reported.max(present.get(id).copied().unwrap_or(0));
                let used = players + reserved_in(*id);
                (joinable && used + seats <= u32::from(spec.max_players)).then_some((used, *id))
            })
            .max_by_key(|(used, id)| (*used, std::cmp::Reverse(*id)))?;
        let entry = self.rooms.get(&best.1)?.clone();
        self.reservations.push(Reservation {
            server: entry.server.clone(),
            room: Some(best.1),
            seats,
            expires_ms: now_ms + reserve_ms,
            holder: None,
        });
        self.recount_reserved();
        Some((self.servers.get(&entry.server)?.clone(), entry.spec?))
    }

    /// The fullest persistent room of `mode` without teams with `seats` free, for a client of `build`, that
    /// quick play cannot join where it is ([`Self::open_drop_in_room`] skips it): it is moving to
    /// another server, or waits to be restored after a handoff or a server loss. A persistent
    /// room is one world: quick play waits for its handoff or restores it (as its players'
    /// rejoin would) instead of opening a second copy next to it — its players come back to
    /// the first one, and the world would stay split for good.
    ///
    /// A lost room (orphaned) counts once the loss is settled: its server is dead, handed it
    /// off, or was heard from since without listing it. Right after a server registers again,
    /// its rooms are orphaned until its next heartbeat lists them (a re-established link, not
    /// a restart): those stay where they are. Rooms voided on loss
    /// (`RecoveryPolicy::Abandon`) are not restored.
    pub fn displaced_room_for(
        &self,
        mode: &str,
        build: &Build,
        seats: u32,
        now_ms: i64,
    ) -> Option<(RoomId, Displaced)> {
        let present = self.present_per_room();
        self.rooms
            .iter()
            .filter_map(|(id, e)| {
                let spec = e.spec.as_ref()?;
                if !spec.persistent || spec.mode != mode || !drop_in(spec) || !build.accepts_build(&e.build) {
                    return None;
                }
                let displaced = if e.orphaned {
                    let abandon = e.status.as_ref().is_some_and(|s| s.abandon_on_loss);
                    (!abandon && self.orphan_settled(e)).then_some(Displaced::Restorable)?
                } else {
                    match self.moving(*id, now_ms) {
                        Moving::Yes => Displaced::Moving,
                        Moving::Stalled => Displaced::Restorable,
                        Moving::No => return None,
                    }
                };
                let reported = e.status.as_ref().map_or(0, |s| u32::from(s.players));
                let reserved: u32 = self
                    .reservations
                    .iter()
                    .filter(|r| r.room == Some(*id))
                    .map(|r| r.seats)
                    .sum();
                let used = reported.max(present.get(id).copied().unwrap_or(0)) + reserved;
                (used + seats <= u32::from(spec.max_players)).then_some((used, *id, displaced))
            })
            .max_by_key(|(used, id, _)| (*used, std::cmp::Reverse(*id)))
            .map(|(_, id, displaced)| (id, displaced))
    }

    /// Whether an orphaned room is lost where it was (see [`Self::displaced_room_for`]).
    fn orphan_settled(&self, e: &RoomEntry) -> bool {
        // Handed off: `RoomClosed { restorable }` cleared its status.
        e.status.is_none()
            || self
                .servers
                .get(&e.server)
                .is_none_or(|s| s.state == ServerState::Dead || s.last_seen_ms > e.since_ms)
    }

    /// The reservation made last (by [`Self::allocate`] / [`Self::open_room_for`]) is
    /// `player`'s: every other reservation `player` holds is released, so one account holds
    /// at most one unused quick-play / rejoin seat however often it asks.
    pub fn hold_last_reservation(&mut self, player: PlayerId) {
        let Some(last) = self.reservations.len().checked_sub(1) else {
            return;
        };
        self.reservations[last].holder = Some(player);
        let mut i = 0;
        self.reservations.retain(|r| {
            let keep = i == last || r.holder != Some(player);
            i += 1;
            keep
        });
        self.recount_reserved();
    }

    /// Reservations held by `player` (see [`Self::hold_last_reservation`]).
    pub fn reservations_of(&self, player: PlayerId) -> usize {
        self.reservations.iter().filter(|r| r.holder == Some(player)).count()
    }

    /// Move an orphaned room to a new server (rejoin → restore); the caller issues tickets.
    /// From now on the copy on `server` is the live one: ops of other copies made after the
    /// point it restores from are dropped (the room's fence, kept for [`FENCE_TTL_MS`]).
    pub fn reassign(&mut self, room: RoomId, server: &str, now_ms: i64) {
        if let Some(e) = self.rooms.get_mut(&room) {
            e.server = server.to_owned();
            e.orphaned = false;
            e.moving = false;
            e.status = None;
            e.since_ms = now_ms;
            self.fences.insert(
                room,
                Fence {
                    live: server.to_owned(),
                    origin: RoomOrigin::Unknown,
                    since_ms: now_ms,
                },
            );
        }
    }

    /// Whether a rejoin into `room` must wait for a handoff: the room said it is moving
    /// (`FleetUp::RoomMoving`), or it moves on drain and its server is draining (its
    /// `RoomMoving` may still be on the way). Never for a room whose server is gone (orphaned /
    /// dead: restore now).
    pub fn moving(&self, room: RoomId, now_ms: i64) -> Moving {
        let Some(e) = self.rooms.get(&room).filter(|e| !e.orphaned) else {
            return Moving::No;
        };
        let Some(server) = self.servers.get(&e.server).filter(|s| s.state != ServerState::Dead) else {
            return Moving::No;
        };
        if e.moving {
            if now_ms.saturating_sub(e.moving_since_ms) >= HANDOFF_STALL_MS {
                Moving::Stalled
            } else {
                Moving::Yes
            }
        } else if server.state == ServerState::Draining && e.status.as_ref().is_some_and(|s| s.moves_on_drain) {
            Moving::Yes
        } else {
            Moving::No
        }
    }
}
