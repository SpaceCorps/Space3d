//! Layouts and shaders exercised both offline and on a real device.
use crate::instance::{InstanceAttribute, InstanceLayout, InstanceSemantic};
use wgpu::VertexFormat as F;
/// Atlas + texture layer + custom data: every semantic the built-in layouts leave out.
pub const ATLAS: &InstanceLayout = &InstanceLayout {
    name: "Atlas",
    stride: 64,
    attributes: &[
        InstanceAttribute::new(InstanceSemantic::Translation, F::Float32x3, 0),
        InstanceAttribute::new(InstanceSemantic::UniformScale, F::Float32, 12),
        InstanceAttribute::new(InstanceSemantic::UvRect, F::Float32x4, 16),
        InstanceAttribute::new(InstanceSemantic::Custom(0), F::Float32x4, 32),
        InstanceAttribute::new(InstanceSemantic::TextureLayer, F::Uint32, 48),
        InstanceAttribute::new(InstanceSemantic::Custom(7), F::Uint32x2, 52),
        InstanceAttribute::new(InstanceSemantic::Scale, F::Float16x2, 60),
    ],
};

/// f16 position with a separate f16 uniform scale in the upper half of a word.
pub const HALF_SPLIT: &InstanceLayout = &InstanceLayout {
    name: "HalfSplit",
    stride: 16,
    attributes: &[
        InstanceAttribute::new(InstanceSemantic::Translation, F::Float16x4, 0),
        InstanceAttribute::new(InstanceSemantic::UniformScale, F::Float16, 6),
        InstanceAttribute::new(InstanceSemantic::Rotation, F::Snorm16x4, 8),
    ],
};

/// 11 instance locations (a matrix, a color, custom data…): no room for the extension
/// stream.
pub const WIDE: &InstanceLayout = &InstanceLayout {
    name: "Wide",
    stride: 136,
    attributes: &[
        InstanceAttribute::new(InstanceSemantic::ModelMatrix, F::Float32x4, 0),
        InstanceAttribute::new(InstanceSemantic::Color, F::Float32x4, 64),
        InstanceAttribute::new(InstanceSemantic::UvRect, F::Float32x4, 80),
        InstanceAttribute::new(InstanceSemantic::TextureLayer, F::Uint32, 96),
        InstanceAttribute::new(InstanceSemantic::Custom(0), F::Float32x4, 100),
        InstanceAttribute::new(InstanceSemantic::Custom(1), F::Float32x2, 116),
        InstanceAttribute::new(InstanceSemantic::Custom(2), F::Float32, 124),
        InstanceAttribute::new(InstanceSemantic::Custom(3), F::Float32x2, 128),
    ],
};

/// Custom shaders reading the material-map helpers and the extension accessors.
pub const FIXTURES: [&str; 2] = [
    "fn vertex_hook(v: VertexInput, inst: InstanceInput, out: VsOut) -> VsOut {
             var o = out;
             o.custom = s3d_vertex_tangent(v) + vec4<f32>(s3d_vertex_uv1(v), 0.0, 0.0);
             return o;
         }
         fn fragment_hook(in: VsOut, c: vec4<f32>) -> vec4<f32> {
             let n = s3d_sample_normal(in.uv, in.layer) + s3d_sample_mr(in.uv, in.layer);
             let e = s3d_sample_emissive(in.uv, in.layer) * s3d_sample_occlusion(in.uv, in.layer);
             return c * n * e + in.custom * material.maps.x + vec4<f32>(f32(material.flags.x));
         }",
    "fn fragment_hook(in: VsOut, c: vec4<f32>) -> vec4<f32> {
             let uv = s3d_frag_uv1(in) + material.uv_row0.xy;
             return vec4<f32>(c.rgb * s3d_sample_emissive(uv, in.layer).rgb, c.a) * s3d_frag_tangent(in).w;
         }",
];
