//! The draw that fills the linear twin of an sRGB texture: the twin holds the source's bytes,
//! alpha included. The GL backend uses it; here the default backend runs it too.

use crate::pattern::{gpu, pattern, srgb_texture};
use space3d_render::wgpu;
use space3d_ui_srgb_blit::SrgbBlit;

/// Rows of a buffer copy are 256 bytes apart: 64 texels of four bytes.
const WIDTH: u32 = 64;
const HEIGHT: u32 = 48;

fn texture(device: &wgpu::Device, format: wgpu::TextureFormat, usage: wgpu::TextureUsages) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        texture_binding_view_dimension: None,
        label: Some("test texture"),
        size: wgpu::Extent3d {
            width: WIDTH,
            height: HEIGHT,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

/// Encodes `record` and returns the bytes of `texture` after it.
fn bytes_after(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    record: impl FnOnce(&mut wgpu::CommandEncoder),
) -> Vec<u8> {
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("test readback"),
        size: u64::from(WIDTH * HEIGHT * 4),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    record(&mut encoder);
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(WIDTH * 4),
                rows_per_image: None,
            },
        },
        texture.size(),
    );
    queue.submit([encoder.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
    buffer.slice(..).get_mapped_range().expect("mapped").to_vec()
}

fn twin_holds_the_bytes(backends: Option<wgpu::Backends>) {
    let Some(renderer) = gpu(8, 8, backends) else {
        return;
    };
    let (device, queue) = (renderer.device(), renderer.queue());
    let backend = renderer.capabilities().adapter.backend;
    let mut blit = SrgbBlit::new(device);
    // The same pipeline cache of `blit` serves both formats, each more than once.
    for format in [
        wgpu::TextureFormat::Rgba8UnormSrgb,
        wgpu::TextureFormat::Bgra8UnormSrgb,
        wgpu::TextureFormat::Rgba8UnormSrgb,
    ] {
        let bytes = pattern(WIDTH, HEIGHT, |i| (i * 13 + 5) as u8);
        // Drawing from a texture needs no `COPY_SRC`.
        let usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
        let source = srgb_texture(device, queue, format, usage, (WIDTH, HEIGHT), &bytes);
        assert!(SrgbBlit::supports(&source));
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC;
        let twin = texture(device, format.remove_srgb_suffix(), usage);
        let draw = blit.draw(device, &source, &twin.create_view(&Default::default()));
        let drawn = bytes_after(device, queue, &twin, |encoder| draw.encode(encoder));
        let max = drawn.iter().zip(&bytes).map(|(a, b)| a.abs_diff(*b)).max();
        eprintln!("{backend:?} {format:?}: the twin differs from the source by at most {max:?}");
        assert_eq!(drawn.len(), bytes.len());
        assert!(drawn == bytes, "{backend:?} {format:?}: largest difference {max:?}");

        // The source changes, as a camera's target does: the same draw takes the new bytes.
        let changed: Vec<u8> = bytes.iter().map(|b| 255 - b).collect();
        let layout = wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(WIDTH * 4),
            rows_per_image: None,
        };
        queue.write_texture(source.as_image_copy(), &changed, layout, source.size());
        let drawn = bytes_after(device, queue, &twin, |encoder| draw.encode(encoder));
        assert!(drawn == changed, "{backend:?} {format:?}: after a change");
    }
    assert_eq!(renderer.gpu_error_count(), 0);
}

#[test]
fn the_twin_holds_the_source_bytes_on_the_default_backend() {
    twin_holds_the_bytes(None);
}

#[test]
fn the_twin_holds_the_source_bytes_on_the_gl_backend() {
    twin_holds_the_bytes(Some(wgpu::Backends::GL));
}

/// Mip 0 of a source with more levels is what is drawn.
#[test]
fn a_source_with_mips_gives_its_first_level() {
    for backends in [None, Some(wgpu::Backends::GL)] {
        let Some(renderer) = gpu(8, 8, backends) else {
            continue;
        };
        let (device, queue) = (renderer.device(), renderer.queue());
        let size = wgpu::Extent3d {
            width: WIDTH,
            height: HEIGHT,
            depth_or_array_layers: 1,
        };
        let source = device.create_texture(&wgpu::TextureDescriptor {
            texture_binding_view_dimension: None,
            label: Some("test mips"),
            size,
            mip_level_count: 2,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let bytes = pattern(WIDTH, HEIGHT, |i| (i * 13 + 5) as u8);
        for (mip_level, data, width, height) in [
            (0, bytes.clone(), WIDTH, HEIGHT),
            (1, vec![200; (WIDTH * HEIGHT) as usize], WIDTH / 2, HEIGHT / 2),
        ] {
            let layout = wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: None,
            };
            let to = wgpu::TexelCopyTextureInfo {
                mip_level,
                ..source.as_image_copy()
            };
            let size = wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            };
            queue.write_texture(to, &data, layout, size);
        }
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC;
        let twin = texture(device, wgpu::TextureFormat::Rgba8Unorm, usage);
        let draw = SrgbBlit::new(device).draw(device, &source, &twin.create_view(&Default::default()));
        let drawn = bytes_after(device, queue, &twin, |encoder| draw.encode(encoder));
        assert!(drawn == bytes, "{:?}", renderer.capabilities().adapter.backend);
        assert_eq!(renderer.gpu_error_count(), 0);
    }
}

#[test]
fn a_source_that_cannot_be_sampled_is_not_supported() {
    let Some(renderer) = gpu(8, 8, None) else {
        return;
    };
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let copy_only = texture(renderer.device(), format, wgpu::TextureUsages::COPY_SRC);
    assert!(!SrgbBlit::supports(&copy_only));
}
