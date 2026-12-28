use serde::{Deserialize, Serialize};
use space3d_replication_protocol::{MatchId, PlayerId, RoomId};
use std::collections::BTreeMap;

/// What to build for a room. Carried inside join tickets (so a game server can create the room
/// lazily on the first valid ticket, with no RPC on the match-start path) and in
/// `FleetDown::PrepareRoom` (pre-warm). Keep `params` small: tickets are ≤ 1 KiB. A ticket that
/// the rosters of a large match would make longer carries the teams without their players.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoomSpec {
    /// Room id (allocated by the player service; random, never 0).
    pub room_id: RoomId,
    /// Game mode (`"duel"`, `"zone"`).
    pub mode: String,
    /// Map / level.
    pub map: String,
    /// Deterministic seed for the room.
    pub seed: u64,
    /// Capacity.
    pub max_players: u16,
    /// Competitive match id (results are keyed by it), if any.
    pub match_id: Option<MatchId>,
    /// Team rosters from matchmaking (empty for drop-in rooms).
    pub teams: Vec<Vec<PlayerId>>,
    /// Persistent world room: never closes when empty, checkpoints on every interval.
    pub persistent: bool,
    /// Free-form game parameters.
    pub params: BTreeMap<String, String>,
}

impl RoomSpec {
    /// Whether the room is a lobby's: it has teams, which list the players it is for, and no match. Its players are on
    /// no team, and nobody else is sent there.
    pub fn is_lobby(&self) -> bool {
        self.match_id.is_none() && !self.teams.is_empty()
    }
}
