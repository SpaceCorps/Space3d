//! Display output and overlays shared by windowed rendering and headless captures.
//! The frame driver owns the surface and schedules the passes. Public types are
//! re-exported by the renderer.

pub mod display;
pub mod overlay;
