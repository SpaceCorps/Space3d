//! HDR display output: showing highlights brighter than SDR white on a monitor that can.
//!
//! The scene is already rendered in HDR ([`crate::HdrMode`]); without this it is tonemapped into
//! 0..1 and presented in an 8-bit sRGB window. With [`HdrOutput`] asked for, and a surface and
//! display that can, the window switches to an HDR color space and:
//!
//! * frames render into a float target of the window's size, where 1.0 is **SDR white**;
//! * the composite tonemaps with the display's headroom ([`crate::Tonemapper::apply_hdr`]):
//!   the SDR look below white, highlights up to the display's peak above it;
//! * overlays after tonemapping (the UI) draw into a transparent sRGB layer of their own, so they
//!   look and blend exactly as in SDR;
//! * a last pass puts that layer over the scene and encodes the result for the surface.
//!
//! Captures ([`crate::Renderer::capture`]) stay SDR; [`crate::Renderer::capture_display_hdr_blocking`]
//! returns the frame as an HDR window would present it.

use crate::renderer::{Attachments, Renderer, SurfaceState};

pub use space3d_render_presentation::display::*;

impl SurfaceState {
    /// Switch the surface between SDR and the extended-range `hdr` color space.
    pub(crate) fn set_hdr(
        &mut self,
        device: &wgpu::Device,
        adapter: &wgpu::Adapter,
        hdr: Option<HdrSurfaceFormat>,
        msaa_samples: u32,
        msaa_depth_binding: bool,
    ) {
        if self.hdr == hdr {
            return;
        }
        let (format, view_format) = match hdr {
            Some(h) => (h.format, HDR_FORMAT),
            None => self.sdr_formats,
        };
        self.hdr = hdr;
        self.config.format = format;
        self.config.color_space = hdr.map_or(wgpu::SurfaceColorSpace::Auto, |h| h.color_space);
        self.config.view_formats = if hdr.is_none() && view_format != format {
            vec![view_format]
        } else {
            vec![]
        };
        self.view_format = view_format;
        // (an HDR frame renders into a linear float target, whatever the surface expects)
        self.manual_srgb = hdr.is_none() && !view_format.has_srgb_suffix();
        // Not presented in this configuration yet.
        self.presented = false;
        self.surface.configure(device, &self.config);
        let samples = if msaa_samples > 1
            && adapter
                .get_texture_format_features(view_format)
                .flags
                .sample_count_supported(msaa_samples)
        {
            msaa_samples
        } else {
            1
        };
        self.attachments = Attachments::new(
            device,
            self.config.width,
            self.config.height,
            samples,
            view_format,
            false,
            msaa_depth_binding,
        );
    }
}

impl Renderer {
    /// Supply the native display capability query when the graphics API does not expose it.
    pub fn set_hdr_display_query(&mut self, query: fn() -> wgpu::DisplayHdrInfo) {
        self.hdr.display_query = Some(query);
        self.hdr.forget_surface();
    }

    /// Before a frame is planned: read [`HdrOutput`], look at the display and switch the window
    /// between SDR and HDR. Costs nothing while the output is off.
    pub(crate) fn update_display(&mut self, output: HdrOutput, res: Option<&mut HdrCalibration>) {
        let window = self.surface.as_ref().map(|s| (&s.surface, &self.adapter));
        let format = self.hdr.update(output, res, self.frame_index, window);
        let Some(s) = &mut self.surface else {
            return;
        };
        s.set_hdr(
            &self.device,
            &self.adapter,
            format,
            self.config.msaa_samples,
            self.graphics.msaa_depth_resolve,
        );
        if !self.hdr.plan.active {
            self.hdr.release_targets();
        }
    }

    /// What the window presents, and whether it could present HDR (for settings screens). The
    /// surface and the display are queried here, so call it when showing them, not every frame.
    /// On Apple platforms call it on the main thread.
    pub fn hdr_status(&self) -> HdrStatus {
        let Some(s) = &self.surface else {
            return HdrStatus::default();
        };
        self.hdr.status(&s.surface, &self.adapter, s.hdr.is_some())
    }

    /// Put the overlay layer `ui` over the float frame `scene` and write the result to `output`.
    pub(crate) fn encode_present(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        (scene, ui): (&wgpu::TextureView, &wgpu::TextureView),
        output: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        params: PresentParams,
    ) {
        let presenter = self.hdr.presenter(&self.device);
        let timestamps = self.timer.render("hdr present", None);
        presenter.encode(
            &self.device,
            &self.queue,
            encoder,
            scene,
            ui,
            output,
            format,
            params,
            timestamps,
        );
    }
}
