//! Shared packet formats for Space3d clients and servers.
//!
//! The protocol determines the delivery lane of each channel. Both the in-memory
//! network and the WebSocket adapter use the same [`Lane`] and link identifiers.
//!
//! ```
//! use space3d_replication_protocol::{Lane, Tick};
//! use space3d_replication_protocol::protocol::{ChannelId, DataWriter, Packet, WireLimits, decode_packet};
//!
//! let mut writer = DataWriter::new(None, None, Tick(42));
//! writer.block_bytes(ChannelId::MsgReliable, &[1, 7]);
//! let bytes = writer.finish();
//! // Reliable data, tick 42, reliable message channel, length, payload.
//! assert_eq!(bytes, [0x0c, 42, 4, 2, 1, 7]);
//! let Packet::Data(data) = decode_packet(&bytes, &WireLimits::default()).unwrap() else {
//!     panic!("expected a data packet");
//! };
//! assert_eq!(data.blocks[0].channel.lane(), Lane::Reliable);
//! assert_eq!(data.header.tick, Tick(42));
//! ```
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
