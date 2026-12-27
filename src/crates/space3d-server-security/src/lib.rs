//! Server settings, security policy and the room specification carried by join tickets.
#![cfg(not(target_arch = "wasm32"))]
#![warn(missing_docs)]

pub mod config;
mod room_spec;
pub mod security;

pub use room_spec::RoomSpec;
