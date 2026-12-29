//! Forward shader composition (`forward.wgsl` + instance layout + texture kind + custom
//! hooks), the material uniform and bind group layouts, forward pipelines, and custom-shader
//! validation.

mod build;
mod compose;
#[cfg(test)]
mod tests;
mod validation;

pub use compose::forward_shader;
pub(super) use compose::texture_wgsl;
#[cfg(test)]
pub(super) use validation::gles3_missing_builtin;
#[cfg(feature = "test-support")]
pub use validation::gles3_translation_error;
pub(super) use validation::validate_custom_wgsl;

use super::{
    KIND_COLOR_LAYERED, KIND_DATA_LAYERED, PipelineKey, output_constants, sampled_view_dimension, texture_entry,
    uniform_entry,
};
use crate::material::{BlendMode, CLASS_EXT};
use bytemuck::{Pod, Zeroable};

/// Matches `MaterialParams` in forward.wgsl. The first three members are the legacy layout
/// (custom shaders read them).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct GpuMaterial {
    pub base_color: [f32; 4],
    /// rgb: emissive factor; w: unlit flag.
    pub emissive: [f32; 4],
    /// x: metallic, y: roughness, z: has a base color texture, w: coat weight.
    pub params: [f32; 4],
    /// x: normal scale, y: occlusion strength, z: alpha cutoff, w: coat roughness.
    pub maps: [f32; 4],
    /// x: `FLAG_*` bits, y: maps sampled with the second UV set (`MapMask` bits), z: vertex coat mask.
    pub flags: [u32; 4],
    /// XYZ rows of the UV transform (`TextureTransform::matrix`). W holds relief depth and lightmap gain.
    pub uv_row0: [f32; 4],
    pub uv_row1: [f32; 4],
}

/// The overrides of a forward pipeline that differ from their defaults: the output encoding
/// (`S3D_OUTPUT`, `MANUAL_SRGB`), alpha masking (`S3D_ALPHA_MASK`, and
/// `S3D_ALPHA_TO_COVERAGE` with MSAA) and the frame-wide globals (`S3D_SHADING_STANDARD`,
/// `S3D_NORMAL_MAPS`, `S3D_SHADOW_TAPS`; see [`GLOBAL_SHADING_STANDARD`]).
pub fn pipeline_constants(key: &PipelineKey) -> ([(&'static str, f64); 8], usize) {
    let (output, n_out) = output_constants(key.output);
    let mut c = [("", 0.0); 8];
    c[..n_out].copy_from_slice(&output[..n_out]);
    let mut n = n_out;
    let mut push = |name: &'static str, value: f64| {
        c[n] = (name, value);
        n += 1;
    };
    if BlendMode::from_class(key.class) == BlendMode::AlphaMask {
        push("S3D_ALPHA_MASK", 1.0);
        if key.samples > 1 {
            push("S3D_ALPHA_TO_COVERAGE", 1.0);
        }
    }
    if key.globals & GLOBAL_SHADING_STANDARD != 0 {
        push("S3D_SHADING_STANDARD", 1.0);
    }
    if key.globals & GLOBAL_NO_NORMAL_MAPS != 0 {
        push("S3D_NORMAL_MAPS", 0.0);
    }
    let taps = shadow_taps(key.globals);
    if taps != 0 {
        push("S3D_SHADOW_TAPS", taps as f64);
    }
    (c, n)
}

/// `PipelineKey::globals` bit: `ShadingModel::Standard`.
pub const GLOBAL_SHADING_STANDARD: u8 = 1;
/// `PipelineKey::globals` bit: `LightingSettings::normal_maps` is off.
pub const GLOBAL_NO_NORMAL_MAPS: u8 = 2;
/// `PipelineKey::globals` bits 2..=4: the casting light's filter (0 without a casting light,
/// then `Hard`, `Pcf4`, `Pcf9`, `Pcf16`), the `S3D_SHADOW_TAPS` override.
pub const GLOBAL_SHADOW_SHIFT: u8 = 2;
const GLOBAL_SHADOW_MASK: u8 = 0b111 << GLOBAL_SHADOW_SHIFT;

/// The frame-wide override bits (`PipelineKey::globals`) of the lighting settings and the
/// casting light's filter (`None`: no light casts).
pub fn lighting_globals(
    s: &space3d_render_data::lighting::LightingSettings,
    shadow: Option<space3d_render_data::lighting::ShadowFilter>,
) -> u8 {
    use space3d_render_data::lighting::ShadowFilter;
    let mut g = 0;
    if s.shading == space3d_render_data::lighting::ShadingModel::Standard {
        g |= GLOBAL_SHADING_STANDARD;
    }
    if !s.normal_maps {
        g |= GLOBAL_NO_NORMAL_MAPS;
    }
    let filter: u8 = match shadow {
        None => 0,
        Some(ShadowFilter::Hard) => 1,
        Some(ShadowFilter::Pcf4) => 2,
        Some(ShadowFilter::Pcf9) => 3,
        Some(_) => 4,
    };
    g | filter << GLOBAL_SHADOW_SHIFT
}

/// `S3D_SHADOW_TAPS` of a globals set (0: shadows compiled out).
pub fn shadow_taps(globals: u8) -> u32 {
    match (globals & GLOBAL_SHADOW_MASK) >> GLOBAL_SHADOW_SHIFT {
        0 => 0,
        1 => 1,
        2 => 4,
        3 => 9,
        _ => 16,
    }
}

/// Whether a pipeline class reads the extension vertex stream (`PipelineKey::module_key`).
pub fn class_ext(class: u8) -> bool {
    class & CLASS_EXT != 0
}

/// Material bind group layouts by texture kinds (`PipelineKey::kinds`: color maps layered,
/// data maps layered): the material uniform (binding 0, vertex and fragment: the vertex stage
/// applies the UV transform) and five maps with their samplers (bindings 1–10: base color,
/// normal, metallic-roughness, occlusion, emissive).
pub(super) fn material_bgls(device: &wgpu::Device) -> [wgpu::BindGroupLayout; 4] {
    [0u8, 1, 2, 3].map(|kinds| {
        let color = sampled_view_dimension(kinds & KIND_COLOR_LAYERED != 0);
        let data = sampled_view_dimension(kinds & KIND_DATA_LAYERED != 0);
        let sampler = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some(match kinds {
                0 => "space3d material",
                1 => "space3d material (color arrays)",
                2 => "space3d material (data arrays)",
                _ => "space3d material (arrays)",
            }),
            entries: &[
                uniform_entry(
                    0,
                    wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                    true,
                    std::mem::size_of::<GpuMaterial>() as u64,
                ),
                texture_entry(1, color),
                sampler(2),
                texture_entry(3, data),
                sampler(4),
                texture_entry(5, data),
                sampler(6),
                texture_entry(7, data),
                sampler(8),
                texture_entry(9, color),
                sampler(10),
            ],
        })
    })
}

/// Format of the second target of the `GBufferSun` pass.
pub const SUN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
