//! Compiled pipelines kept on disk between runs.
//!
//! The driver compiles every pipeline from its shaders, 50 ms to several seconds for each. With
//! wgpu's `PIPELINE_CACHE` feature (Vulkan today) it takes them from a cache instead, in a few
//! milliseconds, and that cache can be written to a file and given to the next run.
//!
//! [`CacheFile::open`] reads the file of a device's graphics card and makes the one cache that
//! all pipelines of the device share. Whoever creates a pipeline asks for it with [`of`], which
//! needs nothing but the device:
//!
//! ```ignore
//! device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
//!     cache: space3d_pipeline_cache::of(device).as_ref(),
//!     ..
//! })
//! ```
//!
//! Drivers trust what they are given, and a damaged file can take one down. So a file is only
//! handed on when it is, byte for byte, what this engine wrote for this card and this driver
//! ([`file`]). Everything else counts as no file.

pub mod file;

#[cfg(not(target_arch = "wasm32"))]
mod cache;
#[cfg(target_arch = "wasm32")]
#[path = "web.rs"]
mod cache;

pub use cache::{CacheFile, of};
