//! Space3d transport contracts and deterministic network simulation.
//!
//! Drive [`transport::memory::MemoryNetwork`] with a [`time::ManualClock`] to test
//! packet delivery and tick pacing without opening sockets or starting an engine.
#![warn(missing_docs)]

pub mod time;
pub mod transport;
