//! Shared fixtures for the frame integration tests.

use super::draws::*;
use super::plan::*;
use super::views::*;
use super::*;
use crate::assets::RenderAssets;
use crate::components::Material;
use crate::culling::Sphere;
use crate::gpu::align_up;
use crate::handles::MeshHandle;
use crate::instance::{CullSource, InstanceBuffers};
use crate::instance::{InstanceCompact, InstanceData};
use crate::pipeline::{GpuCompactParams, OFFSCREEN_FORMAT};
use crate::post::pool::PoolDesc;
use crate::renderer::Renderer;
use crate::stats::DrawPath;
use glam::{Mat4, Vec3, Vec4};

mod buffer_limits;
mod culling;
mod instance_bindings;
mod lighting;
mod meshes;
mod replay;
mod uploads;
mod viewports;

fn headless_app(w: u32, h: u32) -> Option<space3d_core::App> {
    let mut app = space3d_core::App::new();
    app.add_plugin(crate::RenderPlugin::default());
    match pollster::block_on(Renderer::new_headless(w, h)) {
        Ok(r) => {
            app.insert_resource(r);
            Some(app)
        }
        Err(e) => {
            eprintln!("skipping GPU test: no adapter available ({e})");
            None
        }
    }
}

fn set_path(app: &mut space3d_core::App, path: DrawPath) {
    app.resources.expect_mut::<RenderSettings>().draw_path = Some(path);
}

fn differing_px(a: &space3d_core::ImageData, b: &space3d_core::ImageData) -> usize {
    a.pixels
        .chunks(4)
        .zip(b.pixels.chunks(4))
        .filter(|(p, q)| p.iter().zip(q.iter()).any(|(x, y)| x.abs_diff(*y) > 2))
        .count()
}

/// Split screen for the surface-loss tests: a green cube in the left camera's view (red
/// clear color), a magenta one in the right camera's (blue).
fn split_screen_app(w: u32, h: u32, samples: u32) -> Option<space3d_core::App> {
    use crate::{Camera3d, Mesh3d};
    use space3d_core::{MeshData, Transform};
    let mut app = headless_app(w, h)?;
    app.resources.expect_mut::<Renderer>().set_msaa_samples(samples);
    let cube = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(2.0));
    for (order, (x, color, vp, clear)) in [
        (-50.0, Vec4::new(0.0, 1.0, 0.0, 1.0), 0.0, Vec4::new(1.0, 0.0, 0.0, 1.0)),
        (50.0, Vec4::new(1.0, 0.0, 1.0, 1.0), 0.5, Vec4::new(0.0, 0.0, 1.0, 1.0)),
    ]
    .into_iter()
    .enumerate()
    {
        app.world
            .spawn((Transform::from_xyz(x, 0.0, 0.0), Mesh3d(cube), Material::unlit(color)));
        app.world.spawn((
            Transform::from_xyz(x, 0.0, 6.0),
            Camera3d {
                order: order as i32,
                viewport: Some([vp, 0.0, 0.5, 1.0]),
                clear_color: Some(clear),
                ..Default::default()
            },
        ));
    }
    Some(app)
}

/// A yellow rectangle overlay (fullscreen triangle + scissor) recording the kinds of the
/// targets it was prepared for.
struct RectOverlay {
    rect: [u32; 4],
    pipeline: Option<(wgpu::TextureFormat, wgpu::RenderPipeline)>,
    kinds: std::sync::Arc<std::sync::Mutex<Vec<crate::OverlayTargetKind>>>,
    stage: crate::OverlayStage,
}

impl crate::RenderOverlay for RectOverlay {
    fn prepare(
        &mut self,
        device: &wgpu::Device,
        _: &wgpu::Queue,
        _: &mut wgpu::CommandEncoder,
        target: &crate::OverlayTarget,
    ) {
        self.kinds.lock().unwrap().push(target.kind);
        if self.pipeline.as_ref().is_some_and(|(f, _)| *f == target.format) {
            return;
        }
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rect overlay"),
            source: wgpu::ShaderSource::Wgsl(
                "@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
                     let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
                     return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
                 }
                 @fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(1.0, 1.0, 0.0, 1.0); }"
                    .into(),
            ),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("rect overlay"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(target.format.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        self.pipeline = Some((target.format, pipeline));
    }

    fn stage(&self) -> crate::OverlayStage {
        self.stage
    }

    fn render(&self, pass: &mut wgpu::RenderPass<'static>, _: &crate::OverlayTarget) {
        let Some((_, pipeline)) = &self.pipeline else { return };
        let [x, y, w, h] = self.rect;
        pass.set_scissor_rect(x, y, w, h);
        pass.set_pipeline(pipeline);
        pass.draw(0..3, 0..1);
    }
}

/// Headless app on a device created with these limits, so wgpu's own validation fails past
/// them (not only the renderer's copy of the limits). `None` without an adapter.
fn limited_app(w: u32, h: u32, max_buffer: u64, max_binding: u64) -> Option<space3d_core::App> {
    crate::renderer::TEST_LIMITS.set(Some((max_buffer, max_binding)));
    let app = headless_app(w, h);
    crate::renderer::TEST_LIMITS.set(None);
    let app = app?;
    let caps = app.resources.expect::<Renderer>().capabilities();
    assert_eq!(caps.max_buffer_size, max_buffer);
    // GL (WebGL2 level) has no storage buffers: a binding limit of 0.
    assert!(caps.max_storage_binding <= max_binding);
    Some(app)
}

fn paths_up_to(best: DrawPath) -> impl Iterator<Item = DrawPath> {
    [
        DrawPath::CpuDirect,
        DrawPath::GpuIndirect,
        DrawPath::GpuMultiDraw,
        DrawPath::GpuMultiDrawCount,
    ]
    .into_iter()
    .filter(move |p| *p <= best)
}

fn count_px(img: &space3d_core::ImageData, rgb: [u8; 3]) -> usize {
    img.pixels.chunks(4).filter(|p| p[..3] == rgb).count()
}
