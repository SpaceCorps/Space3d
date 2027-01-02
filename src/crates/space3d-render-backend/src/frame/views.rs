//! Per-view preparation: lights, `GpuView` writes, draw commands, CPU culling and the GPU
//! culling jobs (graphics spec §1.4 steps 8–9). Dispatches live in `compute.rs`.

mod lights;
mod sources;
mod visibility;

pub(super) use lights::{SceneLights, select_point_lights};
pub(super) use sources::SourceCounts;
#[cfg(test)]
pub(super) use visibility::instance_sphere;

use super::FrameState;
use super::plan::{ViewportRect, viewport_rect};
use crate::assets::RenderAssets;
use crate::components::{AmbientLight, Projection, RenderTarget};
use crate::culling::Frustum;
use crate::handles::TextureHandle;
use crate::instance::InstanceBuffers;
use crate::node::{ViewInfo, ViewRole};
use crate::output::{OutputEncoding, Tonemapper};
use crate::pipeline::GpuView;
use crate::stats::RenderStats;
use crate::unproject::inverse_proj_rot;
use bytemuck::Zeroable;
use glam::{Mat4, Vec4};
use std::ops::Range;

#[derive(Clone)]
#[allow(
    clippy::large_enum_variant,
    reason = "kept in the reused `FrameState::views`: boxing would allocate every frame"
)]
pub(crate) enum ViewTarget {
    Primary,
    Texture {
        handle: TextureHandle,
        color: wgpu::TextureView,
        depth: wgpu::TextureView,
        /// Multisampled color resolved into `color` (`RenderTargetDesc::samples > 1`).
        msaa: Option<wgpu::TextureView>,
        format: wgpu::TextureFormat,
        samples: u32,
    },
}

#[derive(Clone)]
pub(crate) struct ViewData {
    pub(super) target: ViewTarget,
    /// The view's camera (index in `FramePlan::cameras`).
    pub(super) camera: usize,
    /// The view's target group (`FramePlan::groups`) and its role there.
    pub(super) group: usize,
    pub(super) role: ViewRole,
    /// How the view's fragments encode their color (the pipelines' `S3D_OUTPUT`). A capture
    /// replay into the offscreen target draws `ManualSrgb` views as `Linear`.
    pub(super) output: OutputEncoding,
    pub(super) clear: Option<Vec4>,
    /// The camera's viewport in whole pixels of the texture the view renders into (`S` for
    /// scene views of intermediate groups, else `D`), as drawn (see [`ViewportRect::fitted`]);
    /// `None` = the whole texture.
    pub(super) rect: Option<ViewportRect>,
    /// Size of that texture.
    pub(super) size: (u32, u32),
    pub(super) view_offset: u32,
    pub(super) draws: Range<usize>,
    /// First draw of the built-in blended batches (`draws.end` without any): node slots of the
    /// Opaque (order ≥ 0), Skybox and Transparent (order < 0) phases draw between.
    pub(super) opaque_end: usize,
    /// Which node lists have work in this view (`nodes::work` bits; set after `prepare_view`).
    pub(super) work: u8,
    /// Some draw of this view samples the view's own render target. A texture cannot be a
    /// color attachment and a sampled resource in the same pass, so such draws sample a copy
    /// of the target taken just before the pass (its previous content) instead.
    pub(super) feedback: bool,
    /// Its group-0 bind group (`FrameState::view_bind_group`; set once the views buffer is
    /// flushed).
    pub(super) bind_group: usize,
}

/// The frame-owned fields of a view's `GpuView` (graphics spec §3.3): matrices, viewport,
/// target size, depth range and output encoding. `proj` is the projection as drawn (with the
/// viewport fit); `rect` the drawn viewport (`None`: the whole `size` target).
pub(super) fn write_view_info(
    gv: &mut GpuView,
    projection: &Projection,
    view: Mat4,
    proj: Mat4,
    rect: Option<ViewportRect>,
    size: (u32, u32),
    output: OutputEncoding,
) {
    let (near, far) = projection.near_far();
    let ortho = if projection.is_orthographic() { 1.0 } else { 0.0 };
    let viewport = rect.map_or([0.0, 0.0, size.0 as f32, size.1 as f32], |r| {
        [r.x as f32, r.y as f32, r.w as f32, r.h as f32]
    });
    let (w, h) = (size.0.max(1) as f32, size.1.max(1) as f32);
    gv.view = view.to_cols_array_2d();
    gv.proj = proj.to_cols_array_2d();
    // Kept for compatibility: the f32 inverse carries the camera position and is badly
    // conditioned far from the origin. Directions (the sky) use `inv_proj_rot` instead.
    gv.inv_view_proj = (proj * view).inverse().to_cols_array_2d();
    gv.inv_proj = proj.inverse().to_cols_array_2d();
    gv.inv_proj_rot = inverse_proj_rot(view, proj).to_cols_array_2d();
    gv.viewport = viewport;
    gv.target_size = [w, h, 1.0 / w, 1.0 / h];
    gv.depth = [near, far, ortho, 0.0];
    gv.output = [output.id(), Tonemapper::None.id(), 0, 0];
    gv.exposure = [1.0, 0.0, 0.0, 0.0];
}

impl FrameState {
    /// One `ViewData` per camera with a live target: its `GpuView` (kept in `gpu_views` until
    /// the lighting filled it), its draws and, on GPU paths, its culling jobs (frustum slot,
    /// output region). `out_cursor` gets the bytes of culled instances written by the jobs
    /// (`cull_out`), `visible_overflow` whether `cpu_visible` overflowed (see
    /// [`Self::finish_views`]).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn prepare_views(
        &mut self,
        assets: &RenderAssets,
        buffers: &mut InstanceBuffers,
        lights: &SceneLights,
        ambient: AmbientLight,
        culling: bool,
        stats: &mut RenderStats,
        out_cursor: &mut u64,
        visible_overflow: &mut bool,
        reallocs: &mut u32,
    ) {
        let f = self;
        let mut cpu_reallocs = 0u32;
        let view_stride = f.view_stride();
        let SceneLights { dir, nd } = *lights;
        // ---- views -------------------------------------------------------------------
        f.views.clear();
        f.view_infos.clear();
        f.gpu_views.clear();
        f.draws.clear();
        #[cfg(test)]
        {
            f.max_direct_base_vertex = 0;
        }
        f.jobs.clear();
        f.dispatches.clear();
        f.compact = None;
        f.views_buf.begin();
        f.cpu_visible.begin();
        f.cull_params.begin();
        f.cull_jobs.begin();
        f.cull_planes.clear();
        f.templates.begin();
        f.run_meta.begin();
        f.compact_params.begin();
        f.args_count = 0;
        f.run_count = 0;
        f.gpu_submitted = 0;
        f.gpu_triangles = 0;
        f.wg_total = 0;
        f.scan = None;
        *out_cursor = 0;
        *visible_overflow = false;

        for ci in 0..f.plan.cameras.len() {
            let cam = f.plan.cameras[ci];
            let plan = f.plan.camera_plans[ci];
            let Some(gi) = plan.group else {
                continue;
            };
            let target = match cam.camera.target {
                RenderTarget::Primary => ViewTarget::Primary,
                RenderTarget::Texture(h) => {
                    let Some(gpu) = assets.textures.get(h.raw()).and_then(|e| e.gpu.as_ref()) else {
                        continue;
                    };
                    let (Some(color), Some(depth)) = (&gpu.target_view, &gpu.depth_view) else {
                        continue;
                    };
                    ViewTarget::Texture {
                        handle: h,
                        color: color.clone(),
                        depth: depth.clone(),
                        msaa: gpu.msaa_view.clone(),
                        format: gpu.format,
                        samples: gpu.samples,
                    }
                }
            };
            let group = &f.plan.groups[gi];
            let display_size = group.display_size;
            // Scene views of intermediate groups render into the group's scene texture `S`;
            // Direct views and display views into the display target `D`.
            let scene = group.intermediate() && plan.role == ViewRole::Scene;
            let size = if scene { group.scene_size } else { display_size };
            // The aspect of the view's rect in `D` (`S` is stretched back onto it).
            let display_rect = cam.camera.viewport.map(|v| viewport_rect(v, display_size));
            let (vw, vh) = display_rect.map_or((display_size.0 as f32, display_size.1 as f32), |r| {
                (r.w as f32, r.h as f32)
            });
            let aspect = (vw / vh.max(1.0)).max(1e-4);
            let rect = if scene {
                cam.camera.viewport.map(|v| viewport_rect(v, size))
            } else {
                display_rect
            };
            // A viewport past wgpu's viewport limits is drawn through its part within the target,
            // with a projection showing the same pixels there.
            let (rect, fit) = match rect {
                Some(r) => {
                    let (r, fit) = r.fitted(size, f.max_texture_2d);
                    (Some(r), fit)
                }
                None => (None, Mat4::IDENTITY),
            };
            let camera_view = cam.transform.inverse();
            let proj = fit * cam.camera.projection.matrix(aspect);
            #[cfg(all(
                any(feature = "dlss", feature = "dlss-provider"),
                target_arch = "x86_64",
                any(target_os = "windows", target_os = "linux")
            ))]
            let proj = match f.temporal {
                Some(t) if scene && cam.id == t.camera => t.projection(proj),
                _ => proj,
            };
            let view_proj = proj * camera_view;
            let frustum = Frustum::from_view_proj(&view_proj);
            let view_offset = f.views.len() * view_stride;
            // How fragments encode their color, and the clear color in that encoding.
            let pg = plan.post_group.filter(|_| scene).map(|p| f.plan.post_groups[p]);
            let (output, exposure, tonemapper) = match pg {
                Some(pg) => (pg.scene_output, pg.exposure, pg.tonemapper),
                None if group.manual_srgb => (OutputEncoding::ManualSrgb, 1.0, Tonemapper::None),
                None => (OutputEncoding::Linear, 1.0, Tonemapper::None),
            };
            let clear = match cam.camera.clear_color {
                // The Ldr fallback tonemaps per fragment: so do clears, on the CPU.
                Some(c) if output == OutputEncoding::Tonemapped => {
                    Some(tonemapper.apply(c.truncate() * exposure).extend(c.w))
                }
                c => c,
            };
            #[cfg(test)]
            let (output, exposure, tonemapper) = match f.force_output {
                Some(forced) => forced,
                None => (output, exposure, tonemapper),
            };
            let mut gv = GpuView::zeroed();
            gv.view_proj = view_proj.to_cols_array_2d();
            gv.camera_pos = cam.transform.w_axis.to_array();
            gv.ambient = (ambient.color * ambient.intensity).extend(1.0).to_array();
            gv.globals = f.globals;
            gv.dir_lights = dir;
            let np = select_point_lights(
                &f.point_lights,
                cam.transform.w_axis.truncate(),
                &mut f.light_order,
                &mut gv.point_lights,
            );
            gv.counts = [nd as u32, np as u32, 0, 0];
            write_view_info(&mut gv, &cam.camera.projection, camera_view, proj, rect, size, output);
            if output == OutputEncoding::Tonemapped {
                gv.exposure = [exposure, exposure.log2(), 0.0, 0.0];
                gv.output[1] = tonemapper.id();
            }
            // Written once the lighting filled its fields (`Renderer::write_view_uniforms`).
            f.gpu_views.push(gv);

            let draws_start = f.draws.len();
            let mut counts = SourceCounts::default();
            let opaque_end = f.record_sources(
                &frustum,
                culling,
                false,
                Some(camera_view),
                buffers,
                out_cursor,
                visible_overflow,
                &mut counts,
                &mut cpu_reallocs,
            );
            stats.instances += counts.instances;
            stats.instances_drawn += counts.drawn;
            stats.culled += counts.culled;
            stats.triangles += counts.triangles;
            f.gpu_submitted += counts.gpu_submitted;
            f.gpu_triangles += counts.gpu_triangles;

            // (Scene views write `S`: they sample their render target directly.)
            let feedback = match &target {
                ViewTarget::Texture { handle, .. } if !scene => f.draws[draws_start..]
                    .iter()
                    .any(|d| f.scene.materials.texture(d.material) == Some(*handle)),
                _ => false,
            };
            if scene {
                f.plan.groups[gi].last_scene_view = Some(f.views.len());
            }
            // Views drawing into the group's scene-pass attachments (all views in Direct mode).
            if scene || !f.plan.groups[gi].intermediate() {
                f.plan.groups[gi].scene_views += 1;
            }
            let group = &f.plan.groups[gi];
            let (color_format, samples) = if scene {
                (group.scene_format, group.samples)
            } else if group.intermediate() {
                (group.display_format, 1)
            } else {
                (group.display_format, group.display_samples)
            };
            let (near, far) = cam.camera.projection.near_far();
            let orthographic = cam.camera.projection.is_orthographic();
            f.view_infos.push(ViewInfo::from(crate::node::ViewInfoInit {
                camera: cam.id,
                order: cam.order,
                target: cam.camera.target,
                primary: matches!(cam.camera.target, RenderTarget::Primary),
                mode: group.mode,
                role: plan.role,
                view: camera_view,
                proj,
                view_proj,
                camera_pos: cam.transform.w_axis.truncate(),
                near,
                far,
                orthographic,
                frustum,
                viewport: rect.map_or([0, 0, size.0, size.1], |r| r.scissor(size)),
                scene_size: group.scene_size,
                target_size: display_size,
                render_scale: group.scale,
                samples,
                color_format,
                output,
                exposure,
                tonemapper,
                view_offset: view_offset as u32,
            }));
            f.views.push(ViewData {
                target,
                camera: ci,
                group: gi,
                role: plan.role,
                output,
                clear,
                rect,
                size,
                view_offset: view_offset as u32,
                draws: draws_start..f.draws.len(),
                opaque_end,
                work: 0,
                feedback,
                bind_group: 0,
            });
        }
        stats.views = f.views.len() as u32;
        // The camera views' indirect args come first: only they feed the stats readback.
        f.camera_args = f.args_count;
        *reallocs += cpu_reallocs;
    }

    /// After every view (camera and depth views) is recorded: log a `cpu_visible` overflow
    /// once.
    pub(super) fn finish_views(&mut self, visible_overflow: bool) {
        if visible_overflow && !self.visible_overflow {
            tracing::warn!(
                max_buffer_size = self.scene.max_buffer_size,
                "the partially visible ECS instances of all views exceed the device's \
                 max_buffer_size; the batches past it are drawn unculled"
            );
        }
        self.visible_overflow = visible_overflow;
    }
}

#[cfg(test)]
use {
    crate::culling::Sphere,
    glam::Vec3,
    visibility::{EarlyVisibility, cull_mask},
};

#[cfg(test)]
fn early_visibility(matrices: &[[f32; 16]], order: &[u32], sphere: Sphere, frustum: &Frustum) -> EarlyVisibility {
    visibility::early_visibility(
        order.iter().map(|&i| Mat4::from_cols_array(&matrices[i as usize])),
        true,
        sphere,
        frustum,
    )
}

#[test]
fn early_rejection_keeps_edge_cases_and_mixed_batches() {
    let frustum = Frustum::from_view_proj(&Mat4::IDENTITY);
    let sphere = Sphere {
        center: Vec3::new(-1.0, 0.0, 0.0),
        radius: 0.5,
    };
    let matrices = [5.0, 2.5, 0.0, -4.0].map(|x| Mat4::from_translation(Vec3::new(x, 0.0, 0.5)).to_cols_array());
    let outside = |indices: &[u32]| early_visibility(&matrices, indices, sphere, &frustum) == EarlyVisibility::Outside;
    assert!(outside(&[0, 3]));
    assert!(!outside(&[0, 1])); // Tangent.
    assert!(!outside(&[3, 0, 2])); // Last member overlaps.
    let mut shear = Mat4::from_translation(Vec3::new(3.0, 0.0, 0.5));
    shear.y_axis.x = 4.0;
    assert_ne!(
        early_visibility(&[shear.to_cols_array()], &[0], sphere, &frustum),
        EarlyVisibility::Outside
    );
}

#[test]
fn only_batches_clear_of_every_edge_can_skip_gpu_culling() {
    let mut f = Frustum::from_view_proj(&Mat4::IDENTITY);
    let sphere = Sphere {
        center: Vec3::new(0.25, 0.0, 0.5),
        radius: 0.25,
    };
    let matrices = [0.0, 0.5, 0.50001, 1.0, 1.01].map(|x| Mat4::from_translation(Vec3::X * x).to_cols_array());
    let classify = |indices: &[u32]| early_visibility(&matrices, indices, sphere, &f);
    assert_eq!(classify(&[0]), EarlyVisibility::Inside);
    assert_eq!(classify(&[0, 0]), EarlyVisibility::Inside);
    assert_eq!(classify(&[0, 0, 0, 0]), EarlyVisibility::Inside);
    for ids in [&[0, 4][..], &[4, 0], &[0, 1], &[0, 0, 0, 3], &[]] {
        assert_eq!(classify(ids), EarlyVisibility::Uncertain);
    }
    for id in 1..=3 {
        assert_eq!(classify(&[id]), EarlyVisibility::Uncertain);
    }
    assert_eq!(classify(&[4]), EarlyVisibility::Outside);
    f.small.w = 1.0;
    assert_eq!(
        early_visibility(&matrices, &[0], sphere, &f),
        EarlyVisibility::Uncertain
    );
}

#[test]
fn packed_side_planes_match_scalar_visibility() {
    let sphere = Sphere {
        center: Vec3::new(0.5, -0.5, 0.0),
        radius: 0.5,
    };
    let matrices: Vec<_> = (0..137)
        .map(|i| {
            Mat4::from_translation(Vec3::new(
                (i % 11) as f32 * 0.5 - 2.5,
                (i % 7) as f32 - 3.0,
                (i % 5) as f32 * 0.5,
            ))
            .to_cols_array()
        })
        .collect();
    let order: Vec<u32> = (0..137).rev().collect();
    let mut f = Frustum::from_view_proj(&Mat4::IDENTITY);
    let mut mask = Vec::new();
    for ratio in [0.0, 0.6] {
        f.small.w = ratio;
        let count = cull_mask(&matrices, &order, sphere, &f, &mut mask);
        let mut expected = 0;
        for (i, &id) in order.iter().enumerate() {
            let m = Mat4::from_cols_array(&matrices[id as usize]);
            let hit = f.intersects_sphere(&sphere.transformed(&m));
            expected += usize::from(hit);
            assert_eq!(mask[i / 64] & (1u64 << (i % 64)) != 0, hit);
        }
        assert_eq!(count, expected);
    }
}
