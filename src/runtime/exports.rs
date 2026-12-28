//! Rust extension API for the same binary as the stable C exports.
//! All native extensions are built with the exact compiler in manifest.json.

pub use native::sdk::DLSS_COMPILED;
#[cfg(all(target_arch = "x86_64", any(target_os = "windows", target_os = "linux")))]
pub use native::sdk::ash;
pub use native::sdk::engine::*;
pub use native::sdk::{
    bytemuck, egui, engine, geometry, pipeline, postcard, replication, reqwest, serde, serde_json, server, tracing,
    tracing_log, tracing_subscriber,
};
pub use native::{s3d_abi_version, s3d_hash};
