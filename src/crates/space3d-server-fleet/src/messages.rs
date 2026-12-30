//! Messages on the game server to player service link.

use crate::rooms::{MatchResult, RoomStatus, RoomTick};
use serde::{Deserialize, Serialize};
use space3d_player_services::api::PlayerDataEntry;
use space3d_replication::{PlayerId, RoomId};
pub use space3d_server_matchmaking::{Capacity, ServerRegistration};
use space3d_server_security::{RoomSpec, security::bans::Ban, security::deleted::DeletedAccount};

/// Load report.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Heartbeat {
    /// Sequence.
    pub seq: u64,
    /// Connected players.
    pub players: u32,
    /// Server tick p99 (µs).
    pub tick_p99_us: u32,
    /// Draining.
    pub draining: bool,
    /// Rooms.
    pub rooms: Vec<RoomStatus>,
}

/// One player-data write (optimistic concurrency when `expected_version` is set).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DataWrite {
    /// Key.
    pub key: String,
    /// Value.
    pub value: serde_json::Value,
    /// Required version.
    pub expected_version: Option<i64>,
}

/// Where an outbox op was produced: its room and the point in that room copy's history (the
/// tick whose systems requested it). A player service drops the ops of a stale copy (one left
/// behind when the room was restored on another server) made after the point the live copy
/// was restored from — the live copy's state does not include them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpOrigin {
    /// Room.
    pub room_id: RoomId,
    /// Room epoch and tick.
    pub at: RoomTick,
}

/// Game server → player service.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum FleetUp {
    /// First message.
    Register(ServerRegistration),
    /// Periodic load report.
    Heartbeat(Heartbeat),
    /// A room was created (lazily from a ticket, or restored).
    RoomOpened {
        /// Room.
        room_id: RoomId,
        /// Spec.
        spec: RoomSpec,
    },
    /// A room closed.
    RoomClosed {
        /// Room.
        room_id: RoomId,
        /// Reason.
        reason: String,
        /// The room's state was checkpointed for a move (drain handoff of a persistent room,
        /// shutdown at the drain deadline): the player service keeps it as orphaned so its
        /// players' rejoin restores it on another server. `false` = gone for good.
        #[serde(default)]
        restorable: bool,
    },
    /// A room is about to move to another server: a draining server's persistent room (it
    /// freezes for its handoff) or a room closing restorable at shutdown.
    /// `RoomClosed { restorable: true }` follows once its final checkpoint is stored. The player
    /// service answers `FleetDown::RoomMovingAck` and from then on holds its players' rejoins
    /// until the room is stored (instead of sending them back to the room they left, or
    /// restoring an older checkpoint); the room sends its clients away only after that answer
    /// (or a short timeout).
    RoomMoving {
        /// Room.
        room_id: RoomId,
    },
    /// The server is leaving the fleet (drain finished): the player service marks it dead
    /// at once instead of waiting for its lease to expire.
    Deregister {
        /// Why.
        reason: String,
    },
    /// Presence: player joined a room (rejoin / assignment tracking).
    PlayerJoined {
        /// Room.
        room_id: RoomId,
        /// Player.
        player: PlayerId,
    },
    /// Presence: player left.
    PlayerLeft {
        /// Room.
        room_id: RoomId,
        /// Player.
        player: PlayerId,
    },
    /// Outbox: match result.
    MatchResult {
        /// Idempotency key.
        op_id: String,
        /// Result.
        result: MatchResult,
        /// The room copy and tick that produced it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        origin: Option<OpOrigin>,
    },
    /// Outbox: player-data writes.
    PlayerDataWrite {
        /// Idempotency key.
        op_id: String,
        /// Player.
        player: PlayerId,
        /// Writes.
        writes: Vec<DataWrite>,
        /// The room copy and tick that produced it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        origin: Option<OpOrigin>,
    },
    /// Outbox: leaderboard score.
    SubmitScore {
        /// Idempotency key.
        op_id: String,
        /// Board.
        board: String,
        /// Player.
        player: PlayerId,
        /// Score.
        score: i64,
        /// The room copy and tick that produced it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        origin: Option<OpOrigin>,
    },
    /// Request player data (answer: `FleetDown::PlayerData`).
    FetchPlayerData {
        /// Correlation id.
        request_id: u64,
        /// Player.
        player: PlayerId,
        /// Keys.
        keys: Vec<String>,
    },
}

/// Player service → game server.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum FleetDown {
    /// Registration accepted.
    Registered {
        /// Lease TTL.
        lease_ttl_ms: u64,
        /// Current bans.
        bans: Vec<Ban>,
        /// Accounts deleted a short while ago, whose join tickets may still read as good: refuse them and remove them
        /// from the rooms. A server that was not connected when one was deleted learns of it here; one that was cut off
        /// for longer is sent a `Kick` when its heartbeat shows the seat.
        #[serde(default)]
        deleted: Vec<DeletedAccount>,
    },
    /// Pre-create a room (optional; tickets also carry the spec).
    PrepareRoom {
        /// Spec.
        spec: RoomSpec,
    },
    /// Close a room.
    CloseRoom {
        /// Room.
        room_id: RoomId,
        /// Reason.
        reason: String,
    },
    /// This server's copy of a room is stale: the room was restored on another server while
    /// this server's lease had lapsed (a fleet-link partition). Close it without touching the
    /// stored checkpoint (it belongs to the live copy); its clients get
    /// `Disconnect(ServerShutdown)` and rejoin, which brings them to the live copy.
    RoomSuperseded {
        /// Room.
        room_id: RoomId,
    },
    /// The player service no longer knows this server (it was forgotten after its lease
    /// expired while the link stayed up): send `Register` again.
    Reregister,
    /// Kick a player wherever they are on this server.
    Kick {
        /// Player.
        player: PlayerId,
        /// Reason.
        reason: String,
        /// Set when the account was deleted: refuse the player (a join ticket made before the deletion still reads as
        /// good) until then, unix ms. An admin kick has none: it is no ban.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        refuse_until_ms: Option<i64>,
    },
    /// New ban.
    Ban(Ban),
    /// Lift a ban.
    Unban {
        /// Ban id.
        ban_id: u64,
    },
    /// Admin broadcast.
    Broadcast {
        /// Room (all rooms if `None`).
        room_id: Option<RoomId>,
        /// Text.
        text: String,
    },
    /// Answer to `FleetUp::RoomMoving`: the player service holds the room's rejoins now.
    RoomMovingAck {
        /// Room.
        room_id: RoomId,
    },
    /// Start draining.
    Drain,
    /// Outbox entry applied.
    Ack {
        /// Op id.
        op_id: String,
    },
    /// Answer to `FetchPlayerData`.
    PlayerData {
        /// Correlation id.
        request_id: u64,
        /// Player.
        player: PlayerId,
        /// Entries.
        entries: Vec<PlayerDataEntry>,
        /// The store could not be read: `entries` says nothing.
        #[serde(default)]
        failed: bool,
    },
}

impl FleetUp {
    /// Idempotency key of an outbox op (`None` for non-op messages).
    pub fn op_id(&self) -> Option<&str> {
        match self {
            FleetUp::MatchResult { op_id, .. }
            | FleetUp::PlayerDataWrite { op_id, .. }
            | FleetUp::SubmitScore { op_id, .. } => Some(op_id),
            _ => None,
        }
    }

    /// Where an outbox op was produced (`None` for non-op messages and ops from older servers).
    pub fn origin(&self) -> Option<OpOrigin> {
        match self {
            FleetUp::MatchResult { origin, .. }
            | FleetUp::PlayerDataWrite { origin, .. }
            | FleetUp::SubmitScore { origin, .. } => *origin,
            _ => None,
        }
    }

    /// Mutable idempotency key (outbox assigns missing ones).
    pub fn op_id_mut(&mut self) -> Option<&mut String> {
        match self {
            FleetUp::MatchResult { op_id, .. }
            | FleetUp::PlayerDataWrite { op_id, .. }
            | FleetUp::SubmitScore { op_id, .. } => Some(op_id),
            _ => None,
        }
    }

    /// Short name for logs / metrics.
    pub fn kind(&self) -> &'static str {
        match self {
            FleetUp::Register(_) => "register",
            FleetUp::Heartbeat(_) => "heartbeat",
            FleetUp::RoomOpened { .. } => "room_opened",
            FleetUp::RoomClosed { .. } => "room_closed",
            FleetUp::RoomMoving { .. } => "room_moving",
            FleetUp::Deregister { .. } => "deregister",
            FleetUp::PlayerJoined { .. } => "player_joined",
            FleetUp::PlayerLeft { .. } => "player_left",
            FleetUp::MatchResult { .. } => "match_result",
            FleetUp::PlayerDataWrite { .. } => "player_data_write",
            FleetUp::SubmitScore { .. } => "submit_score",
            FleetUp::FetchPlayerData { .. } => "fetch_player_data",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn messages_roundtrip_as_json() {
        let msgs = vec![
            FleetUp::Heartbeat(Heartbeat {
                seq: 3,
                players: 2,
                tick_p99_us: 900,
                draining: false,
                rooms: vec![RoomStatus {
                    room_id: RoomId(9),
                    mode: "duel".into(),
                    players: 2,
                    ..Default::default()
                }],
            }),
            FleetUp::PlayerDataWrite {
                op_id: "gs-1:9:1".into(),
                player: PlayerId(4),
                writes: vec![DataWrite {
                    key: "progress".into(),
                    value: serde_json::json!({"level": 3}),
                    expected_version: None,
                }],
                origin: Some(OpOrigin {
                    room_id: RoomId(9),
                    at: RoomTick { epoch: 2, tick: 77 },
                }),
            },
        ];
        for m in msgs {
            let text = serde_json::to_string(&m).unwrap();
            assert_eq!(serde_json::from_str::<FleetUp>(&text).unwrap(), m);
        }
        let mut m = FleetUp::SubmitScore {
            op_id: String::new(),
            board: "b".into(),
            player: PlayerId(1),
            score: 2,
            origin: None,
        };
        // Ops from servers that predate `origin` (no such field) still parse.
        let old = serde_json::to_string(&m).unwrap();
        assert!(!old.contains("origin"), "{old}");
        assert_eq!(serde_json::from_str::<FleetUp>(&old).unwrap().origin(), None);
        *m.op_id_mut().unwrap() = "x".into();
        assert_eq!(m.op_id(), Some("x"));
        assert_eq!(FleetUp::Heartbeat(Heartbeat::default()).op_id(), None);
    }
}
