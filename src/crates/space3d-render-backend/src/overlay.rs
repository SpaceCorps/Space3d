//! Render overlays: let other crates draw **after the 3D scene into the final color target**.
//!
//! An overlay (the egui UI of `space3d-ui`, debug gizmos, a custom HUD...) implements
//! [`RenderOverlay`] and is registered in the [`RenderOverlays`] resource with a priority.
//! Every frame the renderer:
//!
//! 1. records the 3D views as usual (MSAA is resolved first),
//! 2. calls [`RenderOverlay::prepare`] on every overlay (ascending priority) with the frame's
//!    command encoder — upload buffers/textures here,
//! 3. opens **one** single-sample render pass on the final target (`LoadOp::Load`, no depth)
//!    and calls [`RenderOverlay::render`] on every overlay in the same order.
//!
//! The final target is the window surface when windowed, and the offscreen capture target when
//! headless — so overlays show up in [`crate::Renderer::capture`] / [`crate::render_to_image`]
//! screenshots. For windowed captures the renderer re-records the primary views into the
//! offscreen target and runs the overlays again with [`OverlayTargetKind::Capture`] (possibly
//! with a different texture format than the surface — overlays must handle both).
//!
//! When no camera draws to the primary target this frame, the headless target is cleared to
//! opaque black before the overlays run (the surface is cleared by the renderer already), so
//! UI-only apps never show stale pixels.
//!
//! That is the default stage, [`OverlayStage::AfterTonemap`]. An overlay returning
//! [`OverlayStage::HdrScene`] from [`RenderOverlay::stage`] draws into the primary target's scene
//! color instead — after its last scene view, before post (exposure, bloom, tonemapping), in the
//! encoding [`OverlayScene::output`] names — or, in Direct mode (no post camera), into the target
//! before every `AfterTonemap` overlay. See graphics spec §1.5 and `src/docs/graphics/frame.md`
//! ("Overlay stages", with the migration of an additive overlay).
//!
//! Overlays are shared as `Arc<Mutex<dyn RenderOverlay>>` ([`SharedOverlay`]): the owner keeps a
//! typed handle (returned by [`RenderOverlays::insert`]) to feed per-frame data, and the
//! renderer keeps a snapshot of the list so windowed captures can replay it.
//!
//! ```no_run
//! use space3d_render_backend::*;
//! struct Hud;
//! impl RenderOverlay for Hud {
//!     fn prepare(&mut self, _: &wgpu::Device, _: &wgpu::Queue, _: &mut wgpu::CommandEncoder, _: &OverlayTarget) {}
//!     fn render(&self, pass: &mut wgpu::RenderPass<'static>, target: &OverlayTarget) {
//!         // pass.set_pipeline(...); pass.draw(0..3, 0..1);
//!         let _ = (pass, target);
//!     }
//! }
//! let mut app = space3d_core::App::new();
//! app.add_plugin(RenderPlugin::default());
//! let hud = app.resources.expect_mut::<RenderOverlays>().insert("hud", 100, Hud);
//! # let _ = hud;
//! ```

use crate::renderer::Renderer;
pub use space3d_render_presentation::overlay::*;

impl Renderer {
    /// Overlays of a regular frame: surface when windowed, offscreen target when headless.
    /// Called after every view of the frame is encoded (overlays draw on top of them).
    pub(crate) fn encode_frame_overlays(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        surface_view: Option<&wgpu::TextureView>,
    ) {
        if !self.overlays.has_stage(OverlayStage::AfterTonemap) {
            return;
        }
        match (&self.surface, surface_view) {
            (Some(s), Some(view)) => {
                let target = surface_target(&s.config, s.view_format, self.overlays.scale_factor());
                // The renderer already cleared the surface if no camera drew to it.
                self.encode_overlays(encoder, view, &target, None);
            }
            // Surface frame unavailable (minimized/occluded): nothing to draw into.
            (Some(_), None) => {}
            (None, _) if self.presents_to_window() => {}
            (None, _) => self.encode_offscreen_overlays(encoder, OverlayTargetKind::Offscreen),
        }
    }

    /// Overlays replayed into the offscreen target for a windowed capture. They run after the
    /// replayed views ([`Renderer::encode_capture_replay`]): drawn before them, the re-recorded
    /// scene would paint over them.
    pub(crate) fn encode_capture_overlays(&mut self, encoder: &mut wgpu::CommandEncoder) {
        if self.overlays.has_stage(OverlayStage::AfterTonemap) {
            self.encode_offscreen_overlays(encoder, OverlayTargetKind::Capture);
        }
    }

    fn encode_offscreen_overlays(&mut self, encoder: &mut wgpu::CommandEncoder, kind: OverlayTargetKind) {
        let Some(view) = self.offscreen.color_view.clone() else {
            return;
        };
        let target = OverlayTarget {
            size: (self.offscreen.width, self.offscreen.height),
            format: self.offscreen.format,
            scale_factor: self.overlays.scale_factor(),
            kind,
        };
        let clear = (!self.frame.has_primary_view()).then_some(wgpu::Color::BLACK);
        self.encode_overlays(encoder, &view, &target, clear);
    }

    /// The `AfterTonemap` overlays of an HDR frame (or of its capture), into a transparent layer
    /// of `size` that the present pass puts over the frame. `false`, with nothing recorded, when
    /// there are none.
    pub(crate) fn encode_overlay_layer(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        layer: &wgpu::TextureView,
        size: (u32, u32),
        kind: OverlayTargetKind,
    ) -> bool {
        if !self.overlays.has_stage(OverlayStage::AfterTonemap) {
            return false;
        }
        let target = OverlayTarget {
            size,
            format: crate::display::UI_FORMAT,
            scale_factor: self.overlays.scale_factor(),
            kind,
        };
        self.encode_overlays(encoder, layer, &target, Some(wgpu::Color::TRANSPARENT));
        true
    }

    fn encode_overlays(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        target: &OverlayTarget,
        clear: Option<wgpu::Color>,
    ) {
        for (overlay, stage, _) in self.overlays.iter() {
            if stage == OverlayStage::AfterTonemap {
                lock_overlay(overlay).prepare(&self.device, &self.queue, encoder, target);
            }
        }
        let load = clear.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear);
        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("space3d overlays"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                timestamp_writes: self.timer.render("overlays", None),
                ..Default::default()
            })
            .forget_lifetime();
        let (w, h) = target.size;
        for (overlay, stage, _) in self.overlays.iter() {
            if stage != OverlayStage::AfterTonemap {
                continue;
            }
            pass.set_viewport(0.0, 0.0, w as f32, h as f32, 0.0, 1.0);
            pass.set_scissor_rect(0, 0, w, h);
            lock_overlay(overlay).render(&mut pass, target);
        }
    }
}
