//! Room status and results exchanged by game servers and player services.

use serde::{Deserialize, Serialize};
use space3d_replication::{MatchId, PlayerId, RoomId};

/// Room lifecycle phase (published in `RoomStatus`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoomPhase {
    /// Created, waiting for players.
    #[default]
    Waiting,
    /// Playing.
    Running,
    /// Match over / draining; no new joins.
    Ending,
    /// Closed (about to be removed).
    Closed,
    /// Panicked; being restored from its checkpoint.
    Crashed,
}

impl RoomPhase {
    /// Metric label.
    pub fn label(self) -> &'static str {
        match self {
            RoomPhase::Waiting => "waiting",
            RoomPhase::Running => "running",
            RoomPhase::Ending => "ending",
            RoomPhase::Closed => "closed",
            RoomPhase::Crashed => "crashed",
        }
    }
}

/// Room summary, published at 1 Hz (admin API, fleet heartbeat, metrics).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RoomStatus {
    /// Room.
    pub room_id: RoomId,
    /// Mode.
    pub mode: String,
    /// Phase.
    pub phase: RoomPhase,
    /// Connected players (syncing + connected).
    pub players: u16,
    /// Capacity.
    pub max_players: u16,
    /// Accepting joins.
    pub joinable: bool,
    /// Current tick.
    pub tick: u32,
    /// Tick time p99 over the last second (µs).
    pub tick_p99_us: u32,
    /// Downstream bytes/s.
    pub bytes_out_per_sec: u64,
    /// Created (unix ms).
    pub created_ms: i64,
    /// Slots whose link dropped (resumable).
    #[serde(default)]
    pub disconnected: u16,
    /// Players holding a slot (presence for rejoin; never used as a metrics label).
    #[serde(default)]
    pub player_ids: Vec<PlayerId>,
    /// Persistent world room.
    #[serde(default)]
    pub persistent: bool,
    /// `RecoveryPolicy::Abandon`: if the hosting server is lost, the player service voids the
    /// room instead of restoring it (rejoin answers 404, players return to matchmaking).
    #[serde(default)]
    pub abandon_on_loss: bool,
    /// How this copy of the room started (fresh, or restored from which point). After a room
    /// moved to another server, the player service drops the outbox ops of the copy it left
    /// behind that were made after this point (`ps::fleet`).
    #[serde(default)]
    pub origin: RoomOrigin,
    /// The room moves to another server when its server drains (a persistent room with
    /// checkpoints enabled): once the server reports draining, the player service holds its
    /// players' rejoins until the room is stored, instead of sending them back to it.
    #[serde(default)]
    pub moves_on_drain: bool,
}

/// A point in a room's history: its epoch (bumped by every restore and crash rebuild), then
/// its tick. Ordered by epoch, then tick.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct RoomTick {
    /// Room epoch.
    pub epoch: u32,
    /// Tick.
    pub tick: u32,
}

/// How a room copy started (see [`RoomStatus::origin`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RoomOrigin {
    /// Not built yet (checkpoint lookup in flight).
    #[default]
    Unknown,
    /// Built without a checkpoint.
    Fresh,
    /// Restored from the checkpoint captured at this point.
    Restored(RoomTick),
}

/// One player's outcome.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlayerResult {
    /// Player.
    pub player: PlayerId,
    /// Team.
    pub team: Option<u16>,
    /// Score.
    pub score: i64,
    /// Placement (1 = winner).
    pub placement: Option<u16>,
    /// Game stats.
    pub stats: serde_json::Value,
}

/// Result of a match (→ outbox → player service: match history, leaderboards, Elo).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MatchResult {
    /// Match.
    pub match_id: MatchId,
    /// Room.
    pub room_id: RoomId,
    /// Mode.
    pub mode: String,
    /// Start (unix ms).
    pub started_ms: i64,
    /// End (unix ms).
    pub ended_ms: i64,
    /// Winning team, if any.
    pub winner_team: Option<u16>,
    /// Players.
    pub players: Vec<PlayerResult>,
    /// Leaderboard submissions `(board, player, score)`.
    pub scores: Vec<(String, PlayerId, i64)>,
    /// Extra data.
    pub data: serde_json::Value,
}
