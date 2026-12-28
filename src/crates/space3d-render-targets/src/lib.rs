//! Internal renderer support for choosing and allocating frame targets.
//!
//! [`plan::FramePlan`] groups active cameras and computes their pixel rectangles
//! before any GPU work. [`TargetTextures`] retains the matching attachments
//! across frames and [`pass`] selects the depth and color modes for each pass.

pub mod nodes;
pub mod pass;
pub mod plan;
pub mod scene_inputs;
mod textures;

pub use textures::{Feedback, GroupTextures, TargetTextures};

#[cfg(test)]
mod tests;
