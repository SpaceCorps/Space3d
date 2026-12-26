//! Surface configuration, target resize and MSAA changes.

use super::{Attachments, RenderError, Renderer, SurfaceState, surface_formats, target_size};
use crate::pipeline::OFFSCREEN_FORMAT;

impl Renderer {
    pub(super) fn configure_surface(&mut self, surface: wgpu::Surface<'static>) -> Result<(), RenderError> {
        let caps = surface.get_capabilities(&self.adapter);
        let view_formats_supported = self
            .adapter
            .get_downlevel_capabilities()
            .flags
            .contains(wgpu::DownlevelFlags::SURFACE_VIEW_FORMATS);
        let Some((format, view_format)) = surface_formats(&caps.formats, view_formats_supported) else {
            return Err(RenderError::Surface("surface not supported by adapter".into()));
        };
        let present_mode = if self.config.vsync {
            wgpu::PresentMode::AutoVsync
        } else {
            wgpu::PresentMode::AutoNoVsync
        };
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: self.config.width,
            height: self.config.height,
            present_mode,
            desired_maximum_frame_latency: 2,
            alpha_mode: caps
                .alpha_modes
                .first()
                .copied()
                .unwrap_or(wgpu::CompositeAlphaMode::Auto),
            view_formats: if view_format != format {
                vec![view_format]
            } else {
                vec![]
            },
        };
        surface.configure(&self.device, &config);
        let samples = if self.config.msaa_samples > 1
            && self
                .adapter
                .get_texture_format_features(view_format)
                .flags
                .sample_count_supported(self.config.msaa_samples)
        {
            self.config.msaa_samples
        } else {
            1
        };
        // The MSAA and depth attachments are separate textures: they use the view format.
        let attachments = Attachments::new(
            &self.device,
            config.width,
            config.height,
            samples,
            view_format,
            false,
            self.graphics.msaa_depth_resolve,
        );
        self.surface = Some(SurfaceState {
            surface,
            view_format,
            manual_srgb: !view_format.has_srgb_suffix(),
            config,
            attachments,
            presented: false,
            sdr_formats: (format, view_format),
            hdr: None,
        });
        // The next frame switches the new surface to HDR again where it should.
        self.hdr.forget_surface();
        self.hdr.plan = crate::display::DisplayPlan::SDR;
        Ok(())
    }

    /// Attach (or replace) the presentation surface — e.g. on Android/iOS resume.
    pub fn set_surface(&mut self, target: impl Into<wgpu::SurfaceTarget<'static>>) -> Result<(), RenderError> {
        let surface = self
            .instance
            .create_surface(target)
            .map_err(|e| RenderError::Surface(e.to_string()))?;
        if !self.adapter.is_surface_supported(&surface) {
            return Err(RenderError::Surface("adapter cannot present to this surface".into()));
        }
        self.configure_surface(surface)
    }

    /// Drop the presentation surface (Android suspend). Rendering continues offscreen.
    pub fn remove_surface(&mut self) {
        self.surface = None;
    }

    /// Whether a presentation surface is attached.
    pub fn has_surface(&self) -> bool {
        self.surface.is_some()
    }

    /// Resize the primary target. The window surface is reconfigured now; the headless
    /// offscreen target is reallocated by the next frame, so [`Self::capture`] until then
    /// still returns the last rendered frame. Each side is clamped to the device's
    /// `max_texture_dimension_2d` (see [`Self::size`]).
    pub fn resize(&mut self, width: u32, height: u32) {
        let (width, height) = target_size(width, height, self.device.limits().max_texture_dimension_2d);
        self.config.width = width;
        self.config.height = height;
        if let Some(s) = &mut self.surface {
            s.config.width = width;
            s.config.height = height;
            s.surface.configure(&self.device, &s.config);
            s.attachments = Attachments::new(
                &self.device,
                width,
                height,
                s.attachments.samples,
                s.view_format,
                false,
                self.graphics.msaa_depth_resolve,
            );
        }
    }

    /// Headless: (re)allocate the offscreen target to the configured size and sample count.
    /// Called at the start of a frame, never between a frame and its capture.
    pub(crate) fn ensure_offscreen(&mut self) {
        let windowed = self.surface.is_some();
        // A test renderer standing in for a window whose surface is lost this frame.
        #[cfg(test)]
        let windowed = windowed || self.frame.simulate_surface_loss;
        if windowed {
            // Windowed: the offscreen target only serves captures and frames whose surface
            // was lost, which size it themselves (`size_offscreen`).
            return;
        }
        self.size_offscreen((self.config.width, self.config.height));
    }

    /// (Re)allocate the offscreen target at `size` with the configured sample count, unless it
    /// already has them.
    pub(crate) fn size_offscreen(&mut self, (w, h): (u32, u32)) {
        let (w, h, samples) = (w.max(1), h.max(1), self.config.msaa_samples);
        let a = &self.offscreen;
        if (a.width, a.height, a.samples) != (w, h, samples) {
            self.offscreen = Attachments::new(
                &self.device,
                w,
                h,
                samples,
                OFFSCREEN_FORMAT,
                true,
                self.graphics.msaa_depth_resolve,
            );
        }
    }

    /// Change MSAA sample count (1 or 4; clamped to device support). Surface attachments are
    /// recreated now, the headless offscreen target on the next frame.
    pub fn set_msaa_samples(&mut self, samples: u32) {
        let samples = if samples > 1 { self.caps.max_msaa } else { 1 };
        if samples == self.config.msaa_samples {
            return;
        }
        self.config.msaa_samples = samples;
        if let Some(s) = &mut self.surface {
            let ok = self
                .adapter
                .get_texture_format_features(s.view_format)
                .flags
                .sample_count_supported(samples);
            let samples = if ok { samples } else { 1 };
            s.attachments = Attachments::new(
                &self.device,
                s.config.width,
                s.config.height,
                samples,
                s.view_format,
                false,
                self.graphics.msaa_depth_resolve,
            );
        }
    }
}
