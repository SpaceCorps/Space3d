//! Record texture copies and decode their mapped buffers.
//! Callers retain the renderer, frame replay logic and device polling policy.

use space3d_core::ImageData;
use space3d_gpu::gpu::align_up;

/// Append the offscreen RGBA copy and report validation errors with the submitted frame.
pub fn submit_sdr(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    mut encoder: wgpu::CommandEncoder,
    color: &wgpu::Texture,
    (w, h): (u32, u32),
    scope: wgpu::ErrorScopeGuard,
) -> (
    CaptureReadback,
    MapReceiver,
    Option<wgpu::SubmissionIndex>,
    impl Future<Output = Option<String>> + use<>,
) {
    let padded = align_up(w as u64 * 4, wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as u64);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("space3d capture readback"),
        size: padded * h as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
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
    let submission = queue.submit([encoder.finish()]);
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

/// Copy `texture` into a `MAP_READ` buffer at the end of `encoder` and submit it; `scope` is
/// the validation error scope around the commands.
pub fn submit_hdr(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    mut encoder: wgpu::CommandEncoder,
    texture: &wgpu::Texture,
    scope: wgpu::ErrorScopeGuard,
) -> HdrSubmission {
    let format = texture.format();
    let (w, h) = (texture.width(), texture.height());
    let texel = format.block_copy_size(None).unwrap_or(4) as u64;
    let padded = align_up(w as u64 * texel, wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as u64);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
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
    let submission = queue.submit([encoder.finish()]);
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

/// Receives the result of a capture buffer's mapping.
pub type MapReceiver = futures::channel::oneshot::Receiver<Result<(), wgpu::BufferAsyncError>>;

/// A submitted float readback: the buffer, its mapping result, the submission and the
/// validation error of its commands, if any.
pub type HdrSubmission = (SceneReadback, MapReceiver, Option<wgpu::SubmissionIndex>, ScopeError);

/// What an error scope answers: native backends resolve it immediately, the browser later.
#[cfg(not(target_arch = "wasm32"))]
pub type ScopeError = std::future::Ready<Option<String>>;
#[cfg(target_arch = "wasm32")]
pub type ScopeError = std::pin::Pin<Box<dyn Future<Output = Option<String>>>>;

/// A submitted capture copy: `MAP_READ` buffer with rows padded to `padded` bytes.
pub struct CaptureReadback {
    buffer: wgpu::Buffer,
    size: (u32, u32),
    padded: u64,
}

impl CaptureReadback {
    /// Strip the row padding of the mapped buffer (`Err(())`: the callback was dropped).
    pub fn read(self, mapped: Result<Result<(), wgpu::BufferAsyncError>, ()>) -> Result<ImageData, String> {
        mapped
            .map_err(|()| "map callback dropped".to_owned())?
            .map_err(|e| e.to_string())?;
        let (w, h) = self.size;
        let view = self.buffer.slice(..).get_mapped_range().map_err(|e| format!("{e:?}"))?;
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
pub struct SceneReadback {
    buffer: wgpu::Buffer,
    size: (u32, u32),
    padded: u64,
    format: wgpu::TextureFormat,
}

impl SceneReadback {
    /// Decode the mapped rows into linear float RGBA.
    pub fn read(
        self,
        mapped: Result<Result<(), wgpu::BufferAsyncError>, ()>,
    ) -> Result<space3d_core::HdrImageData, String> {
        mapped
            .map_err(|()| "map callback dropped".to_owned())?
            .map_err(|e| e.to_string())?;
        let (w, h) = self.size;
        let view = self.buffer.slice(..).get_mapped_range().map_err(|e| format!("{e:?}"))?;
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
fn decode_texel(format: wgpu::TextureFormat, p: &[u8]) -> [f32; 4] {
    use space3d_instance_layout::f16_to_f32;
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
            let c = |i: usize| space3d_render_data::components::srgb_to_linear(p[i] as f32 / 255.0);
            [c(0), c(1), c(2), p[3] as f32 / 255.0]
        }
        _ => [0, 1, 2, 3].map(|i| p[i] as f32 / 255.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn float_and_linear_byte_colour_preserve_alpha() {
        let values = [-0.5_f32, 0.125, 64.0, 0.375];
        let packed = values.into_iter().flat_map(f32::to_le_bytes).collect::<Vec<_>>();
        assert_eq!(decode_texel(wgpu::TextureFormat::Rgba32Float, &packed), values);
        assert_eq!(
            decode_texel(wgpu::TextureFormat::Rgba8Unorm, &[0, 51, 255, 102]),
            [0.0, 0.2, 1.0, 0.4]
        );
    }

    #[test]
    fn scene_texels_decode() {
        use space3d_instance_layout::f32_to_f16;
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
