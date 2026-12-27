//! SDR, scene HDR and display HDR capture submission and readback.

use super::{Attachments, RenderError, Renderer};
use space3d_core::ImageData;
use space3d_render_readback::capture::{CaptureReadback, HdrSubmission, MapReceiver, submit_hdr, submit_sdr};
use space3d_tasks::Task;

impl Renderer {
    /// Read back the primary target of the last rendered frame as sRGB RGBA8.
    ///
    /// Headless: copies the offscreen target. Windowed: re-renders the last frame's primary
    /// views into the offscreen target first (surface textures are not readable). A
    /// post-processed primary target composites its persisted scene color again, and also
    /// re-renders its scene views when the frame skipped them (no surface texture: occluded or
    /// minimized window).
    /// Poll the returned task from a system, `.block()` it in tests, or `.wait().await` it.
    ///
    /// Never blocks: on native a background task resolves it with non-blocking device polls
    /// (each frame's own poll resolves it too). A blocking `device.poll` would hold wgpu's
    /// device-wide snatch lock for the whole GPU wait, stalling `queue.present` and buffer
    /// destruction on the main thread until the GPU caught up.
    pub fn capture(&mut self) -> Task<Result<ImageData, RenderError>> {
        #[cfg_attr(target_arch = "wasm32", allow(unused_mut))]
        let (readback, mut rx, _, error) = self.submit_capture();
        #[cfg(not(target_arch = "wasm32"))]
        {
            let device = self.device.clone();
            space3d_tasks::spawn(async move {
                if let Some(e) = error.await {
                    return Err(RenderError::Capture(e));
                }
                let mapped = loop {
                    let _ = device.poll(wgpu::PollType::Poll);
                    match rx.try_recv() {
                        Ok(Some(r)) => break Ok(r),
                        Ok(None) => tokio::time::sleep(std::time::Duration::from_millis(1)).await,
                        Err(_) => break Err(()),
                    }
                };
                readback.read(mapped).map_err(RenderError::Capture)
            })
        }
        #[cfg(target_arch = "wasm32")]
        {
            // The browser (WebGPU) or the per-frame device poll (WebGL) resolves the mapping.
            space3d_tasks::spawn(async move {
                if let Some(e) = error.await {
                    return Err(RenderError::Capture(e));
                }
                readback.read(rx.await.map_err(|_| ())).map_err(RenderError::Capture)
            })
        }
    }

    /// Record and submit the copy of the offscreen target into a `MAP_READ` buffer; returns
    /// the readback, the mapping result channel, the submission and the validation error of
    /// the capture's commands, if any.
    ///
    /// The capture runs inside an error scope: its failures are the capture's result, not
    /// uncaptured errors (which panic in debug builds). This matters once the device is lost —
    /// after `destroy` the device-lost callback only fires when in-flight work has finished,
    /// and until then mapping the (invalid) readback buffer is an error.
    fn submit_capture(
        &mut self,
    ) -> (
        CaptureReadback,
        MapReceiver,
        Option<wgpu::SubmissionIndex>,
        impl Future<Output = Option<String>> + use<>,
    ) {
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("space3d capture"),
        });
        if self.capture_replays() {
            self.encode_capture_replay(&mut encoder);
        }
        submit_sdr(
            &self.device,
            &self.queue,
            encoder,
            self.offscreen.color.as_ref().expect("offscreen color"),
            (self.offscreen.width, self.offscreen.height),
            scope,
        )
    }

    /// [`Self::capture`] and wait for the result on the calling thread (tests/tools only;
    /// never from a system).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn capture_blocking(&mut self) -> Result<ImageData, RenderError> {
        let (readback, mut rx, submission, error) = self.submit_capture();
        if let Some(e) = futures::FutureExt::now_or_never(error).flatten() {
            return Err(RenderError::Capture(e));
        }
        let mapped = loop {
            match rx.try_recv() {
                Ok(Some(r)) => break Ok(r),
                Ok(None) => {}
                Err(_) => break Err(()),
            }
            let waited = self.device.poll(wgpu::PollType::Wait {
                submission_index: submission.clone(),
                timeout: None,
            });
            if waited.is_err() {
                // Device lost: the callback has fired with an error by now, or never will.
                break rx.try_recv().ok().flatten().ok_or(());
            }
        };
        readback.read(mapped).map_err(RenderError::Capture)
    }

    /// The primary target group's scene color `S` of the last frame — after `HdrScene`
    /// overlays, before post (graphics spec §1.10) — as linear float pixels: `Rgba16Float`
    /// as stored, `Rg11b10Ufloat` with alpha 1, the Ldr fallback's `Rgba8UnormSrgb` decoded.
    /// `Err(RenderError::Capture)` when the primary group rendered in Direct mode (no post
    /// camera and render scale 1): there is no scene texture — or when the last frame had no
    /// primary view. A window whose last frame got no surface texture (occluded, minimized;
    /// always so in background mode on macOS) skipped its scene views: they are rendered into
    /// `S` first, like [`Self::capture`]'s replay does. For tests and tools; never blocks.
    pub fn capture_scene_hdr(&mut self) -> Task<Result<space3d_core::HdrImageData, RenderError>> {
        let submitted = self.submit_scene_capture();
        self.spawn_hdr_readback(submitted)
    }

    /// The last frame as an HDR window presents it, overlays included, as linear float pixels in
    /// which 1.0 is SDR white and highlights go up to the headroom of [`crate::HdrOutput`] (1.0
    /// with the output off, or when the window is in SDR). A headless renderer takes the
    /// headroom from the output's `peak_nits` / `paper_white_nits`. Like [`Self::capture`] it
    /// re-records the frame's primary views, and it never blocks.
    pub fn capture_display_hdr(&mut self) -> Task<Result<space3d_core::HdrImageData, RenderError>> {
        let submitted = self.submit_display_capture(false);
        self.spawn_hdr_readback(submitted)
    }

    /// Wait for a submitted float readback on a background task.
    fn spawn_hdr_readback(
        &self,
        submitted: Result<HdrSubmission, RenderError>,
    ) -> Task<Result<space3d_core::HdrImageData, RenderError>> {
        #[cfg(not(target_arch = "wasm32"))]
        let device = self.device.clone();
        space3d_tasks::spawn(async move {
            #[cfg_attr(target_arch = "wasm32", allow(unused_mut))]
            let (readback, mut rx, _, error) = submitted?;
            if let Some(e) = error.await {
                return Err(RenderError::Capture(e));
            }
            #[cfg(not(target_arch = "wasm32"))]
            let mapped = loop {
                let _ = device.poll(wgpu::PollType::Poll);
                match rx.try_recv() {
                    Ok(Some(r)) => break Ok(r),
                    Ok(None) => tokio::time::sleep(std::time::Duration::from_millis(1)).await,
                    Err(_) => break Err(()),
                }
            };
            #[cfg(target_arch = "wasm32")]
            let mapped = rx.await.map_err(|_| ());
            readback.read(mapped).map_err(RenderError::Capture)
        })
    }

    /// [`Self::capture_scene_hdr`], waiting on the calling thread (tests and tools only).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn capture_scene_hdr_blocking(&mut self) -> Result<space3d_core::HdrImageData, RenderError> {
        let submitted = self.submit_scene_capture()?;
        self.wait_hdr_readback(submitted)
    }

    /// [`Self::capture_display_hdr`], waiting on the calling thread (tests and tools only).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn capture_display_hdr_blocking(&mut self) -> Result<space3d_core::HdrImageData, RenderError> {
        let submitted = self.submit_display_capture(false)?;
        self.wait_hdr_readback(submitted)
    }

    /// [`Self::capture_display_hdr_blocking`] in nits: the light each pixel would give on a
    /// window that deals in nits (Windows' scRGB: the surface value times 80), channel by channel.
    /// SDR white is the output's paper white (203 unless [`crate::HdrOutput::paper_white_nits`]
    /// says otherwise) and nothing is brighter than its peak. Tests and tools only.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn capture_display_nits_blocking(&mut self) -> Result<space3d_core::HdrImageData, RenderError> {
        let submitted = self.submit_display_capture(true)?;
        let mut image = self.wait_hdr_readback(submitted)?;
        for p in &mut image.pixels {
            for c in &mut p[..3] {
                *c *= crate::display::SCRGB_NITS;
            }
        }
        Ok(image)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn wait_hdr_readback(
        &self,
        (readback, mut rx, submission, error): HdrSubmission,
    ) -> Result<space3d_core::HdrImageData, RenderError> {
        if let Some(e) = futures::FutureExt::now_or_never(error).flatten() {
            return Err(RenderError::Capture(e));
        }
        let mapped = loop {
            match rx.try_recv() {
                Ok(Some(r)) => break Ok(r),
                Ok(None) => {}
                Err(_) => break Err(()),
            }
            if self
                .device
                .poll(wgpu::PollType::Wait {
                    submission_index: submission.clone(),
                    timeout: None,
                })
                .is_err()
            {
                break rx.try_recv().ok().flatten().ok_or(());
            }
        };
        readback.read(mapped).map_err(RenderError::Capture)
    }

    /// Record and submit the copy of the primary group's `S` into a `MAP_READ` buffer (inside a
    /// validation error scope, like [`Self::submit_capture`]).
    fn submit_scene_capture(&mut self) -> Result<HdrSubmission, RenderError> {
        let primary = crate::frame::GroupTarget::Primary;
        let Some(t) = self.frame.targets.intermediate_textures(primary) else {
            return Err(RenderError::Capture(
                "the primary target rendered in Direct mode (no post camera, render scale 1): there \
                 is no scene texture"
                    .into(),
            ));
        };
        // A window whose surface texture was unavailable (occluded, minimized) skipped the scene
        // views: render them into `S` first, as a capture replay does (the windowed offscreen
        // target it also composites into only serves captures). Headless frames always render
        // them, unless the frame had no primary scene view: `S` is then an older frame's.
        let stale = t.scene_frame != self.frame_index;
        let rerender = stale && self.capture_replays() && self.frame.plan.plans_primary_scene();
        if stale && !rerender {
            return Err(RenderError::Capture(
                "the last frame rendered no primary scene view: the scene texture is stale".into(),
            ));
        }
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("space3d scene capture"),
        });
        if rerender {
            self.encode_primary_to_offscreen(&mut encoder);
        }
        let texture = self
            .frame
            .targets
            .intermediate_textures(primary)
            .expect("checked above")
            .scene
            .clone();
        Ok(submit_hdr(&self.device, &self.queue, encoder, &texture, scope))
    }

    /// Replay the last frame into a float frame and present it, unencoded, into a texture to
    /// read back: at SDR white = 1, or (`nits`) as the surface of a window that deals in nits
    /// would hold it, SDR white being the paper white's share of 80 nits.
    fn submit_display_capture(&mut self, nits: bool) -> Result<HdrSubmission, RenderError> {
        use crate::display::{HDR_FORMAT, PresentParams};
        if self.frame_index == 0 {
            return Err(RenderError::Capture("no frame has been rendered yet".into()));
        }
        let size = self.frame.last_primary_size;
        let headroom = self.hdr.plan.headroom;
        let scale = match (nits, self.hdr.plan.paper_white_nits) {
            (true, Some(paper)) => paper / crate::display::SCRGB_NITS,
            (true, None) => crate::display::DEFAULT_PAPER_WHITE_NITS / crate::display::SCRGB_NITS,
            _ => 1.0,
        };
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("space3d display capture"),
        });
        // The replay draws into the offscreen target: stand a float one in for it.
        let float = Attachments::new(
            &self.device,
            size.0,
            size.1,
            self.config.msaa_samples,
            HDR_FORMAT,
            true,
            self.graphics.msaa_depth_resolve,
        );
        let sdr = std::mem::replace(&mut self.offscreen, float);
        self.encode_primary_to_offscreen(&mut encoder);
        let frame = std::mem::replace(&mut self.offscreen, sdr);
        let frame_view = frame.color_view.clone().expect("offscreen color");
        // Overlays into their own layer and over the frame, as a window shows them.
        let size = (frame.width, frame.height);
        let ui_view = crate::display::frame_texture(
            &self.device,
            size,
            "space3d display capture overlays",
            crate::display::UI_FORMAT,
        );
        let kind = crate::overlay::OverlayTargetKind::Capture;
        let ui = self.encode_overlay_layer(&mut encoder, &ui_view, size, kind);
        let output = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("space3d display capture"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HDR_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = output.create_view(&Default::default());
        self.encode_present(
            &mut encoder,
            (&frame_view, &ui_view),
            &view,
            HDR_FORMAT,
            PresentParams {
                scale,
                headroom,
                color_space: wgpu::SurfaceColorSpace::ExtendedSrgbLinear,
                ui,
                patches: self.hdr.patch_list(),
            },
        );
        Ok(submit_hdr(&self.device, &self.queue, encoder, &output, scope))
    }
}
