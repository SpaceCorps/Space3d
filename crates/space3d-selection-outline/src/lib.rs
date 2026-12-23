//! A line around meshes, for editors: strong around what is selected, fainter around what hangs
//! under it, and light around what is under the pointer.
//!
//! The meshes are drawn into a mask, and a line is drawn along the outside of what that covers. So
//! the line follows the shape of anything, is as wide everywhere, and shows through what is in front.
//! It costs nothing while nothing is outlined, and runs on WebGL2 too.
//!
//! ```no_run
//! # use space3d_core::{App, glam::Mat4};
//! # use space3d_selection_outline::*;
//! # let (mut app, mesh) = (App::new(), space3d_render::MeshHandle::NONE);
//! let outline = Outline::add_to(&mut app);
//! // Every frame:
//! let meshes = [Outlined { mesh, to_clip: Mat4::IDENTITY, mark: Mark::Selected }];
//! outline.show(app.resources.expect(), meshes);
//! ```
#![warn(missing_docs)]

mod gpu;

use gpu::{Drawing, Instance};
use space3d_core::App;
use space3d_core::glam::Mat4;
use space3d_render::{MeshHandle, RenderAssets, RenderOverlays, mesh_ref};
use std::sync::{Arc, Mutex, PoisonError};

/// Why a mesh is outlined. Where lines meet the first of these is on top.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mark {
    /// It is selected.
    Selected,
    /// It hangs under something selected.
    Child,
    /// The pointer is over it.
    Hovered,
}

/// A mesh to outline.
#[derive(Clone, Copy, Debug)]
pub struct Outlined {
    /// The mesh.
    pub mesh: MeshHandle,
    /// From the mesh's own space to the camera's clip space.
    pub to_clip: Mat4,
    /// Why.
    pub mark: Mark,
}

/// How the lines look.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// Width in points.
    pub width: f32,
    /// sRGB, not premultiplied.
    pub selected: [f32; 4],
    /// The same for what hangs under something selected.
    pub child: [f32; 4],
    /// The same for what is under the pointer.
    pub hovered: [f32; 4],
}

impl Default for Look {
    fn default() -> Self {
        Self {
            width: 2.0,
            selected: [1.0, 0.55, 0.12, 1.0],
            child: [1.0, 0.55, 0.12, 0.45],
            hovered: [0.80, 0.88, 1.0, 0.75],
        }
    }
}

/// The name in [`RenderOverlays`].
pub const OVERLAY_NAME: &str = "space3d_selection_outline";
/// Under the user interface.
const PRIORITY: i32 = 100;

/// Outlines what it is told to. Clones are the same outline.
#[derive(Clone)]
pub struct Outline(Arc<Mutex<Drawing>>);

impl std::fmt::Debug for Outline {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Outline").finish_non_exhaustive()
    }
}

impl Outline {
    /// Add it to an app that draws.
    pub fn add_to(app: &mut App) -> Self {
        let overlays = app.resources.init::<RenderOverlays>();
        Self(overlays.insert(OVERLAY_NAME, PRIORITY, Drawing::default()))
    }

    /// Outline these from now on, and nothing else. Call it every frame while there are any: the
    /// meshes move, and so does the camera. A mesh that is not on the GPU yet is left out.
    pub fn show(&self, assets: &RenderAssets, meshes: impl IntoIterator<Item = Outlined>) {
        let mut drawing = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        drawing.instances.clear();
        drawing.meshes.clear();
        for one in meshes {
            if one.to_clip.is_finite()
                && let Some(mesh) = mesh_ref(assets, one.mesh)
                && mesh.index_count > 0
            {
                drawing.instances.push(Instance::new(one.to_clip, one.mark));
                drawing.meshes.push(mesh);
            }
        }
    }

    /// How many meshes are outlined.
    pub fn len(&self) -> usize {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).meshes.len()
    }

    /// Whether nothing is outlined.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Change how the lines look.
    pub fn set_look(&self, look: Look) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).look = look;
    }
}
