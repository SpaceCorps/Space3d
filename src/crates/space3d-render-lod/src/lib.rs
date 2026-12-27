#![warn(missing_docs)]
//! Runtime mesh level selection for the Space3d renderer.
//! The frame driver supplies the primary target height before extracting the scene.

mod lod;

pub use lod::{LodSettings, MAX_LOD_LEVELS, MeshLod, select_lods};
