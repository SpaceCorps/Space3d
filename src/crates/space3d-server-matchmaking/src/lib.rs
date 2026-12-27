//! Player selection for custom lobbies and quick play.
//! The player service owns network requests, the clock and room allocation.
#![cfg(not(target_arch = "wasm32"))]
#![warn(missing_docs)]

mod build;
pub mod lobbies;
pub mod matchmaker;

pub use build::{Build, Capacity, ServerRegistration};
