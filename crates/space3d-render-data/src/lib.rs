//! Shared scene data and shader contracts. No device or renderer initialization.

pub mod components;
pub mod handles;
pub mod lighting;
pub mod material;
pub mod shader;
pub mod texture;
pub mod vertex;

/// Fullscreen triangle vertex shader shared by bake and draw passes.
pub const FULLSCREEN_WGSL: &str = include_str!("shaders/common/fullscreen.wgsl");
