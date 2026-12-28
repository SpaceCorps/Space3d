//! Sprite, strip and distortion materials for Space3d particles.
//!
//! The particle node owns the per-device pipeline cache. This crate defines the
//! vertex data that both simulation paths emit and builds pipelines on cache misses.
//! It needs the render pass contract, but no frame graph, effects registry or ECS systems.
#![warn(missing_docs)]

mod shader;
pub mod textures;
mod vertex;

use shader::shader_for;
pub use shader::{DrawKind, TexVariant};
use space3d_render_post::api::DISTORTION_BLEND;
use space3d_render_resources::node::PassTarget;
use vertex::{INSTANCE_ATTRIBUTES, STRIP_A_ATTRIBUTES, STRIP_B_ATTRIBUTES};
pub use vertex::{INSTANCE_SIZE, POINT_SIZE, ParticleInstance, StripPoint};

/// Premultiplied "over" for every particle blend (additive = alpha 0).
const PARTICLE_BLEND: wgpu::BlendState = wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING;

/// A pipeline's key: pass signature, draw kind, texture variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PipelineKey {
    /// The pass signature, including depth access and output encoding.
    pub target: PassTarget,
    /// The vertex stream and fragment entry point.
    pub kind: DrawKind,
    /// The texture binding required by the layer.
    pub tex: TexVariant,
}

/// Compile a material for the given pass. The three layouts correspond to
/// untextured, single-texture and array-texture layers, in that order.
pub fn create_pipeline(
    device: &wgpu::Device,
    layouts: &[wgpu::PipelineLayout; 3],
    key: PipelineKey,
) -> wgpu::RenderPipeline {
    let PipelineKey { target, kind, tex } = key;
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("space3d particles"),
        source: wgpu::ShaderSource::Wgsl(shader_for(target.output, target.depth_access, kind, tex).into()),
    });
    let layout = &layouts[match tex {
        TexVariant::None => 0,
        TexVariant::D2 => 1,
        TexVariant::Array => 2,
    }];
    let sprite = [Some(wgpu::VertexBufferLayout {
        array_stride: INSTANCE_SIZE,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &INSTANCE_ATTRIBUTES,
    })];
    let strip = [
        Some(wgpu::VertexBufferLayout {
            array_stride: POINT_SIZE,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &STRIP_A_ATTRIBUTES,
        }),
        Some(wgpu::VertexBufferLayout {
            array_stride: POINT_SIZE,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &STRIP_B_ATTRIBUTES,
        }),
    ];
    let (vs, fs, buffers): (_, _, &[Option<wgpu::VertexBufferLayout<'_>>]) = match kind {
        DrawKind::Sprite => ("vs_sprite", "fs_sprite", &sprite),
        DrawKind::Strip => ("vs_strip", "fs_strip", &strip),
        DrawKind::Distortion => ("vs_distortion", "fs_distortion", &sprite),
    };
    // Distortion sprites add their offsets (One/One) into the distortion buffer.
    let blend = match kind {
        DrawKind::Distortion => DISTORTION_BLEND,
        _ => PARTICLE_BLEND,
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(match kind {
            DrawKind::Sprite => "space3d particles sprite",
            DrawKind::Strip => "space3d particles strip",
            DrawKind::Distortion => "space3d particles distortion",
        }),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some(vs),
            compilation_options: Default::default(),
            buffers,
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            ..Default::default()
        },
        // Blended: test against the scene depth, never write it.
        depth_stencil: target.depth_stencil(wgpu::CompareFunction::LessEqual, false),
        multisample: target.multisample(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some(fs),
            compilation_options: Default::default(),
            targets: &[Some(target.color_target(Some(blend)))],
        }),
        multiview_mask: None,
        cache: space3d_pipeline_cache::of(device).as_ref(),
    })
}
