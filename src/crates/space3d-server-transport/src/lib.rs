//! Game server admission, game callbacks and WebSocket links.
//! The dedicated server dispatches admitted links to its room workers.
#![cfg(not(target_arch = "wasm32"))]
#![warn(missing_docs)]

use space3d_server_ops::clock;
use space3d_server_security::{config::ServerConfig, security};

pub mod game;

/// Connection admission and transport for a game server.
pub mod gs {
    pub mod gatekeeper;
    pub mod transport_ws;
}

#[cfg(test)]
mod test_util;
