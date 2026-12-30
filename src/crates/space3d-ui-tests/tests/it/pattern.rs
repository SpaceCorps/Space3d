//! A GPU for a test, and a texture of known bytes on it.

use space3d_render::wgpu;
use space3d_render::{Renderer, RendererConfig};

/// A headless renderer on one of `backends` (the platform's default for `None`), or `None`
/// without such an adapter: the test is then skipped.
pub fn gpu(width: u32, height: u32, backends: Option<wgpu::Backends>) -> Option<Renderer> {
    let config = RendererConfig {
        width,
        height,
        backends,
        ..Default::default()
    };
    match pollster::block_on(Renderer::new_headless_with(config)) {
        Ok(renderer) => {
            let adapter = &renderer.capabilities().adapter;
            if backends == Some(wgpu::Backends::GL) {
                assert_eq!(adapter.backend, wgpu::Backend::Gl);
            }
            eprintln!(
                "{:?} adapter: {} ({})",
                adapter.backend, adapter.name, adapter.driver_info
            );
            Some(renderer)
        }
        Err(e) => {
            eprintln!("skipping GPU test: no adapter for {backends:?} ({e})");
            None
        }
    }
}

/// RGBA bytes with dark, mid and bright values, every value of a byte in every color channel,
/// and no symmetry from top to bottom or from left to right. `alpha` of a pixel's index.
pub fn pattern(width: u32, height: u32, alpha: impl Fn(u32) -> u8) -> Vec<u8> {
    (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .flat_map(|(x, y)| {
            let i = y * width + x;
            let byte = |v: u32| (v % 256) as u8;
            [byte(i), 255 - byte(i * 7), byte(x * 4 + y * 3), alpha(i)]
        })
        .collect()
}

/// A sampled, copyable texture of `format` (four bytes a texel) that holds `bytes`.
pub fn srgb_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    format: wgpu::TextureFormat,
    (width, height): (u32, u32),
    bytes: &[u8],
) -> wgpu::Texture {
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        texture_binding_view_dimension: None,
        label: Some("test pattern"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let layout = wgpu::TexelCopyBufferLayout {
        offset: 0,
        bytes_per_row: Some(width * 4),
        rows_per_image: None,
    };
    queue.write_texture(texture.as_image_copy(), bytes, layout, size);
    texture
}
