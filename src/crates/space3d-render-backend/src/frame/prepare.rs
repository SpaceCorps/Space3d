//! Frame data preparation, ray tracing scene updates and pipeline prewarming.

use super::views::SceneLights;
use super::{FrameState, GroupTarget, RenderSettings, ViewTarget, extract, nodes, plan};
use crate::assets::RenderAssets;
use crate::components::AmbientLight;
use crate::instance::InstanceBuffers;
use crate::pipeline::Pipelines;
use crate::renderer::Renderer;
use space3d_core::{Resources, World};

impl Renderer {
    /// Update the acceleration structures when a post group of this frame traces rays; drop them
    /// after a while without one (they hold the arena's geometry twice).
    pub(super) fn update_ray_tracing(
        &mut self,
        world: &World,
        assets: &RenderAssets,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        let max = self
            .frame
            .plan
            .post_groups
            .iter()
            .filter(|p| p.fx.traces())
            .map(|p| p.settings.rt.max_instances)
            .max();
        let Some(max_instances) = max else {
            if self.rt.is_some() {
                self.rt_idle += 1;
                if self.rt_idle > 300 {
                    self.rt = None;
                }
            }
            return;
        };
        self.rt_idle = 0;
        let rt = self.rt.get_or_insert_with(Default::default);
        rt.update(&mut crate::rt::RtUpdate {
            device: &self.device,
            queue: &self.queue,
            encoder,
            world,
            assets,
            frame: self.frame_index,
            max_instances,
            stats: &mut self.stats,
        });
    }

    /// [`Renderer::prewarm`] (graphics spec §3.5): for every view of the last frame (and the
    /// primary target before the first frame), and for each requested extra format on primary
    /// views, the forward pipelines of the requested materials × instance layouts, every node's
    /// `prewarm` for the targets its slots draw with, and the composite pipelines of the
    /// intermediate groups' targets.
    pub(crate) fn prewarm_pipelines(
        &mut self,
        request: &crate::renderer::PrewarmRequest,
        instance_assets: Option<&RenderAssets>,
        requested: bool,
    ) {
        let primary = self.primary_display();
        // Keep GL contexts and the single-threaded web renderer on their owning thread.
        let background = (requested || instance_assets.is_some())
            && cfg!(not(target_arch = "wasm32"))
            && self.caps.adapter.backend != wgpu::Backend::Gl;
        let Renderer {
            device,
            frame: f,
            pipelines,
            nodes,
            post,
            frame_graphics,
            ..
        } = self;
        let ecs = <crate::instance::InstanceTransform as crate::instance::InstanceData>::LAYOUT;
        let layouts: Vec<u16> = instance_assets
            .is_none()
            .then_some(ecs)
            .into_iter()
            .chain(request.layouts.iter().copied())
            .map(|l| pipelines.layout_id(l))
            .collect();
        let forward = |f: &FrameState, pipelines: &mut Pipelines, format, samples, output| {
            for m in &request.materials {
                let shader = match m.shader {
                    Some(h) => {
                        if let Some(assets) = instance_assets {
                            let Some(e) = assets.shaders.get(h.raw()) else { continue };
                            pipelines.sync_custom(h, e.version, &e.shader);
                        }
                        let Some(version) = pipelines.custom_version(h) else {
                            continue;
                        };
                        Some((h, version))
                    }
                    None => None,
                };
                for &layout in &layouts {
                    // The materials area's key (class, texture kinds, globals) and caster.
                    let key = f.prewarm_material(device, pipelines, m, shader, layout, (format, samples, output));
                    pipelines.request(device, key);
                }
            }
        };
        let primary_output = if primary.manual_srgb {
            crate::output::OutputEncoding::ManualSrgb
        } else {
            crate::output::OutputEncoding::Linear
        };
        // An instance rendered into HDR has no direct-to-display pass.
        if instance_assets.is_none() || f.views.is_empty() {
            forward(f, pipelines, primary.format, primary.samples, primary_output);
        }
        for v in 0..f.views.len() {
            let is_primary = matches!(f.views[v].target, ViewTarget::Primary);
            let extra = request
                .formats
                .iter()
                .filter(|_| is_primary)
                .map(|&format| Some(format));
            for format in std::iter::once(None).chain(extra) {
                let t = f
                    .plan
                    .view_targets(v, f.views[v].group, &f.view_infos[v], frame_graphics, format);
                forward(f, pipelines, t.scene.color, t.scene.samples, t.scene.output);
                for i in 0..nodes.len() {
                    let c = &nodes.entries()[i];
                    f.slot_targets.clear();
                    f.slot_targets.extend(c.slots.iter().map(|slot| t.slot(slot)));
                    let valid = c.valid_mask(&t);
                    nodes.prewarm(device, i, valid, &f.slot_targets);
                }
            }
        }
        let mut warm_post = |format, manual_srgb| {
            #[cfg(not(target_arch = "wasm32"))]
            if requested && background {
                post.prewarm_background(device, format, manual_srgb);
                return;
            }
            post.prewarm(device, format, manual_srgb);
        };
        for g in f.plan.groups.iter().filter(|g| g.intermediate()) {
            warm_post(g.display_format, g.manual_srgb);
            if g.target == GroupTarget::Primary {
                for &format in &request.formats {
                    warm_post(format, false);
                }
            }
        }
        if !background && f.wait_for_pipelines {
            pipelines.finish(device);
        }
    }

    /// Frame facts (graphics spec §4.3): `Time::frame` (the renderer's frame count without
    /// `Time`), the fixed tick and alpha, render time `(tick + alpha) × fixed_delta`, and
    /// `delta` only when `Time::frame` advanced since this renderer's previous frame.
    pub(super) fn update_frame_info(&mut self, time: Option<&space3d_core::Time>) {
        let previous = self.frame.info;
        let info = &mut self.frame.info;
        info.kind = crate::node::FrameKind::Frame;
        info.renderer = self.id;
        info.device_lost = self.device_lost.load(std::sync::atomic::Ordering::Acquire);
        match time {
            Some(t) => {
                let advanced = self.frame_index == 1 || t.frame != previous.frame;
                info.frame = t.frame;
                info.tick = t.tick;
                info.alpha = t.alpha;
                info.time = (t.tick as f64 + t.alpha as f64) * t.fixed_delta.as_secs_f64();
                info.delta = if advanced { t.delta_secs() } else { 0.0 };
            }
            None => {
                info.frame = self.frame_index;
                info.tick = 0;
                info.alpha = 0.0;
                info.time = 0.0;
                info.delta = 0.0;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn prepare(
        &mut self,
        world: &World,
        resources: &mut Resources,
        assets: &RenderAssets,
        buffers: &mut InstanceBuffers,
        ambient: AmbientLight,
        settings: &RenderSettings,
        frame_settings: &crate::settings::FrameSettings,
        lighting_settings: &crate::lighting::api::LightingSettings,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        let primary = self.primary_display();
        let headroom = self.hdr.plan.headroom;
        self.frame.last_primary_size = primary.size;
        let frame_index = self.frame_index;
        let max_msaa = self.caps.max_msaa;
        let msaa_depth_binding = self.graphics.msaa_depth_resolve;
        let Renderer {
            device,
            queue,
            caps,
            frame: f,
            pipelines,
            uploader: up,
            stats,
            white,
            white_sampler,
            post,
            plan_warnings,
            frame_graphics,
            layouts,
            nodes,
            overlays,
            lighting,
            injected_depth_views,
            timer,
            ..
        } = self;
        let caps_before = f.capacities();
        let mut cpu_reallocs = 0u32;

        f.arena_buffers = match (&assets.arena.vertex, &assets.arena.index) {
            (Some(v), Some(i)) => Some((v.clone(), i.clone())),
            _ => None,
        };

        let lights = SceneLights::collect(world, &mut f.point_lights);
        f.plan.collect_cameras(world);
        #[cfg(all(
            any(feature = "dlss", feature = "dlss-provider"),
            target_arch = "x86_64",
            any(target_os = "windows", target_os = "linux")
        ))]
        let primary = {
            f.temporal = None;
            if let Some(dlss) = self.temporal.as_mut()
                && frame_settings.post
                && frame_graphics.hdr_format == Some(wgpu::TextureFormat::Rgba16Float)
                && let Some(view) = resources.get::<crate::DlssView>()
                && let Some(cam) = f.plan.cameras.iter().find(|c| {
                    c.id == view.0
                        && c.post.is_some()
                        && c.camera.target == crate::RenderTarget::Primary
                        && c.camera.viewport.is_none()
                })
                && !f
                    .plan
                    .cameras
                    .iter()
                    .any(|c| c.id != view.0 && c.post.is_some() && c.camera.target == crate::RenderTarget::Primary)
            {
                let aspect = primary.size.0 as f32 / primary.size.1 as f32;
                let vp = cam.camera.projection.matrix(aspect) * cam.transform.inverse();
                f.temporal = dlss.prepare(device, queue, world, assets, frame_index, view.0, vp, primary.size);
            }
            plan::PrimaryDisplay {
                temporal_size: f.temporal.map(|sample| sample.size),
                ..primary
            }
        };
        // The frame plan (spec §1.4 step 3): groups, modes, post groups, roles, group textures.
        f.post_depths.clear();
        f.plan
            .plan_frame(assets, primary, frame_settings, frame_graphics, max_msaa, plan_warnings);
        f.targets
            .prepare_group_textures(&f.plan.groups, device, encoder, frame_index, msaa_depth_binding, stats);
        for g in &f.plan.groups {
            if g.intermediate() {
                stats.intermediate_groups += 1;
                stats.post_groups += f.plan.post_groups[g.post_groups.clone()]
                    .iter()
                    .filter(|p| !p.passthrough)
                    .count() as u32;
            }
        }
        let span = crate::timing::part("render.prepare.extract");
        let globals =
            crate::pipeline::lighting_globals(lighting_settings, crate::lighting::shadow::casting_filter(world));
        f.scene.extract(
            f.material_stride(),
            globals,
            lighting_settings.transparent_sort,
            world,
            assets,
            buffers,
            device,
            encoder,
            up,
            pipelines,
            frame_index,
            stats,
            &mut cpu_reallocs,
        );
        drop(span);
        let span = crate::timing::part("render.prepare.views");
        let mut out_cursor = 0;
        let mut visible_overflow = false;
        f.prepare_views(
            assets,
            buffers,
            &lights,
            ambient,
            settings.frustum_culling,
            stats,
            &mut out_cursor,
            &mut visible_overflow,
            &mut cpu_reallocs,
        );
        // Depth views (spec §1.4 step 5; shadow maps), then the camera views' uniforms with the
        // lighting's fields (step 8).
        let requests = lighting.depth_views(world, &f.view_infos, lighting_settings);
        f.prepare_depth_views(
            requests.iter().chain(injected_depth_views.iter()),
            buffers,
            settings.frustum_culling,
            stats,
            &mut out_cursor,
            &mut visible_overflow,
            &mut cpu_reallocs,
        );
        f.finish_views(visible_overflow);
        f.write_view_uniforms(world, lighting, &mut cpu_reallocs);
        drop(span);
        // Render nodes (spec §1.4 steps 7–8): `prepare`, then `prepare_view` per camera view.
        let span = crate::timing::part("render.prepare.nodes");
        f.prepare_nodes(nodes::NodePrepare {
            device,
            queue,
            encoder,
            world,
            resources,
            assets,
            caps,
            graphics: frame_graphics,
            layouts,
            uploader: up,
            stats,
            nodes,
            overlay_depth: overlays.hdr_scene_depth(),
            frame_index,
            timing: timer,
        });
        drop(span);
        let span = crate::timing::part("render.prepare.upload");
        // Post groups (spec §1.4 step 6): their composite parameters, in plan order, and the
        // distortion buffers of the groups whose Distortion phase runs (created here only).
        for pg in &f.plan.post_groups {
            let g = &f.plan.groups[pg.group];
            let rect = |r: plan::ViewportRect| [r.x, r.y, r.w as i32, r.h as i32];
            let plan = crate::post::PostGroupPlan {
                camera: f.plan.cameras[pg.camera].id,
                settings: pg.settings,
                mode: g.mode,
                scene_rect: rect(pg.scene_rect),
                output_rect: rect(pg.display_rect),
                scene_size: g.scene_size,
                output_size: g.display_size,
                scene_alpha: g.scene_format != wgpu::TextureFormat::Rg11b10Ufloat,
                transparent: g.transparent,
                passthrough: pg.passthrough,
                distortion: pg.distortion,
                linear_target: g.target != GroupTarget::Primary && g.display_format == wgpu::TextureFormat::Rgba16Float,
                headroom: if g.target == GroupTarget::Primary {
                    headroom
                } else {
                    1.0
                },
            };
            post.plan_group(world, assets, &plan, &mut cpu_reallocs);
            if pg.distortion {
                // The group's rect in `S` (spec §1.8 as amended): the buffer follows the render
                // scale, and scene depth maps onto it at a fixed ratio.
                let rect = pg.scene_rect.scissor(g.scene_size);
                post.distortion_target(
                    device,
                    f.plan.cameras[pg.camera].id,
                    rect,
                    pg.settings.distortion.resolution,
                );
            }
        }
        let wg_word = f.prepare_dispatches(&mut cpu_reallocs);
        f.upload(device, encoder, up, out_cursor, wg_word, &mut cpu_reallocs);
        post.flush(device, encoder, up);
        drop(span);
        let span = crate::timing::part("render.prepare.bind_groups");

        // Custom-shader pipelines whose (asynchronous, browser) validation failed since the
        // last frame fall back to the built-in shader before anything is drawn with them.
        pipelines.poll_pending(device);
        f.prepare_view_bind_groups(device, pipelines, lighting, frame_index);
        let feedback = f.views.iter().filter_map(|view| match view.target {
            ViewTarget::Texture { handle, .. } if view.feedback => Some(handle),
            _ => None,
        });
        f.targets.prepare_feedback(device, assets, frame_index, feedback);
        f.prepare_material_bind_groups(device, assets, pipelines, white, white_sampler);
        f.prepare_cull_bind_groups(device, pipelines, frame_index);
        drop(span);
        let _span = crate::timing::part("render.prepare.pipelines");
        f.request_pipelines(device, pipelines);
        if f.wait_for_pipelines {
            pipelines.finish(device);
        } else {
            pipelines.collect(device);
        }
        stats.pending_pipelines = pipelines.building() as u32;

        let caps_after = f.capacities();
        cpu_reallocs += caps_before
            .iter()
            .zip(caps_after.iter())
            .filter(|(a, b)| a != b)
            .count() as u32;
        stats.cpu_reallocations += cpu_reallocs;
    }
}

impl FrameState {
    /// `Renderer::prewarm` for one requested material (graphics spec §3.5): its forward pipeline
    /// for instance layout `layout` and a pass signature (`format`, `samples`, `output`), with
    /// the class bits the batch would get on that layout (the extension stream only where it
    /// fits), its maps' texture kinds and the last frame's frame-wide globals (shading model,
    /// normal maps, the casting light's filter); and, when the last frame drew depth views,
    /// its depth pipeline as a caster (per depth bias).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prewarm_material(
        &self,
        device: &wgpu::Device,
        pipelines: &mut Pipelines,
        m: &crate::Material,
        shader: Option<(crate::handles::ShaderHandle, u32)>,
        layout: u16,
        (format, samples, output): (wgpu::TextureFormat, u32, crate::output::OutputEncoding),
    ) -> crate::pipeline::PipelineKey {
        use crate::material::CLASS_EXT;
        use extract::{caster_pass, material_casts, material_class};

        let mut class = material_class(m);
        if !crate::pipeline::ext_fits(pipelines.layouts[layout as usize]) {
            class &= !CLASS_EXT;
        }
        let kinds = self.scene.materials.known_kinds(m);
        let key = crate::pipeline::PipelineKey {
            layout,
            class,
            format,
            samples,
            output,
            kinds,
            shader,
            pass: crate::pipeline::PassKind::Forward,
            globals: self.scene.materials.globals,
        };
        if material_casts(m) {
            let pass = caster_pass(class);
            for d in &self.depth_views {
                pipelines.request_depth(
                    device,
                    crate::pipeline::PipelineKey {
                        pass,
                        shader: None,
                        ..key
                    },
                    d.bias,
                );
            }
        }
        key
    }
}
