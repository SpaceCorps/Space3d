//! Mesh upload and instance storage used by the renderer.

use space3d_gpu::{dirty, gpu};
use space3d_render_data::{components, handles, material};
use space3d_render_math::culling;
pub mod arena;
pub mod instance;
