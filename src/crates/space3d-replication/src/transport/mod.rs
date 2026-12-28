//! Connections between a client and a room.
//!
//! Implement [`ClientTransport`] and [`Connector`] for a custom client transport.
//! Use [`ws`] for a live WebSocket or [`memory`] for deterministic tests.
//! Each connection starts fresh. `NetClient` handles reconnection so a
//! WebSocket never replays buffered input before the resume handshake.

pub mod ws;

pub use space3d_replication_transport::transport::{
    ClientTransport, CloseCode, Connector, Lane, LinkEvent, LinkState, LinkTx, PeerInfo, TransportCaps, TransportError,
    TransportStats, conditioner, memory,
};
