//! The fleet registry selects rooms and tracks leases. The server owns the transport and clock.
#![cfg(not(target_arch = "wasm32"))]
#![warn(missing_docs)]

pub mod messages;
pub mod registry;
pub mod rooms;
