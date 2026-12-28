//! Per-view forward passes, depth resolve, distortion, render nodes and HDR scene overlays.

use super::{HdrScenePass, ViewPass, extent, linear_to_srgb_color, replay_info, view_rects};
use crate::frame::nodes::{NodePass, Orders, SlotList, group_target, work};
use crate::frame::views::ViewData;
use crate::node::{PassTarget, SceneDepthRef, SceneReads, ViewRole};
use crate::output::{OutputEncoding, Tonemapper};
use crate::overlay::{OverlaySceneInit, OverlayStage, OverlayTarget, lock_overlay};
use crate::renderer::Renderer;
use space3d_render_targets::pass::{ReadMode, distortion_target, read_mode, read_target, scene_target};

impl Renderer {
    /// Record one view's passes. `first`: no earlier pass of this frame drew into the view's
    /// target.
    ///
    /// The scene pass: a view covering its whole target clears it with its clear color (a load
    /// op). The first pass into a target otherwise clears it to black — never leaving the
    /// previous frame's content, and never painting a viewport's clear color outside the
    /// viewport — and later passes load it. A view with a viewport and a clear color then clears
    /// only its viewport, with a triangle in that color ([`Pipelines::viewport_clear`]). The
    /// viewport, in whole pixels ([`viewport_rect`]), also sets the pass's scissor rect (its
    /// part within the attachment). Depth is per view: every pass clears the whole depth
    /// attachment (views never test against each other) and discards it, unless a reader of
    /// the view's depth has work (graphics spec §1.6: its SceneRead pass, its post group's
    /// Distortion writers, HdrScene overlays reading depth).
    ///
    /// Inside the pass, per phase (graphics spec §1.4, §1.7): Opaque — node slots of negative
    /// order, the built-in opaque batches, the other Opaque slots; Skybox slots; Transparent —
    /// slots of negative order, the built-in blended batches, the other slots not reading
    /// depth (and, without a single-sample depth to read, the depth-reading ones). After it:
    /// the depth resolve (multisampled groups) and the SceneRead pass of the depth-reading
    /// slots. Returns the single-sample depth holding the view's depth afterwards, when a
    /// reader needed one.
    ///
    /// [`Pipelines::viewport_clear`]: crate::pipeline::Pipelines::viewport_clear
    /// [`viewport_rect`]: crate::frame::plan::viewport_rect
    pub(super) fn encode_view(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        i: usize,
        view: &ViewData,
        first: bool,
        p: &ViewPass<'_>,
        replay: bool,
    ) -> Option<wgpu::TextureView> {
        let rect = view.rect;
        let full = rect.is_none_or(|r| r.covers(view.size));
        // Scissor rects must lie within the attachment itself. It has the size the view was
        // prepared for on every path (see `surface_lost`); should that ever not hold, a scissor
        // rect outside it would fail validation and lose the whole frame's commands.
        let extent = extent(p.color);
        let (viewport, scissor) = view_rects(view, extent);
        // Scene-depth readers of this view (graphics spec §1.6).
        let w = view.work;
        let single = self.frame.plan.groups[view.group].scene_views <= 1 || view.role == ViewRole::Display;
        let resolved = (p.samples > 1)
            .then(|| {
                self.frame
                    .targets
                    .resolved_depth(group_target(&view.target), extent)
                    .cloned()
            })
            .flatten();
        let (rods, can_resolve) = (
            self.frame_graphics.read_only_depth,
            self.frame_graphics.msaa_depth_resolve && resolved.is_some(),
        );
        let mode = read_mode(p.samples, rods, can_resolve, single);
        let reading = w & work::READING != 0;
        let scene_read = reading && mode != ReadMode::InPass;
        let overlay_depth = self.overlays.hdr_scene_depth() && self.frame.hdr_scene_view == Some(i);
        let wants_1x = scene_read || w & (work::DISTORTION | work::SCREEN_FX) != 0 || overlay_depth;
        let resolve = p.samples > 1 && can_resolve && wants_1x;
        let store = scene_read || resolve || (p.samples <= 1 && wants_1x);

        let clear = view.clear.map(|c| {
            let c = if p.output == OutputEncoding::ManualSrgb {
                linear_to_srgb_color(c)
            } else {
                c
            };
            wgpu::Color {
                r: c.x as f64,
                g: c.y as f64,
                b: c.z as f64,
                a: c.w as f64,
            }
        });
        let (load, rect_clear) = match clear {
            Some(c) if full => (wgpu::LoadOp::Clear(c), None),
            _ if first => (wgpu::LoadOp::Clear(wgpu::Color::BLACK), clear),
            _ => (wgpu::LoadOp::Load, clear),
        };
        let camera = Some(self.frame.plan.cameras[view.camera].id);
        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("space3d forward"),
                timestamp_writes: self.timer.render("scene", camera),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: p.color,
                    depth_slice: None,
                    resolve_target: p.resolve,
                    ops: wgpu::Operations {
                        load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: p.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(crate::pipeline::FAR_DEPTH),
                        store: if store {
                            wgpu::StoreOp::Store
                        } else {
                            wgpu::StoreOp::Discard
                        },
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            })
            .forget_lifetime();
        if let Some(r) = rect {
            pass.set_viewport(r.x as f32, r.y as f32, r.w as f32, r.h as f32, 0.0, 1.0);
            let [x, y, w, h] = r.scissor(extent);
            pass.set_scissor_rect(x, y, w, h);
        }
        if let Some(c) = rect_clear {
            pass.set_pipeline(self.pipelines.viewport_clear(&self.device, p.format, p.samples));
            pass.set_blend_constant(c);
            pass.draw(0..3, 0..1);
        }
        let target = scene_target(p.format, p.samples, p.output);
        let nodes = |r: &mut Self, pass: &mut wgpu::RenderPass<'static>, list: SlotList, orders: Orders| {
            r.draw_nodes(
                pass,
                (i, view.bind_group),
                list,
                orders,
                target,
                extent,
                viewport,
                scissor,
                None,
                replay,
            );
        };
        let restore = |pass: &mut wgpu::RenderPass<'static>| {
            let [x, y, w, h] = viewport;
            pass.set_viewport(x, y, w, h, 0.0, 1.0);
            let [x, y, w, h] = scissor;
            pass.set_scissor_rect(x, y, w, h);
        };
        if w & work::OPAQUE_PRE != 0 {
            nodes(self, &mut pass, SlotList::Opaque, Orders::BeforeBuiltins);
            restore(&mut pass);
        }
        if w & work::BETWEEN == 0 {
            self.encode_draws(&mut pass, view, view.draws.clone(), p.format, p.samples, p.output);
        } else {
            self.encode_draws(
                &mut pass,
                view,
                view.draws.start..view.opaque_end,
                p.format,
                p.samples,
                p.output,
            );
            if w & work::OPAQUE_POST != 0 {
                nodes(self, &mut pass, SlotList::Opaque, Orders::AfterBuiltins);
            }
            if w & work::SKYBOX != 0 {
                nodes(self, &mut pass, SlotList::Skybox, Orders::All);
            }
            if w & work::TRANSPARENT_PRE != 0 {
                nodes(self, &mut pass, SlotList::Transparent, Orders::BeforeBuiltins);
            }
            restore(&mut pass);
            self.encode_draws(
                &mut pass,
                view,
                view.opaque_end..view.draws.end,
                p.format,
                p.samples,
                p.output,
            );
        }
        if w & work::TRANSPARENT_POST != 0 {
            nodes(self, &mut pass, SlotList::Transparent, Orders::AfterBuiltins);
        }
        if reading && mode == ReadMode::InPass {
            nodes(self, &mut pass, SlotList::Reading, Orders::All);
        }
        if p.resolve.is_some() && (rect.is_some() || w != 0) {
            // wgpu's GL backend resolves MSAA with a framebuffer blit at the end of the pass,
            // and GL clips blits to the scissor rect: only the viewport (or a node's scissor)
            // would be resolved, and the rest of the target would keep its previous content.
            pass.set_scissor_rect(0, 0, extent.0, extent.1);
        }
        drop(pass);

        // The single-sample depth holding this view's depth.
        let depth_1x = if p.samples <= 1 {
            store.then(|| p.depth.clone())
        } else if resolve {
            let resolved = resolved.expect("can_resolve");
            self.encode_depth_resolve(encoder, p.depth, &resolved, p.samples, scissor);
            Some(resolved)
        } else {
            None
        };
        if scene_read && let Some(depth) = &depth_1x {
            let attached = mode != ReadMode::Sampled && self.frame_graphics.sample_attached_depth;
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("space3d scene read"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: p.single,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    // Read-only (no depth ops): tested by hardware and sampled in group 1.
                    depth_stencil_attachment: attached.then_some(wgpu::RenderPassDepthStencilAttachment {
                        view: depth,
                        depth_ops: None,
                        stencil_ops: None,
                    }),
                    timestamp_writes: self.timer.render("scene_read", camera),
                    ..Default::default()
                })
                .forget_lifetime();
            let target = read_target(p.format, p.output, attached);
            self.draw_nodes(
                &mut pass,
                (i, view.bind_group),
                SlotList::Reading,
                Orders::All,
                target,
                extent,
                viewport,
                scissor,
                Some(depth),
                replay,
            );
            drop(pass);
            self.stats.scene_read_passes += 1;
            self.stats.render_passes += 1;
        }
        depth_1x
    }

    /// Resolve a multisampled depth (the nearest of its samples) into `resolved`, within
    /// `scissor` (graphics spec §1.6).
    fn encode_depth_resolve(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        depth: &wgpu::TextureView,
        resolved: &wgpu::TextureView,
        samples: u32,
        scissor: [u32; 4],
    ) {
        let Renderer {
            device,
            pipelines,
            scene_inputs,
            stats,
            timer,
            ..
        } = self;
        let (pipeline, bgl) = pipelines.depth_resolve(device, samples);
        let bind_group = scene_inputs.resolve(device, bgl, depth);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("space3d depth resolve"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: resolved,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(crate::pipeline::FAR_DEPTH),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: timer.render("depth_resolve", None),
            ..Default::default()
        });
        let [x, y, w, h] = scissor;
        pass.set_scissor_rect(x, y, w, h);
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, bind_group, &[]);
        pass.draw(0..3, 0..1);
        stats.depth_resolves += 1;
        stats.render_passes += 1;
        stats.fullscreen_passes += 1;
    }

    /// The Distortion pass of post group `pg` (graphics spec §1.8): its settings camera's
    /// Distortion slots into the group's distortion buffer, cleared to 0, with the view's
    /// single-sample depth sampled when there is one.
    pub(super) fn encode_distortion(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        i: usize,
        bind_group: usize,
        pg: usize,
        depth: Option<&wgpu::TextureView>,
        replay: bool,
    ) {
        let camera = self.frame.plan.cameras[self.frame.plan.post_groups[pg].camera].id;
        let Some((buffer, size, _)) = self.post.distortion_view(camera) else {
            return;
        };
        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("space3d distortion"),
                timestamp_writes: self.timer.render("distortion", Some(camera)),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &buffer,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            })
            .forget_lifetime();
        let viewport = [0.0, 0.0, size.0 as f32, size.1 as f32];
        let scissor = [0, 0, size.0, size.1];
        self.draw_nodes(
            &mut pass,
            (i, bind_group),
            SlotList::Distortion,
            Orders::All,
            distortion_target(depth.is_some()),
            size,
            viewport,
            scissor,
            depth,
            replay,
        );
        drop(pass);
        self.stats.distortion_passes += 1;
        self.stats.render_passes += 1;
    }

    /// Record the node slots of `list` with work in view `i` (group 0: its bind group
    /// `bind_group`) into `pass` (see [`crate::frame::NodeCache::draw`]), with scene depth `depth`
    /// bound in group 1 (the far dummy without).
    #[allow(clippy::too_many_arguments)]
    fn draw_nodes(
        &mut self,
        pass: &mut wgpu::RenderPass<'static>,
        (i, bind_group): (usize, usize),
        list: SlotList,
        orders: Orders,
        target: PassTarget,
        target_size: (u32, u32),
        viewport: [f32; 4],
        scissor: [u32; 4],
        depth: Option<&wgpu::TextureView>,
        replay: bool,
    ) {
        let Renderer {
            device,
            frame: f,
            nodes,
            scene_inputs,
            layouts,
            stats,
            ..
        } = self;
        let n = nodes.len();
        let Some(view_bind_group) = f.view_bind_group(bind_group) else {
            return;
        };
        let (scene_bind_group, scene_depth) = match depth {
            Some(view) => {
                let (bg, generation) = scene_inputs.with_depth(device, layouts, view);
                let depth = SceneDepthRef::from(crate::node::SceneDepthRefInit {
                    view,
                    size: extent(view),
                    generation,
                });
                (bg, Some(depth))
            }
            None => (&scene_inputs.none, None),
        };
        let frame = replay_info(f.info, replay);
        let np = NodePass {
            device,
            view: &f.view_infos[i],
            masks: &f.node_masks[i * n..(i + 1) * n],
            target,
            target_size,
            view_bind_group,
            scene_bind_group,
            scene_depth,
            frame,
            viewport,
            scissor,
        };
        stats.node_draws += nodes.draw(pass, list, orders, &np);
    }

    /// HdrScene overlays (graphics spec §1.5), after the last primary scene view `i`: each
    /// overlay's `prepare_scene` and `prepare`, then one single-sample pass (no depth, `Load`)
    /// into `hdr.target` with every overlay's `render`, viewport and scissor reset per overlay.
    pub(super) fn encode_hdr_scene_overlays(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        i: usize,
        hdr: &HdrScenePass<'_>,
    ) {
        if !self.overlays.has_stage(OverlayStage::HdrScene) {
            return;
        }
        let Renderer {
            device,
            queue,
            frame: f,
            overlays,
            scene_inputs,
            layouts,
            stats,
            timer,
            ..
        } = self;
        let Some(view_bind_group) = f.view_bind_group(hdr.bind_group) else {
            return;
        };
        let info = &f.view_infos[i];
        let size = extent(hdr.target);
        let (scene_bind_group, scene_depth) = match &hdr.depth {
            Some(view) => {
                let (bg, generation) = scene_inputs.with_depth(device, layouts, view);
                let depth = SceneDepthRef::from(crate::node::SceneDepthRefInit {
                    view,
                    size: extent(view),
                    generation,
                });
                (bg, Some(depth))
            }
            None => (&scene_inputs.none, None),
        };
        let (exposure, tonemapper) = if hdr.output == OutputEncoding::Tonemapped {
            (info.exposure, info.tonemapper)
        } else {
            (1.0, Tonemapper::None)
        };
        let target = OverlayTarget {
            size,
            format: hdr.format,
            scale_factor: overlays.scale_factor() * hdr.scale,
            kind: hdr.kind,
        };
        for (overlay, stage, reads) in overlays.iter() {
            if stage != OverlayStage::HdrScene {
                continue;
            }
            let scene = OverlaySceneInit {
                view: info,
                mode: hdr.mode,
                output: hdr.output,
                exposure,
                tonemapper,
                scene_depth: scene_depth.filter(|_| reads.contains(SceneReads::DEPTH)),
                view_bind_group,
                scene_bind_group,
                layouts,
            }
            .into();
            let mut o = lock_overlay(overlay);
            o.prepare_scene(&scene);
            o.prepare(device, queue, encoder, &target);
        }
        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("space3d overlays (hdr scene)"),
                timestamp_writes: timer.render("overlays.hdr", None),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: hdr.target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            })
            .forget_lifetime();
        let (w, h) = size;
        for (overlay, stage, _) in overlays.iter() {
            if stage != OverlayStage::HdrScene {
                continue;
            }
            pass.set_viewport(0.0, 0.0, w as f32, h as f32, 0.0, 1.0);
            pass.set_scissor_rect(0, 0, w, h);
            lock_overlay(overlay).render(&mut pass, &target);
        }
        drop(pass);
        stats.render_passes += 1;
    }
}
