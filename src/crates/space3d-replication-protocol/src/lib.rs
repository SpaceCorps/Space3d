//! Shared packet formats for Space3d clients and servers.
//!
//! The protocol determines the delivery lane of each channel. Both the in-memory
//! network and the WebSocket adapter use the same [`Lane`] and link identifiers.
#![warn(missing_docs)]

pub mod ids;
pub mod protocol;
pub mod wire;

pub use ids::{LinkId, MatchId, NetClientId, NetId, PlayerId, RoomId, Tick};

/// Delivery lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Lane {
    /// Reliable, ordered.
    Reliable,
    /// Unreliable, sequenced (stale packets are dropped by the receiver).
    Unreliable,
}
