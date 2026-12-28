//! Shared mesh vertex formats for geometry uploads and pipelines.
use bytemuck::{Pod, Zeroable};

/// Interleaved vertex stored in the arena (36 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    /// sRGB-encoded RGBA8 vertex color (decoded to linear in the vertex shader).
    pub color: [u8; 4],
}

pub const VERTEX_SIZE: u64 = std::mem::size_of::<Vertex>() as u64;
pub const INDEX_SIZE: u64 = 4;

/// Extension vertex (vertex buffer slot 2, 16 bytes): the tangent and second UV set of the
/// arena vertex with the same index. The stream is allocated in lockstep with the arena's
/// vertex buffer (same element indices), so draws address it with the same `base_vertex`
/// (indirect args apply it to every per-vertex buffer).
///
/// Markers: `tangent.w = ±1` (±32767) means the mesh has extension data; `0` (never written,
/// or cleared) means none — the shader then samples the second UV set's maps with UV0 and
/// derives the tangent frame per pixel. A mesh with a second UV set but no tangents stores the
/// tangent `(0, 0, 0, 1)`; one with tangents but no second UV set stores UV0 as UV1.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct ExtVertex {
    /// `Snorm16x4`: unit tangent xyz, bitangent sign w (or the markers above).
    pub tangent: [i16; 4],
    /// `Float32x2`: second UV set.
    pub uv1: [f32; 2],
}

pub const EXT_VERTEX_SIZE: u64 = std::mem::size_of::<ExtVertex>() as u64;

/// Vertex attributes of the extension stream: tangent at `first`, UV1 at `first + 1`.
pub fn ext_attributes(first: u32) -> [wgpu::VertexAttribute; 2] {
    [
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Snorm16x4,
            offset: 0,
            shader_location: first,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x2,
            offset: 8,
            shader_location: first + 1,
        },
    ]
}

pub const VERTEX_ATTRIBUTES: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
    0 => Float32x3,
    1 => Float32x3,
    2 => Float32x2,
    3 => Unorm8x4,
];
