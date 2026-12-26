//! The server of a multiplayer game written in C#: the engine's dedicated server (`space3d-server`) with the game's
//! C# rooms inside. `dotnet/src/Space3d.Server` loads the game's dll and this library, gives it the functions of
//! [`abi::Callbacks`] and calls [`abi::s3ds_run`].
//!
//! A room of the engine is one `App` on a shard thread; its C# room object is made with it and lives as long. The
//! movement functions run inside the engine's simulation, and the room is told what happened (who joined, what they
//! sent, a tick) right after it, so what C# changes goes out with the same snapshot. During each call C# has a
//! pointer to the room's world ([`room::RoomCtx`]) for the `s3ds_*` functions.
//!
//! An error in C# never crosses into Rust: the callback returns its text, the room panics with it here, and the engine
//! rebuilds the room. That needs a build with `panic = "unwind"`: `--profile server`, or a dev build.
//!
//! What clients send is checked against the protocol before C# sees it; a wrong message ends the client's connection.
#![cfg(not(target_arch = "wasm32"))]

pub mod abi;
mod data;
mod deploy;
mod game;
mod room;
mod run;

pub use deploy::check_deployment;
pub use game::CsGame;
pub use run::DEFAULTS;
