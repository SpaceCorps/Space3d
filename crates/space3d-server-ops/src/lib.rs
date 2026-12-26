//! Native server operations shared by the player service and game servers.
//!
//! The lifecycle plugin drives drain and shutdown using the supplied clock.
//! Health probes and metrics can also be used without creating a game server.
#![cfg(not(target_arch = "wasm32"))]
#![warn(missing_docs)]

pub mod clock;
pub mod health;
pub mod lifecycle;
pub mod metrics;
