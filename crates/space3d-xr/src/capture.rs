//! Blocking readback of the eye targets (native): tests, golden screenshots, the example's
//! PNG output. Never call it in a frame of a running XR app: it waits for the GPU.

use crate::XrEyeTargets;
use space3d_core::{App, ImageData};
use space3d_render::{RenderAssets, Renderer};

/// Read back a texture (`Rgba8Unorm`/`Rgba8UnormSrgb`, `COPY_SRC`) as RGBA8, waiting for the
/// GPU. `None` for other formats or a failed map.
pub fn capture_texture(renderer: &Renderer, texture: &wgpu::Texture) -> Option<ImageData> {
    if !matches!(
        texture.format(),
        wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb
    ) {
        return None;
    }
    let (device, queue) = (renderer.device(), renderer.queue());
    let (w, h) = (texture.width(), texture.height());
    let row = (w * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("space3d xr capture"),
        size: (row * h) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(h),
            },
        },
        texture.size(),
    );
    queue.submit([encoder.finish()]);
    let slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
    rx.recv().ok()?.ok()?;
    let data = slice.get_mapped_range().ok()?;
    let mut pixels = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h as usize {
        let start = y * row as usize;
        pixels.extend_from_slice(&data[start..start + (w * 4) as usize]);
    }
    drop(data);
    buffer.unmap();
    Some(ImageData {
        width: w,
        height: h,
        pixels,
    })
}

/// The left and right eye images of the last rendered frame (`None` without a renderer, eye
/// targets, or before the first frame rendered them).
pub fn capture_eyes(app: &App) -> Option<[ImageData; 2]> {
    let targets = app.resources.get::<XrEyeTargets>()?;
    let assets = app.resources.get::<RenderAssets>()?;
    let renderer = app.resources.get::<Renderer>()?;
    let left = capture_texture(renderer, &assets.render_target_texture(targets.targets[0])?)?;
    let right = capture_texture(renderer, &assets.render_target_texture(targets.targets[1])?)?;
    Some([left, right])
}
