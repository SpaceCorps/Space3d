//! Assemble WGSL from the material textures, instance layout, extension stream and custom hooks.

use crate::instance::InstanceLayout;
use crate::output::OUTPUT_WGSL;
use crate::pipeline::instance::{instance_locations, instance_wgsl};
use crate::pipeline::{KIND_COLOR_LAYERED, KIND_DATA_LAYERED, VIEW_STRUCTS};
use crate::shader::{CustomShader, hooks_wgsl};

pub(super) const FORWARD_TEMPLATE: &str = include_str!("../../shaders/forward.wgsl");

/// Material texture bindings of a texture-kind combination and their sampling functions:
/// `sample_base` (legacy name) and `s3d_sample_{normal,mr,occlusion,emissive}`. The color maps
/// (base color, emissive) are arrays with `color_layered`, the data maps (normal,
/// metallic-roughness, occlusion) with `data_layered`; every map of an array kind samples the
/// per-instance layer.
pub(in crate::pipeline) fn texture_wgsl(color_layered: bool, data_layered: bool) -> String {
    let decl = |binding: u32, name: &str, layered: bool| {
        let ty = if layered {
            "texture_2d_array<f32>"
        } else {
            "texture_2d<f32>"
        };
        format!("@group(1) @binding({binding}) var {name}: {ty};\n")
    };
    // Single-layer textures: the instance layer is irrelevant (an array lookup would clamp it to
    // layer 0 as well).
    let sample = |f: &str, tex: &str, sampler: &str, layered: bool| {
        let args = if layered { "uv, layer" } else { "uv" };
        format!(
            "fn {f}(uv: vec2<f32>, layer: i32) -> vec4<f32> {{\n    \
             return textureSample({tex}, {sampler}, {args});\n}}\n"
        )
    };
    let mut s = decl(1, "base_tex", color_layered);
    for (binding, name, layered) in [
        (3, "s3d_normal", data_layered),
        (5, "s3d_mr", data_layered),
        (7, "s3d_occlusion", data_layered),
        (9, "s3d_emissive", color_layered),
    ] {
        s += &decl(binding, &format!("{name}_tex"), layered);
        s += &format!("@group(1) @binding({}) var {name}_sampler: sampler;\n", binding + 1);
    }
    s += "\n";
    s += &sample("sample_base", "base_tex", "base_sampler", color_layered);
    for (f, name, layered) in [
        ("s3d_sample_normal", "s3d_normal", data_layered),
        ("s3d_sample_mr", "s3d_mr", data_layered),
        ("s3d_sample_occlusion", "s3d_occlusion", data_layered),
        ("s3d_sample_emissive", "s3d_emissive", color_layered),
    ] {
        s += &sample(f, &format!("{name}_tex"), &format!("{name}_sampler"), layered);
    }
    // Explicit gradients allow early exit at different intersection depths per pixel.
    let coords = if data_layered { "uv, layer" } else { "uv" };
    s += &format!(
        "fn s3d_height(uv: vec2<f32>, layer: i32, dx: vec2<f32>, dy: vec2<f32>) -> f32 {{\n    \
         return textureSampleGrad(s3d_normal_tex, s3d_normal_sampler, {coords}, dx, dy).a;\n}}\n"
    );
    s
}

/// First shader location of the extension stream after `layout`'s instance attributes.
pub(super) fn ext_location(layout: &InstanceLayout) -> u32 {
    4 + instance_locations(layout)
}

/// The extension-stream parts of the forward shader: `VertexInput` fields, `VsOut` fields and
/// the accessors (`s3d_vertex_ext`, `s3d_frag_tangent`, `s3d_frag_uv1`, and for custom shaders
/// `s3d_vertex_tangent` / `s3d_vertex_uv1`). Without the stream the accessors return the "no
/// extension data" values.
fn ext_wgsl(layout: &InstanceLayout, ext: bool) -> (String, &'static str, &'static str) {
    if !ext {
        let accessors = "fn s3d_vertex_tangent(v: VertexInput) -> vec4<f32> {\n    return vec4<f32>(0.0);\n}\n\n\
             fn s3d_vertex_uv1(v: VertexInput) -> vec2<f32> {\n    return v.uv;\n}\n\n\
             fn s3d_vertex_ext(v: VertexInput, out: VsOut, model: mat3x3<f32>, mirrored: bool) -> VsOut {\n    \
             return out;\n}\n\n\
             fn s3d_frag_tangent(in: VsOut) -> vec4<f32> {\n    return vec4<f32>(0.0);\n}\n\n\
             fn s3d_frag_uv1(in: VsOut) -> vec2<f32> {\n    return in.uv;\n}\n";
        return (String::new(), "", accessors);
    }
    let at = ext_location(layout);
    let vertex = format!(
        "    @location({at}) s3d_tangent: vec4<f32>,\n    @location({}) s3d_uv1: vec2<f32>,",
        at + 1
    );
    let varyings = "    @location(6) s3d_tangent: vec4<f32>,\n    @location(7) s3d_uv1: vec2<f32>,";
    let accessors = "fn s3d_vertex_tangent(v: VertexInput) -> vec4<f32> {\n    return v.s3d_tangent;\n}\n\n\
         fn s3d_vertex_uv1(v: VertexInput) -> vec2<f32> {\n    \
         return select(v.uv, v.s3d_uv1, abs(v.s3d_tangent.w) > 0.5);\n}\n\n\
         // Tangent to world space (model 3x3; mirrored transforms flip the bitangent sign), and the\n\
         // transformed second UV set.\n\
         fn s3d_vertex_ext(v: VertexInput, out: VsOut, model: mat3x3<f32>, mirrored: bool) -> VsOut {\n    \
         var o = out;\n    \
         let t = model * v.s3d_tangent.xyz;\n    \
         let len2 = dot(t, t);\n    \
         let world = select(vec3<f32>(0.0), t * inverseSqrt(max(len2, 1e-30)), len2 > 1e-30);\n    \
         o.s3d_tangent = vec4<f32>(world, v.s3d_tangent.w * select(1.0, -1.0, mirrored));\n    \
         o.s3d_uv1 = select(s3d_uv_transform(v.s3d_uv1), v.s3d_uv1, material.uv_row1.w > 0.0);\n    \
         return o;\n}\n\n\
         fn s3d_frag_tangent(in: VsOut) -> vec4<f32> {\n    return in.s3d_tangent;\n}\n\n\
         fn s3d_frag_uv1(in: VsOut) -> vec2<f32> {\n    return in.s3d_uv1;\n}\n";
    (vertex, varyings, accessors)
}

/// Full forward shader source for an instance layout, texture kinds (`PipelineKey::kinds`), the
/// extension vertex stream and a custom shader. The output encoding and the other pipeline
/// overrides are not part of the source (see `PipelineKey::constants`).
pub fn forward_shader(layout: &InstanceLayout, kinds: u8, ext: bool, custom: Option<&CustomShader>) -> String {
    let mut varyings = String::new();
    if custom.is_some() {
        varyings += "    @location(5) custom: vec4<f32>,";
    }
    let (ext_vertex, ext_varyings, ext_accessors) = ext_wgsl(layout, ext);
    if !ext_varyings.is_empty() {
        if !varyings.is_empty() {
            varyings += "\n";
        }
        varyings += ext_varyings;
    }
    let color_layered = kinds & KIND_COLOR_LAYERED != 0;
    let data_layered = kinds & KIND_DATA_LAYERED != 0;
    let consts = format!(
        "const S3D_COLOR_LAYERED: bool = {color_layered};\n\
         const S3D_DATA_LAYERED: bool = {data_layered};\n\
         const S3D_EXT: bool = {ext};"
    );
    // The user's code is spliced in last, so markers inside it are left alone. `//#EXT_VERTEX`
    // goes before `//#EXT` (its prefix).
    FORWARD_TEMPLATE
        .replace("//#CONSTS", &consts)
        .replace("//#VIEW", VIEW_STRUCTS)
        .replace("//#CLIP", crate::pipeline::CLIP_WGSL)
        .replace("//#OUTPUT", OUTPUT_WGSL)
        .replace("//#TEXTURE", &texture_wgsl(color_layered, data_layered))
        .replace("//#EXT_VERTEX", &ext_vertex)
        .replace("//#EXT", ext_accessors)
        .replace("//#INSTANCE", &instance_wgsl(layout))
        .replace("//#VARYINGS", &varyings)
        .replace("//#HOOKS", &hooks_wgsl(custom))
}
