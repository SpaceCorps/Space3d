use serde::{Deserialize, Serialize};

/// Capacity advertised by a game server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capacity {
    /// Room cap.
    pub max_rooms: u32,
    /// Player cap.
    pub max_players: u32,
}

/// `FleetUp::Register` payload.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ServerRegistration {
    /// Fleet bearer token (checked in constant time).
    pub token: String,
    /// Server id (tickets are bound to it).
    pub server_id: String,
    /// Region.
    pub region: String,
    /// Client-facing `/play` URL.
    pub public_url: String,
    /// Game id.
    pub game_id: String,
    /// Build string.
    pub build: String,
    /// Wire protocol version.
    pub protocol: u16,
    /// Schema hash of the game protocol (allocation only matches compatible servers).
    pub schema_hash: u64,
    /// Capacity.
    pub capacity: Capacity,
    /// Modes this server hosts (`GameDefinition::modes`); empty = any mode. Quick play and
    /// lobbies only create rooms of a mode on servers that list it.
    #[serde(default)]
    pub modes: Vec<String>,
}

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

#[cfg(test)]
mod tests;
