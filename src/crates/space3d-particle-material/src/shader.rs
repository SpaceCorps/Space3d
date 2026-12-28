//! Shader variants selected by the render pass and the layer texture.
use space3d_render_pipeline::{
    VIEW_WGSL,
    output::{OUTPUT_WGSL, OutputEncoding},
};
use space3d_render_resources::node::{DISTORTION_WGSL, DepthAccess, scene_wgsl_for};

const COMMON_WGSL: &str = include_str!("shaders/particles.wgsl");
const SPRITE_WGSL: &str = include_str!("shaders/sprite.wgsl");
const STRIP_WGSL: &str = include_str!("shaders/strip.wgsl");
const DISTORTION_SPRITE_WGSL: &str = include_str!("shaders/distortion.wgsl");

/// What a pipeline draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DrawKind {
    /// Sprite billboards (`sprite.wgsl`).
    Sprite,
    /// Ribbons and beams (`strip.wgsl`).
    Strip,
    /// Distortion sprites (`sprite.wgsl`'s vertex stage, `distortion.wgsl`) into the post
    /// distortion buffer.
    Distortion,
}

/// The texture binding of a pipeline (group 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TexVariant {
    /// No texture (three bind groups).
    None,
    /// A single-layer texture (`texture_2d`).
    D2,
    /// A texture array of 2 or more layers (`texture_2d_array`; flipbook frames).
    Array,
}

/// The texture declarations of a variant: `s3dp_tex(uv, layer, ddx, ddy)`.
fn texture_wgsl(tex: TexVariant) -> &'static str {
    match tex {
        TexVariant::None => {
            "const S3DP_TEXTURED: bool = false;\n\
             fn s3dp_tex(uv: vec2<f32>, layer: f32, gx: vec2<f32>, gy: vec2<f32>) -> vec4<f32> {\n    return vec4<f32>(1.0);\n}\n"
        }
        TexVariant::D2 => {
            "const S3DP_TEXTURED: bool = true;\n@group(3) @binding(0) var s3dp_tex_t: texture_2d<f32>;\n@group(3) @binding(1) var s3dp_tex_s: sampler;\n\
             fn s3dp_tex(uv: vec2<f32>, layer: f32, gx: vec2<f32>, gy: vec2<f32>) -> vec4<f32> {\n    \
             return textureSampleGrad(s3dp_tex_t, s3dp_tex_s, uv, gx, gy);\n}\n"
        }
        TexVariant::Array => {
            "const S3DP_TEXTURED: bool = true;\n@group(3) @binding(0) var s3dp_tex_t: texture_2d_array<f32>;\n@group(3) @binding(1) var s3dp_tex_s: sampler;\n\
             fn s3dp_tex(uv: vec2<f32>, layer: f32, gx: vec2<f32>, gy: vec2<f32>) -> vec4<f32> {\n    \
             let l = clamp(i32(layer), 0, i32(textureNumLayers(s3dp_tex_t)) - 1);\n    \
             return textureSampleGrad(s3dp_tex_t, s3dp_tex_s, uv, l, gx, gy);\n}\n"
        }
    }
}

/// The particle shader for a pass signature, a draw kind and a texture variant.
pub(super) fn shader_for(output: OutputEncoding, access: DepthAccess, kind: DrawKind, tex: TexVariant) -> String {
    let body = match kind {
        DrawKind::Sprite => SPRITE_WGSL.to_string(),
        DrawKind::Strip => STRIP_WGSL.to_string(),
        DrawKind::Distortion => format!("{DISTORTION_WGSL}\n{SPRITE_WGSL}\n{DISTORTION_SPRITE_WGSL}"),
    };
    format!(
        "const S3DP_OUTPUT: u32 = {}u;\nconst S3DP_MANUAL_DEPTH: bool = {};\n{VIEW_WGSL}\n{}\n{OUTPUT_WGSL}\n{}\n{COMMON_WGSL}\n{body}",
        output.id(),
        access == DepthAccess::SampledOnly,
        scene_wgsl_for(access),
        texture_wgsl(tex),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use naga::back::glsl;

    /// The sprite and strip shaders validate for every depth access, output encoding and
    /// texture variant, and translate to GLSL ES 3.00 (WebGL2) for both stages, the way wgpu's GL
    /// backend does.
    #[test]
    fn shaders_validate_and_translate_to_webgl2() {
        let options = glsl::Options {
            version: glsl::Version::Embedded {
                version: 300,
                is_webgl: true,
            },
            writer_flags: glsl::WriterFlags::ADJUST_COORDINATE_SPACE | glsl::WriterFlags::FORCE_POINT_SIZE,
            binding_map: Default::default(),
            zero_initialize_workgroup_memory: true,
        };
        for access in [
            DepthAccess::None,
            DepthAccess::ReadOnlyAttached,
            DepthAccess::SampledOnly,
        ] {
            for (output, kind, tex) in [
                (OutputEncoding::Linear, DrawKind::Sprite, TexVariant::None),
                (OutputEncoding::ManualSrgb, DrawKind::Sprite, TexVariant::D2),
                (OutputEncoding::Tonemapped, DrawKind::Sprite, TexVariant::Array),
                (OutputEncoding::Linear, DrawKind::Strip, TexVariant::Array),
                (OutputEncoding::ManualSrgb, DrawKind::Strip, TexVariant::None),
                (OutputEncoding::Tonemapped, DrawKind::Strip, TexVariant::D2),
                (OutputEncoding::Linear, DrawKind::Distortion, TexVariant::None),
                (OutputEncoding::Linear, DrawKind::Distortion, TexVariant::D2),
                (OutputEncoding::Linear, DrawKind::Distortion, TexVariant::Array),
            ] {
                let src = shader_for(output, access, kind, tex);
                let module =
                    naga::front::wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
                let info = naga::valid::Validator::new(
                    naga::valid::ValidationFlags::all(),
                    naga::valid::Capabilities::empty(),
                )
                .validate(&module)
                .unwrap_or_else(|e| panic!("{access:?} {output:?} {kind:?} {tex:?}: {e:?}"));
                let entries = match kind {
                    DrawKind::Sprite => ["vs_sprite", "fs_sprite"],
                    DrawKind::Strip => ["vs_strip", "fs_strip"],
                    DrawKind::Distortion => ["vs_distortion", "fs_distortion"],
                };
                for (stage, entry) in [
                    (naga::ShaderStage::Vertex, entries[0]),
                    (naga::ShaderStage::Fragment, entries[1]),
                ] {
                    let pipeline = glsl::PipelineOptions {
                        shader_stage: stage,
                        entry_point: entry.to_string(),
                        multiview: None,
                    };
                    let mut out = String::new();
                    glsl::Writer::new(&mut out, &module, &info, &options, &pipeline, Default::default())
                        .and_then(|mut w| w.write().map(drop))
                        .unwrap_or_else(|e| panic!("{access:?} {output:?} {stage:?}: {e}"));
                    // No storage buffers in any stage (WebGL2), and the vertex shader fetches
                    // curves through `textureLod`.
                    assert!(!out.contains("buffer "), "{stage:?} uses a storage buffer");
                    if stage == naga::ShaderStage::Vertex {
                        assert!(out.contains("textureLod"), "LUT fetch");
                    }
                }
            }
        }
    }
}
