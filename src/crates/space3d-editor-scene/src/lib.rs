#![warn(missing_docs)]
//! Scene editing and undo history shared by the standalone editor and its host bridge.
//! These operations work directly on an ECS world without creating an editor window.

pub mod components;
pub mod history;
pub mod scene_ops;
