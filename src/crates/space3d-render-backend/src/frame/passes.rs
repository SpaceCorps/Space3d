//! Render passes (graphics spec §1.4 step 12): every view's forward pass into its target
//! (clears, viewports, MSAA resolve) — `D` in Direct mode, the group's scene texture `S` for
//! scene views of intermediate groups — with the render nodes' phases inside it; after it the
//! depth resolve and the SceneRead pass of depth-reading node slots (§1.6), and the Distortion
//! pass of a post group's settings camera (§1.8); HdrScene overlays after the primary group's
//! last scene view (§1.5); the finish of intermediate groups (post groups' composites, then
//! display views into `D`), the clear of a window nothing drew to, and the windowed-capture
//! replay.

mod view;

use super::nodes::work;
use super::views::{ViewData, ViewTarget};
use crate::node::{FrameInfo, FrameKind, FrameMode, ViewRole};
use crate::output::OutputEncoding;
use crate::overlay::OverlayTargetKind;
use crate::pipeline::PassKind;
use crate::post::{PostEncode, PostGroupInput};
use crate::renderer::Renderer;
use glam::Vec4;
use space3d_render_targets::pass::pass_output;

pub(super) fn linear_to_srgb_color(c: Vec4) -> Vec4 {
    use crate::components::linear_to_srgb;
    Vec4::new(linear_to_srgb(c.x), linear_to_srgb(c.y), linear_to_srgb(c.z), c.w)
}

/// Encode state of one target group while recording a frame's passes.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct GroupEncode {
    /// Some pass drew into `D` this frame: later passes load it.
    drawn: bool,
    /// Some scene pass drew into `S` this frame: later ones load it.
    scene_started: bool,
    /// The group's post groups were composited into `D`.
    finished: bool,
    /// Scene views record into `S` in this encode: always in a frame; in a capture replay only
    /// when `S` does not hold the frame's scene views (the window's surface texture was
    /// unavailable, so the frame skipped them). Otherwise the replay composites the persisted
    /// `S` again.
    render_scene: bool,
}

/// The display target `D` of a view's group, as attachments.
struct DisplayTarget {
    /// Color attachment of Direct passes (multisampled when `samples > 1`).
    color: wgpu::TextureView,
    resolve: Option<wgpu::TextureView>,
    /// The single-sample texture of `D`: composites and display views draw into it.
    single: wgpu::TextureView,
    /// Depth of Direct passes (`samples` samples).
    depth: wgpu::TextureView,
    format: wgpu::TextureFormat,
    samples: u32,
    size: (u32, u32),
    manual_srgb: bool,
}

/// The attachments of one view's scene pass.
struct ViewPass<'a> {
    /// Color attachment (multisampled when `samples > 1`).
    color: &'a wgpu::TextureView,
    resolve: Option<&'a wgpu::TextureView>,
    /// The single-sample color (`resolve`, else `color`): SceneRead passes load it.
    single: &'a wgpu::TextureView,
    depth: &'a wgpu::TextureView,
    format: wgpu::TextureFormat,
    samples: u32,
    /// The encoding fragments apply in this pass.
    output: OutputEncoding,
}

/// Viewport and scissor of a view's passes: its rect (`None`: the whole `extent`).
fn view_rects(view: &ViewData, extent: (u32, u32)) -> ([f32; 4], [u32; 4]) {
    match view.rect {
        Some(r) => ([r.x as f32, r.y as f32, r.w as f32, r.h as f32], r.scissor(extent)),
        None => (
            [0.0, 0.0, extent.0 as f32, extent.1 as f32],
            [0, 0, extent.0.max(1), extent.1.max(1)],
        ),
    }
}

fn extent(view: &wgpu::TextureView) -> (u32, u32) {
    (view.texture().width(), view.texture().height())
}

/// Where HdrScene overlays draw and what they are told.
struct HdrScenePass<'a> {
    target: &'a wgpu::TextureView,
    format: wgpu::TextureFormat,
    /// Scale factor on top of the overlays' own (the group's render scale).
    scale: f32,
    output: OutputEncoding,
    mode: FrameMode,
    depth: Option<wgpu::TextureView>,
    kind: OverlayTargetKind,
    /// Group 0 of the view the overlays follow.
    bind_group: usize,
}

impl Renderer {
    /// Record render passes for the prepared views. With `primary_to_offscreen`, only primary
    /// views are re-recorded into the offscreen target (windowed capture).
    ///
    /// Views sharing a target (split screen, picture-in-picture, overlays) draw in camera
    /// order into the same attachments: the first pass into a target in a frame clears it,
    /// later ones load what the earlier ones drew (see [`Self::encode_view`]). In intermediate
    /// groups, scene views draw into `S` the same way; after the group's last scene view its
    /// post groups are composited into `D` (the first composite clears `D`), then its display
    /// views draw into `D` in camera order.
    pub(crate) fn encode_views(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        surface_view: Option<&wgpu::TextureView>,
        primary_to_offscreen: bool,
    ) {
        let views = std::mem::take(&mut self.frame.views);
        let mut state = std::mem::take(&mut self.frame.group_encode);
        state.clear();
        state.resize(self.frame.plan.groups.len(), GroupEncode::default());
        let frame_index = self.frame_index;
        for (s, group) in state.iter_mut().zip(&self.frame.plan.groups) {
            s.render_scene = !primary_to_offscreen
                || self
                    .frame
                    .targets
                    .group(group.target)
                    .is_some_and(|t| t.scene_frame != frame_index);
        }
        let mut presented = false;
        let kind = match (primary_to_offscreen, surface_view.is_some()) {
            (true, _) => OverlayTargetKind::Capture,
            (false, true) => OverlayTargetKind::Surface,
            (false, false) => OverlayTargetKind::Offscreen,
        };
        for (i, view) in views.iter().enumerate() {
            let is_primary = matches!(view.target, ViewTarget::Primary);
            if primary_to_offscreen && !is_primary {
                continue;
            }
            let Some(d) = self.display_target(view, surface_view, primary_to_offscreen) else {
                // Surface frame unavailable (minimized/occluded): skip.
                continue;
            };
            let g = view.group;
            let (intermediate, last_scene_view) = {
                let group = &self.frame.plan.groups[g];
                (group.intermediate(), group.last_scene_view)
            };
            if !intermediate {
                let first = !state[g].drawn;
                state[g].drawn = true;
                presented |= is_primary;
                self.copy_feedback(encoder, view);
                let output = pass_output(view.output, d.manual_srgb);
                let pass = ViewPass {
                    color: &d.color,
                    resolve: d.resolve.as_ref(),
                    single: &d.single,
                    depth: &d.depth,
                    format: d.format,
                    samples: d.samples,
                    output,
                };
                let depth = self.encode_view(encoder, i, view, first, &pass, primary_to_offscreen);
                // HdrScene overlays of a Direct primary group: into `D` after its last view.
                if is_primary && self.frame.hdr_scene_view == Some(i) {
                    let hdr = HdrScenePass {
                        target: &d.single,
                        format: d.format,
                        scale: 1.0,
                        output,
                        mode: FrameMode::Direct,
                        depth,
                        kind,
                        bind_group: view.bind_group,
                    };
                    self.encode_hdr_scene_overlays(encoder, i, &hdr);
                }
                continue;
            }
            match view.role {
                ViewRole::Scene => {
                    // Replays keep `S` from the frame (only its composites run again), unless
                    // the frame skipped the scene views.
                    let mut depth = None;
                    if state[g].render_scene {
                        let first = !state[g].scene_started;
                        state[g].scene_started = true;
                        depth = self.encode_scene_view(encoder, i, view, first, primary_to_offscreen);
                    }
                    if last_scene_view == Some(i) {
                        self.finish_group(
                            encoder,
                            g,
                            i,
                            &views[..i],
                            &d,
                            primary_to_offscreen,
                            &mut state[g],
                            depth,
                            view.bind_group,
                        );
                        presented |= is_primary;
                    }
                }
                _ => {
                    // Display views before the group's last scene view wait for its finish.
                    if state[g].finished {
                        self.encode_display_view(encoder, i, view, &d, primary_to_offscreen);
                    }
                }
            }
        }
        // Nothing drew to the window: still clear it so stale content is not shown.
        if !presented
            && !primary_to_offscreen
            && let Some(sv) = surface_view
        {
            let _ = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("space3d clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: sv,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
        }
        self.frame.views = views;
        self.frame.group_encode = state;
    }

    /// The display target of `view`'s group: the surface (windowed frames), the offscreen
    /// target (headless frames, capture replays) or the render target. `None` when the
    /// surface frame is unavailable.
    fn display_target(
        &self,
        view: &ViewData,
        surface_view: Option<&wgpu::TextureView>,
        to_offscreen: bool,
    ) -> Option<DisplayTarget> {
        match (&view.target, surface_view) {
            (ViewTarget::Primary, Some(sv)) if !to_offscreen => {
                let s = self.surface.as_ref().expect("surface");
                let a = &s.attachments;
                Some(DisplayTarget {
                    color: a.msaa_view.clone().unwrap_or_else(|| sv.clone()),
                    resolve: a.msaa_view.as_ref().map(|_| sv.clone()),
                    single: sv.clone(),
                    depth: a.depth_view.clone(),
                    format: a.format,
                    samples: a.samples,
                    size: (s.config.width, s.config.height),
                    manual_srgb: s.manual_srgb,
                })
            }
            (ViewTarget::Primary, _) => {
                if !to_offscreen && self.presents_to_window() {
                    return None;
                }
                let a = &self.offscreen;
                let target = a.color_view.clone().expect("offscreen color");
                Some(DisplayTarget {
                    color: a.msaa_view.clone().unwrap_or_else(|| target.clone()),
                    resolve: a.msaa_view.as_ref().map(|_| target.clone()),
                    single: target,
                    depth: a.depth_view.clone(),
                    // (a float one while an HDR capture replays into it)
                    format: a.format,
                    samples: a.samples,
                    size: (a.width, a.height),
                    manual_srgb: false,
                })
            }
            (
                ViewTarget::Texture {
                    color,
                    depth,
                    msaa,
                    format,
                    samples,
                    ..
                },
                _,
            ) => Some(DisplayTarget {
                color: msaa.clone().unwrap_or_else(|| color.clone()),
                resolve: msaa.as_ref().map(|_| color.clone()),
                single: color.clone(),
                depth: depth.clone(),
                format: *format,
                samples: *samples,
                size: (color.texture().width(), color.texture().height()),
                manual_srgb: false,
            }),
        }
    }

    /// Snapshot a render target before a pass draws into it, for the view's materials that
    /// sample it (see `ViewData::feedback`).
    fn copy_feedback(&mut self, encoder: &mut wgpu::CommandEncoder, view: &ViewData) {
        if let ViewTarget::Texture { handle, color, .. } = &view.target
            && view.feedback
            && let Some(fb) = self.frame.targets.feedback(*handle)
        {
            encoder.copy_texture_to_texture(
                color.texture().as_image_copy(),
                fb.texture.as_image_copy(),
                wgpu::Extent3d {
                    width: fb.size.0,
                    height: fb.size.1,
                    depth_or_array_layers: 1,
                },
            );
        }
    }

    /// A scene view of an intermediate group: its forward pass into the group's `S` (MSAA
    /// resolved into it), with the viewport-clear rules applied to `S`, its SceneRead pass and,
    /// for a post group's settings camera, the Distortion pass. Returns the single-sample depth
    /// holding the view's depth afterwards, if a consumer needed one. `replay`: a capture
    /// replay re-rendering `S` (node draws get `FrameKind::CaptureReplay`).
    fn encode_scene_view(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        i: usize,
        view: &ViewData,
        first: bool,
        replay: bool,
    ) -> Option<wgpu::TextureView> {
        let group = &self.frame.plan.groups[view.group];
        let (format, samples) = (group.scene_format, group.samples);
        let t = self.frame.targets.group(group.target)?;
        let (color, resolve) = match &t.scene_msaa {
            Some(m) => (m.clone(), Some(t.scene_view.clone())),
            None => (t.scene_view.clone(), None),
        };
        let (single, depth) = (t.scene_view.clone(), t.depth.clone());
        let pass = ViewPass {
            color: &color,
            resolve: resolve.as_ref(),
            single: &single,
            depth: &depth,
            format,
            samples,
            output: view.output,
        };
        let depth_1x = self.encode_view(encoder, i, view, first, &pass, replay);
        if view.work & work::SCREEN_FX != 0
            && let Some(pg) = self
                .frame
                .plan
                .post_groups
                .iter()
                .position(|p| p.view == Some(i) && p.fx.any())
        {
            let n = self.frame.plan.post_groups.len();
            self.frame.post_depths.resize(n, None);
            let offset = self.frame.view_infos[i].view_offset;
            self.frame.post_depths[pg] = depth_1x.clone().map(|d| (d, view.bind_group, offset));
            if let Some(kind) = self.frame.gbuffer_pass(i, view)
                && let Some(depth) = &depth_1x
            {
                self.encode_gbuffer(encoder, view, depth, kind);
            }
        }
        if view.work & work::DISTORTION != 0
            && let Some(pg) = self
                .frame
                .plan
                .post_groups
                .iter()
                .position(|p| p.view == Some(i) && p.distortion)
        {
            self.encode_distortion(encoder, i, view.bind_group, pg, depth_1x.as_ref(), replay);
        }
        depth_1x
    }

    /// The SSR G-buffer-lite pass of a scene view (`PassKind::GBuffer`): its opaque draws again,
    /// depth-tested read-only against the view's single-sample scene depth `depth`, writing
    /// normal, roughness and F0 into the camera's G-buffer.
    fn encode_gbuffer(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        view: &ViewData,
        depth: &wgpu::TextureView,
        kind: PassKind,
    ) {
        let camera = self.frame.plan.cameras[view.camera].id;
        let extent = extent(depth);
        let sun = matches!(kind, PassKind::GBufferSun | PassKind::GBufferSunAo);
        let indirect = matches!(kind, PassKind::GBufferAo | PassKind::GBufferSunAo);
        let (target, sun_target, indirect_target) = {
            let Renderer {
                device,
                queue,
                layouts,
                screen_fx,
                frame_index,
                stats,
                ..
            } = self;
            let fx = screen_fx.get_or_insert_with(|| crate::post::ScreenFx::new(device, queue, layouts, *frame_index));
            stats.target_bytes += 4 * extent.0 as u64 * extent.1 as u64;
            if sun {
                stats.target_bytes += 8 * extent.0 as u64 * extent.1 as u64;
            }
            if indirect {
                stats.target_bytes += 8 * extent.0 as u64 * extent.1 as u64;
            }
            fx.gbuffer_targets(device, camera, extent, sun, indirect)
        };
        let sun_target = sun_target.filter(|_| sun);
        let clear = wgpu::Operations {
            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
            store: wgpu::StoreOp::Store,
        };
        // No sun: a light-less pixel has visibility 1 (alpha), nothing to correct (rgb 0).
        let sun_clear = wgpu::Operations {
            load: wgpu::LoadOp::Clear(wgpu::Color {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            }),
            store: wgpu::StoreOp::Store,
        };
        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("space3d ssr g-buffer"),
                timestamp_writes: self.timer.render("gbuffer", Some(camera)),
                color_attachments: &[
                    Some(wgpu::RenderPassColorAttachment {
                        view: &target,
                        depth_slice: None,
                        resolve_target: None,
                        ops: clear,
                    }),
                    sun_target
                        .as_ref()
                        .or(indirect_target.as_ref())
                        .map(|t| wgpu::RenderPassColorAttachment {
                            view: t,
                            depth_slice: None,
                            resolve_target: None,
                            ops: sun_clear,
                        }),
                    indirect_target.as_ref().map(|t| wgpu::RenderPassColorAttachment {
                        view: t,
                        depth_slice: None,
                        resolve_target: None,
                        ops: clear,
                    }),
                ][..1 + usize::from(sun) + usize::from(indirect)],
                // GL requires explicit load/store. Pipeline depth writes are disabled.
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth,
                    depth_ops: (!self.frame_graphics.read_only_depth).then_some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            })
            .forget_lifetime();
        if let Some(r) = view.rect {
            pass.set_viewport(r.x as f32, r.y as f32, r.w as f32, r.h as f32, 0.0, 1.0);
            let [x, y, w, h] = r.scissor(extent);
            pass.set_scissor_rect(x, y, w, h);
        }
        self.encode_draws_as(
            &mut pass,
            view,
            view.draws.start..view.opaque_end,
            crate::post::GBUFFER_FORMAT,
            1,
            OutputEncoding::Linear,
            kind,
        );
        drop(pass);
        self.stats.render_passes += 1;
    }

    /// A display view of an intermediate group: drawn LDR, Direct-style, at 1 sample into `D`
    /// after the group's composites (with the group's display depth).
    fn encode_display_view(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        i: usize,
        view: &ViewData,
        d: &DisplayTarget,
        replay: bool,
    ) {
        let group = &self.frame.plan.groups[view.group];
        let Some(depth) = self
            .frame
            .targets
            .group(group.target)
            .and_then(|t| t.display_depth.clone())
        else {
            return;
        };
        self.copy_feedback(encoder, view);
        let pass = ViewPass {
            color: &d.single,
            resolve: None,
            single: &d.single,
            depth: &depth,
            format: d.format,
            samples: 1,
            output: pass_output(view.output, d.manual_srgb),
        };
        self.encode_view(encoder, i, view, false, &pass, replay);
    }

    /// Finish an intermediate group (spec §1.4 `finish(G)`): the primary group's HdrScene
    /// overlays into `S`, then each post group's composite, in settings-camera order, into `D`
    /// (the first write clears `D`), then the display views that came before the group's last
    /// scene view (`earlier`), in camera order. A capture replay composites again from the
    /// persisted `S` (no temporal update; HdrScene overlays are already in `S`) — or, when it
    /// re-rendered `S` (`state.render_scene`), calls the HdrScene overlays again (kind
    /// `Capture`) first.
    #[allow(clippy::too_many_arguments)]
    fn finish_group(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        g: usize,
        last: usize,
        earlier: &[ViewData],
        d: &DisplayTarget,
        replay: bool,
        state: &mut GroupEncode,
        depth: Option<wgpu::TextureView>,
        bind_group: usize,
    ) {
        let group = &self.frame.plan.groups[g];
        let (target, mode, scene_format, scene_size, transparent, post_groups, scale) = (
            group.target,
            group.mode,
            group.scene_format,
            group.scene_size,
            group.transparent,
            group.post_groups.clone(),
            group.scale,
        );
        let frame_index = self.frame_index;
        let Some(t) = self.frame.targets.group_mut(target) else {
            return;
        };
        if state.render_scene {
            // `S` now holds this frame's scene views.
            t.scene_frame = frame_index;
        }
        let (scene, generation) = (t.scene_view.clone(), t.generation);
        if state.render_scene && self.frame.hdr_scene_view == Some(last) {
            let hdr = HdrScenePass {
                target: &scene,
                format: scene_format,
                scale,
                output: self.frame.view_infos[last].output,
                mode,
                depth,
                kind: if replay {
                    OverlayTargetKind::Capture
                } else if self.surface.is_some() {
                    OverlayTargetKind::Surface
                } else {
                    OverlayTargetKind::Offscreen
                },
                bind_group,
            };
            self.encode_hdr_scene_overlays(encoder, last, &hdr);
        }
        let mut frame = self.frame.info;
        if replay {
            frame.kind = FrameKind::CaptureReplay;
            frame.delta = 0.0;
        }
        for p in post_groups {
            let pg = self.frame.plan.post_groups[p];
            let (rect, _) = pg.display_rect.fitted(d.size, self.frame.max_texture_2d);
            let camera = self.frame.plan.cameras[pg.camera].id;
            // The distortion buffer written by this frame's Distortion pass (it persists for
            // replays).
            let distortion = pg
                .distortion
                .then(|| self.post.distortion_view(camera))
                .flatten()
                .map(|(view, _, _)| view);
            // The city effects (fog, SSAO, SSR): S to S2, which the post chain then reads.
            let scene_rect = pg.scene_rect.scissor(scene_size);
            let fx_scene = self.encode_screen_fx(encoder, p, camera, (&scene, scene_format, scene_size), scene_rect);
            let (scene, generation) = match &fx_scene {
                Some((view, g)) => (view, *g),
                None => (&scene, generation),
            };
            #[cfg(all(
                any(feature = "dlss", feature = "dlss-provider"),
                target_arch = "x86_64",
                any(target_os = "windows", target_os = "linux")
            ))]
            let resolved = if let Some(sample) = self.frame.temporal
                && sample.camera == camera
                && let Some(dlss) = self.temporal.as_mut()
                && let Some(t) = self.frame.targets.group(target)
            {
                dlss.resolve(
                    &self.device,
                    &self.adapter,
                    encoder,
                    frame_index,
                    sample,
                    scene,
                    &t.depth,
                    replay,
                )
            } else {
                None
            };
            let input = PostGroupInput {
                #[cfg(all(
                    any(feature = "dlss", feature = "dlss-provider"),
                    target_arch = "x86_64",
                    any(target_os = "windows", target_os = "linux")
                ))]
                resolved: resolved.as_ref().map(|(v, g)| (v, *g)),
                #[cfg(not(all(
                    any(feature = "dlss", feature = "dlss-provider"),
                    target_arch = "x86_64",
                    any(target_os = "windows", target_os = "linux")
                )))]
                resolved: None,
                camera,
                settings: pg.settings,
                mode,
                scene_output: pg.scene_output,
                scene,
                scene_format,
                scene_size,
                scene_rect,
                scene_alpha: scene_format != wgpu::TextureFormat::Rg11b10Ufloat,
                transparent,
                depth: None,
                distortion: distortion.as_ref(),
                output: &d.single,
                output_format: d.format,
                output_size: d.size,
                output_rect: rect.scissor(d.size),
                output_manual_srgb: d.manual_srgb,
                output_clear: !state.drawn,
                passthrough: pg.passthrough,
                replay,
                frame,
                index: p,
                scene_generation: generation,
                output_viewport: [rect.x as f32, rect.y as f32, rect.w as f32, rect.h as f32],
            };
            let mut cx = PostEncode {
                device: &self.device,
                queue: &self.queue,
                encoder,
                stats: &mut self.stats,
                pool: &mut self.frame.pool,
                timing: &self.timer,
            };
            self.post.encode_group(&mut cx, &input);
            self.frame.pool.release_all();
            state.drawn = true;
        }
        state.finished = true;
        for (j, view) in earlier.iter().enumerate() {
            if view.group == g && view.role == ViewRole::Display {
                self.encode_display_view(encoder, j, view, d, replay);
            }
        }
    }

    /// The city effects of post group `p` (settings camera `camera`) over its scene color `S`:
    /// the pooled `S2` and its generation, or `None` when the group runs none (or lacks the
    /// settings camera's depth, e.g. in a capture replay that did not re-render the scene).
    fn encode_screen_fx(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        p: usize,
        camera: space3d_core::Entity,
        (scene, scene_format, scene_size): (&wgpu::TextureView, wgpu::TextureFormat, (u32, u32)),
        rect: [u32; 4],
    ) -> Option<(wgpu::TextureView, u64)> {
        let pg = self.frame.plan.post_groups[p];
        if !pg.fx.any() {
            return None;
        }
        let (depth, bind_group, view_offset) = self.frame.post_depths.get(p)?.clone()?;
        let view_bind_group = self.frame.view_bind_group(bind_group)?.clone();
        let Renderer {
            device,
            queue,
            layouts,
            screen_fx,
            scene_inputs,
            rt,
            frame: f,
            stats,
            timer,
            frame_index,
            ..
        } = self;
        let fx = screen_fx.get_or_insert_with(|| crate::post::ScreenFx::new(device, queue, layouts, *frame_index));
        let depth_bind_group = scene_inputs.with_depth(device, layouts, &depth).0.clone();
        let mut plan = pg.fx;
        let has_gbuffer = fx.gbuffer(camera).is_some();
        plan.ssr &= has_gbuffer;
        plan.rt_refl &= has_gbuffer;
        let bindings = if plan.traces() {
            rt.as_ref().and_then(|r| r.bindings())
        } else {
            None
        };
        let mut cx = crate::post::FxEncode {
            device,
            queue,
            encoder,
            stats,
            pool: &mut f.pool,
            timing: timer,
        };
        fx.encode(
            &mut cx,
            &crate::post::FxInput {
                camera,
                settings: pg.settings,
                plan,
                scene,
                scene_format,
                scene_size,
                rect,
                view_bind_group: &view_bind_group,
                view_offset,
                depth_bind_group: &depth_bind_group,
                frame: *frame_index,
                rt: bindings.as_ref(),
                view_proj: pg
                    .view
                    .and_then(|v| f.view_infos.get(v))
                    .map_or(glam::Mat4::IDENTITY, |v| v.view_proj),
            },
        )
    }

    /// Whether primary frames present to a window (whose surface texture may be unavailable)
    /// rather than to the offscreen target.
    pub(crate) fn presents_to_window(&self) -> bool {
        #[cfg(test)]
        if self.frame.simulate_occluded {
            return true;
        }
        self.surface.is_some()
    }

    /// Whether a capture re-records the last frame into the offscreen target: windowed
    /// renderers (surface textures are not readable), or a test forcing the windowed path.
    pub(crate) fn capture_replays(&self) -> bool {
        #[cfg(test)]
        if self.frame.force_capture_replay {
            return true;
        }
        self.surface.is_some()
    }

    /// Windowed capture: re-record the last frame's primary views into the offscreen target,
    /// then the overlays ([`crate::OverlayTargetKind::Capture`]) on top of them — in that
    /// order, as in a frame (overlays recorded first would be painted over by the views).
    pub(crate) fn encode_capture_replay(&mut self, encoder: &mut wgpu::CommandEncoder) {
        self.encode_primary_to_offscreen(encoder);
        self.encode_capture_overlays(encoder);
    }

    /// Re-record the last frame's primary views into the offscreen target (for capture). The
    /// target gets the size those views were prepared for (their projection and viewports),
    /// even if the window was resized since. An intermediate primary group re-renders its scene
    /// views into `S` only if the frame skipped them (see `GroupEncode::render_scene`).
    pub(crate) fn encode_primary_to_offscreen(&mut self, encoder: &mut wgpu::CommandEncoder) {
        self.size_offscreen(self.frame.last_primary_size);
        // Re-recorded passes are not new draws: keep the frame's pass counters.
        let stats = self.stats.clone();
        // A capture has another format than the window: it waits for the pipelines that takes.
        let wait = std::mem::replace(&mut self.frame.wait_for_pipelines, true);
        self.encode_views(encoder, None, true);
        self.frame.wait_for_pipelines = wait;
        self.stats = stats;
    }
}

/// The frame facts node calls see: a capture replay's never advance time.
fn replay_info(mut info: FrameInfo, replay: bool) -> FrameInfo {
    if replay {
        info.kind = FrameKind::CaptureReplay;
        info.delta = 0.0;
    }
    info
}
