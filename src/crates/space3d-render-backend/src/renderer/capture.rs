//! SDR, scene HDR and display HDR capture submission and readback.

use super::{Attachments, RenderError, Renderer};
use crate::gpu::align_up;
use space3d_core::ImageData;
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
                readback.read(mapped)
            })
        }
        #[cfg(target_arch = "wasm32")]
        {
            // The browser (WebGPU) or the per-frame device poll (WebGL) resolves the mapping.
            space3d_tasks::spawn(async move {
                if let Some(e) = error.await {
                    return Err(RenderError::Capture(e));
                }
                readback.read(rx.await.map_err(|_| ()))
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
        let (w, h) = (self.offscreen.width, self.offscreen.height);
        let padded = align_up(w as u64 * 4, wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as u64);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("space3d capture readback"),
            size: padded * h as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let color = self.offscreen.color.as_ref().expect("offscreen color");
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: color,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded as u32),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        let (tx, rx) = futures::channel::oneshot::channel();
        encoder.map_buffer_on_submit(&buffer, wgpu::MapMode::Read, .., move |r| {
            let _ = tx.send(r);
        });
        let submission = self.queue.submit([encoder.finish()]);
        let error = scope.pop();
        // Native backends resolve the scope immediately; the browser answers asynchronously.
        #[cfg(not(target_arch = "wasm32"))]
        let error = std::future::ready(futures::FutureExt::now_or_never(error).flatten().map(|e| e.to_string()));
        #[cfg(target_arch = "wasm32")]
        let error = async move { error.await.map(|e| e.to_string()) };
        let readback = CaptureReadback {
            buffer,
            size: (w, h),
            padded,
        };
        (readback, rx, submission, error)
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
        readback.read(mapped)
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
            readback.read(mapped)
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
        readback.read(mapped)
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
        Ok(self.submit_hdr_readback(encoder, &texture, scope))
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
                encoded: false,
                ui,
                patches: self.hdr.patch_list(),
            },
        );
        Ok(self.submit_hdr_readback(encoder, &output, scope))
    }

    /// Copy `texture` into a `MAP_READ` buffer at the end of `encoder` and submit it; `scope` is
    /// the validation error scope around the commands.
    fn submit_hdr_readback(
        &mut self,
        mut encoder: wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        scope: wgpu::ErrorScopeGuard,
    ) -> HdrSubmission {
        let format = texture.format();
        let (w, h) = (texture.width(), texture.height());
        let texel = format.block_copy_size(None).unwrap_or(4) as u64;
        let padded = align_up(w as u64 * texel, wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as u64);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("space3d float capture readback"),
            size: padded * h as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded as u32),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        let (tx, rx) = futures::channel::oneshot::channel();
        encoder.map_buffer_on_submit(&buffer, wgpu::MapMode::Read, .., move |r| {
            let _ = tx.send(r);
        });
        let submission = self.queue.submit([encoder.finish()]);
        let error = scope.pop();
        #[cfg(not(target_arch = "wasm32"))]
        let error = std::future::ready(futures::FutureExt::now_or_never(error).flatten().map(|e| e.to_string()));
        #[cfg(target_arch = "wasm32")]
        let error: ScopeError = Box::pin(async move { error.await.map(|e| e.to_string()) });
        let readback = SceneReadback {
            buffer,
            size: (w, h),
            padded,
            format,
        };
        (readback, rx, submission, error)
    }
}

/// Receives the result of a capture buffer's mapping.
type MapReceiver = futures::channel::oneshot::Receiver<Result<(), wgpu::BufferAsyncError>>;

/// A submitted float readback: the buffer, its mapping result, the submission and the
/// validation error of its commands, if any.
type HdrSubmission = (SceneReadback, MapReceiver, Option<wgpu::SubmissionIndex>, ScopeError);

/// What an error scope answers: native backends resolve it immediately, the browser later.
#[cfg(not(target_arch = "wasm32"))]
type ScopeError = std::future::Ready<Option<String>>;
#[cfg(target_arch = "wasm32")]
type ScopeError = std::pin::Pin<Box<dyn Future<Output = Option<String>>>>;

/// A submitted capture copy: `MAP_READ` buffer with rows padded to `padded` bytes.
struct CaptureReadback {
    buffer: wgpu::Buffer,
    size: (u32, u32),
    padded: u64,
}

impl CaptureReadback {
    /// Strip the row padding of the mapped buffer (`Err(())`: the callback was dropped).
    fn read(self, mapped: Result<Result<(), wgpu::BufferAsyncError>, ()>) -> Result<ImageData, RenderError> {
        mapped
            .map_err(|()| RenderError::Capture("map callback dropped".into()))?
            .map_err(|e| RenderError::Capture(e.to_string()))?;
        let (w, h) = self.size;
        let view = self
            .buffer
            .slice(..)
            .get_mapped_range()
            .map_err(|e| RenderError::Capture(format!("{e:?}")))?;
        let row = w as usize * 4;
        let mut pixels = Vec::with_capacity(row * h as usize);
        for y in 0..h as usize {
            let start = y * self.padded as usize;
            pixels.extend_from_slice(&view[start..start + row]);
        }
        drop(view);
        self.buffer.unmap();
        Ok(ImageData {
            width: w,
            height: h,
            pixels,
        })
    }
}

/// A submitted copy of a scene texture: `MAP_READ` buffer with rows padded to `padded` bytes.
struct SceneReadback {
    buffer: wgpu::Buffer,
    size: (u32, u32),
    padded: u64,
    format: wgpu::TextureFormat,
}

impl SceneReadback {
    /// Decode the mapped rows into linear float RGBA.
    fn read(
        self,
        mapped: Result<Result<(), wgpu::BufferAsyncError>, ()>,
    ) -> Result<space3d_core::HdrImageData, RenderError> {
        mapped
            .map_err(|()| RenderError::Capture("map callback dropped".into()))?
            .map_err(|e| RenderError::Capture(e.to_string()))?;
        let (w, h) = self.size;
        let view = self
            .buffer
            .slice(..)
            .get_mapped_range()
            .map_err(|e| RenderError::Capture(format!("{e:?}")))?;
        let texel = self.format.block_copy_size(None).unwrap_or(4) as usize;
        let mut pixels = Vec::with_capacity(w as usize * h as usize);
        for y in 0..h as usize {
            let row = &view[y * self.padded as usize..][..w as usize * texel];
            for p in row.chunks_exact(texel) {
                pixels.push(decode_texel(self.format, p));
            }
        }
        drop(view);
        self.buffer.unmap();
        Ok(space3d_core::HdrImageData::new(w, h, pixels))
    }
}

/// Linear RGBA of one texel of a scene-texture format.
pub(crate) fn decode_texel(format: wgpu::TextureFormat, p: &[u8]) -> [f32; 4] {
    use crate::instance::f16_to_f32;
    match format {
        wgpu::TextureFormat::Rgba16Float => [0, 2, 4, 6].map(|i| f16_to_f32(u16::from_le_bytes([p[i], p[i + 1]]))),
        wgpu::TextureFormat::Rg11b10Ufloat => {
            let v = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
            // Unsigned floats: 5-bit exponent (bias 15), 6- or 5-bit mantissa.
            let small = |bits: u32, mantissa_bits: u32| {
                let m = bits & ((1 << mantissa_bits) - 1);
                let e = bits >> mantissa_bits;
                let scale = (1u32 << mantissa_bits) as f32;
                match e {
                    0 => m as f32 / scale * 2f32.powi(-14),
                    31 => f32::INFINITY,
                    e => 2f32.powi(e as i32 - 15) * (1.0 + m as f32 / scale),
                }
            };
            [small(v & 0x7ff, 6), small((v >> 11) & 0x7ff, 6), small(v >> 22, 5), 1.0]
        }
        wgpu::TextureFormat::Rgba32Float => {
            [0, 4, 8, 12].map(|i| f32::from_le_bytes([p[i], p[i + 1], p[i + 2], p[i + 3]]))
        }
        f if f.has_srgb_suffix() => {
            let c = |i: usize| crate::components::srgb_to_linear(p[i] as f32 / 255.0);
            [c(0), c(1), c(2), p[3] as f32 / 255.0]
        }
        _ => [0, 1, 2, 3].map(|i| p[i] as f32 / 255.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_texels_decode() {
        use crate::instance::f32_to_f16;
        let half: Vec<u8> = [8.0f32, 0.5, 0.0, 1.0]
            .iter()
            .flat_map(|v| f32_to_f16(*v).to_le_bytes())
            .collect();
        assert_eq!(
            decode_texel(wgpu::TextureFormat::Rgba16Float, &half),
            [8.0, 0.5, 0.0, 1.0]
        );
        // Rg11b10: 1.0 = exponent 15, mantissa 0; 8.0 = exponent 18; 0.5 = exponent 14.
        let packed = (15u32 << 6) | ((18u32 << 6) << 11) | ((14u32 << 5) << 22);
        assert_eq!(
            decode_texel(wgpu::TextureFormat::Rg11b10Ufloat, &packed.to_le_bytes()),
            [1.0, 8.0, 0.5, 1.0]
        );
        let srgb = decode_texel(wgpu::TextureFormat::Rgba8UnormSrgb, &[255, 0, 188, 128]);
        assert!((srgb[0] - 1.0).abs() < 1e-6 && srgb[1] == 0.0 && (srgb[2] - 0.5).abs() < 0.01);
        assert!((srgb[3] - 128.0 / 255.0).abs() < 1e-6);
    }
}
