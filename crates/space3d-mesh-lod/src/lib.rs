//! Mesh attributes and progressive edge-collapse simplification.

mod collapse;
pub use collapse::{EdgeCollapse, simplify_edges, simplify_edges_steps};

/// Per-vertex data beyond `MeshData` (which stays frozen), for
/// `space3d_render::RenderAssets::add_mesh_with`.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct MeshExtras {
    /// MikkTSpace tangents `[x, y, z, w]` (w = ±1 bitangent sign); empty = per-pixel tangents.
    pub tangents: Vec<[f32; 4]>,
    /// Second UV set (glTF `TEXCOORD_1`); empty = none.
    pub uvs1: Vec<[f32; 2]>,
}

impl MeshExtras {
    /// No extras.
    pub fn new() -> Self {
        Self::default()
    }
    /// With tangents.
    pub fn with_tangents(mut self, t: Vec<[f32; 4]>) -> Self {
        self.tangents = t;
        self
    }
    /// With a second UV set.
    pub fn with_uvs1(mut self, uv: Vec<[f32; 2]>) -> Self {
        self.uvs1 = uv;
        self
    }
}
