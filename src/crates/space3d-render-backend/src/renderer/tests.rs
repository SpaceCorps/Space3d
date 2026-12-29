//! Adapter, surface and device-error tests.

use super::*;
use crate::assets::RenderAssets;
use space3d_core::MeshData;

fn renderer() -> Option<Renderer> {
    match pollster::block_on(Renderer::new_headless(16, 16)) {
        Ok(r) => Some(r),
        Err(e) => {
            eprintln!("skipping GPU test: no adapter available ({e})");
            None
        }
    }
}

/// Regression: arena growth doubled vertex and index buffers in lockstep and never looked
/// at `max_buffer_size`, so create_buffer failed validation (a panic) long before the data
/// reached the limit. Growth is now per buffer, clamped, and meshes that cannot fit are
/// reported and kept on the CPU instead.
#[test]
fn mesh_arena_respects_max_buffer_size() {
    let Some(mut r) = renderer() else { return };
    r.caps.max_buffer_size = 36 * 16_384; // 16384 vertices
    let mut assets = RenderAssets::default();
    let small: Vec<_> = (0..10).map(|_| assets.add_mesh(MeshData::cube(1.0))).collect();
    let big = assets.add_mesh(MeshData::sphere(1.0, 200, 100)); // 20301 vertices
    r.upload_assets(&mut assets);
    assert!(small.iter().all(|m| assets.is_mesh_uploaded(*m)));
    assert!(!assets.is_mesh_uploaded(big), "does not fit");
    assert!(assets.contains_mesh(big));
    let (v, i) = (
        assets.arena.vertex.as_ref().unwrap(),
        assets.arena.index.as_ref().unwrap(),
    );
    assert!(v.size() <= r.caps.max_buffer_size && i.size() <= r.caps.max_buffer_size);
    assert_eq!(v.size(), 4096 * 36, "no growth for the small meshes");

    // Index-heavy meshes grow only the index buffer.
    let fan = MeshData {
        indices: (0..9000).map(|k| k % 3).collect(),
        ..MeshData::plane(1.0)
    };
    let m = assets.add_mesh(fan);
    r.upload_assets(&mut assets);
    assert!(assets.is_mesh_uploaded(m));
    assert_eq!(assets.arena.vertex.as_ref().unwrap().size(), 4096 * 36);
    assert!(assets.arena.index.as_ref().unwrap().size() > 8192 * 4);

    // The rejected mesh fits once the limit allows it.
    r.caps.max_buffer_size = u32::MAX as u64;
    assert!(assets.update_mesh(big, MeshData::sphere(1.0, 200, 100)));
    r.upload_assets(&mut assets);
    assert!(assets.is_mesh_uploaded(big));
    assert!(small.iter().all(|m| assets.is_mesh_uploaded(*m)));
    assert_eq!(r.gpu_error_count(), 0);
}

/// Regression: browser WebGPU canvases offer no sRGB format, so the renderer encoded sRGB in
/// the shader and blending/MSAA resolves ran on encoded values (50% white over black gave
/// 128 instead of 188). It now renders through an sRGB view of the canvas texture.
#[test]
fn surfaces_without_srgb_formats_render_through_an_srgb_view() {
    use wgpu::TextureFormat as F;
    let webgpu_canvas = [F::Bgra8Unorm, F::Rgba8Unorm, F::Rgba16Float];
    assert_eq!(
        surface_formats(&webgpu_canvas, true),
        Some((F::Bgra8Unorm, F::Bgra8UnormSrgb))
    );
    // Without SURFACE_VIEW_FORMATS: in-shader encoding.
    assert_eq!(
        surface_formats(&webgpu_canvas, false),
        Some((F::Bgra8Unorm, F::Bgra8Unorm))
    );
    // Native surfaces with an sRGB format use it directly.
    assert_eq!(
        surface_formats(&[F::Bgra8Unorm, F::Bgra8UnormSrgb], true),
        Some((F::Bgra8UnormSrgb, F::Bgra8UnormSrgb))
    );
    // Formats without an sRGB twin keep in-shader encoding.
    assert_eq!(
        surface_formats(&[F::Rgba16Float], true),
        Some((F::Rgba16Float, F::Rgba16Float))
    );
    assert_eq!(surface_formats(&[], true), None);
}

/// A canvas that rejects the sRGB view format (reported as `Lost` on the web) is
/// reconfigured without it once, instead of being recreated with the same configuration
/// in a loop. Native surfaces and surfaces that already presented are recreated.
#[test]
fn rejected_srgb_view_formats_fall_back_to_shader_encoding() {
    use wgpu::TextureFormat as F;
    let mut config = wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format: F::Bgra8Unorm,
        color_space: wgpu::SurfaceColorSpace::Auto,
        width: 8,
        height: 8,
        present_mode: wgpu::PresentMode::AutoVsync,
        desired_maximum_frame_latency: 2,
        alpha_mode: wgpu::CompositeAlphaMode::Auto,
        view_formats: vec![F::Bgra8UnormSrgb],
    };
    assert!(retry_without_view_formats(true, false, &config));
    assert!(!retry_without_view_formats(true, true, &config));
    assert!(!retry_without_view_formats(false, false, &config));
    config.view_formats.clear();
    assert!(!retry_without_view_formats(true, false, &config));
}

/// Without `DownlevelFlags::BASE_VERTEX` (WebGL2, GLES < 3.2) only `CpuDirect` is offered:
/// it is the path whose direct draws emulate `base_vertex`.
#[test]
fn opengl_is_for_computers_without_a_better_graphics_driver() {
    use wgpu::DeviceType::{Cpu, DiscreteGpu, IntegratedGpu};
    let works = |kinds: &[_], software| works_without_gl(kinds.iter().copied(), software);
    assert!(works(&[IntegratedGpu, Cpu], false));
    assert!(works(&[Cpu, DiscreteGpu], false));
    // Only Windows' software adapter: an old card may have OpenGL.
    assert!(!works(&[Cpu], false));
    assert!(!works(&[], false));
    // Somebody asked for a software adapter.
    assert!(works(&[Cpu], true));
    assert!(!works(&[IntegratedGpu], true));
}

/// Its driver can crash when the program ends.
#[cfg(windows)]
#[test]
fn opengl_stays_closed_when_it_is_not_needed() {
    let Some(r) = renderer() else { return };
    if wgpu::Backends::from_env().is_some() || r.caps.adapter.device_type == wgpu::DeviceType::Cpu {
        return;
    }
    assert_ne!(r.caps.adapter.backend, wgpu::Backend::Gl);
    let gl = pollster::block_on(r.instance.enumerate_adapters(wgpu::Backends::GL));
    assert!(gl.is_empty(), "{} OpenGL adapters", gl.len());
}

#[test]
fn detects_the_device() {
    let Ok(r) = pollster::block_on(crate::Renderer::new_headless(4, 4)) else {
        eprintln!("skipping GPU test: no adapter available");
        return;
    };
    let caps = r.graphics_caps();
    eprintln!("{:?}: {caps:?}", r.capabilities().adapter.backend);
    assert_eq!(caps.compute, r.capabilities().compute && r.capabilities().indirect);
    assert_eq!(caps.bloom_format, caps.compact_hdr_format.or(caps.hdr_format));
    assert!(caps.max_texture_2d >= 2048 && caps.max_bind_groups >= 4);
    if r.capabilities().adapter.backend == wgpu::Backend::Gl {
        assert!(!caps.read_only_depth, "GL has no read-only depth-stencil");
    }
    assert!(!caps.compact_hdr_storage || (caps.compact_hdr_format.is_some() && caps.compute));
    if r.capabilities().adapter.backend == wgpu::Backend::Metal {
        assert_eq!(caps.hdr_format, Some(wgpu::TextureFormat::Rgba16Float));
        assert!(caps.read_only_depth && caps.msaa_depth_resolve);
        // Apple GPUs write `Rg11b10Ufloat` from compute shaders (wgpu-hal `format_rg11b10_all`).
        if r.capabilities().adapter.name.contains("Apple") {
            assert!(caps.compact_hdr_storage, "{caps:?}");
        }
    }
}

fn invalid_buffer(device: &wgpu::Device) {
    // MAP_READ may only be combined with COPY_DST: a validation error.
    let _ = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("invalid on purpose"),
        size: 16,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::STORAGE,
        mapped_at_creation: false,
    });
}

/// Release builds log uncaptured wgpu errors instead of wgpu's default panic; debug builds
/// (and tests) still panic so bugs surface.
#[test]
fn uncaptured_wgpu_errors_are_logged_in_release_and_panic_in_debug() {
    let Some(r) = renderer() else { return };
    assert_eq!(r.gpu_error_count(), 0);
    let (count, _) = install_error_handler(&r.device, false);
    invalid_buffer(&r.device);
    invalid_buffer(&r.device);
    assert_eq!(count.load(Ordering::Relaxed), 2, "logged, not panicked");

    let (count, _) = install_error_handler(&r.device, true);
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| invalid_buffer(&r.device)));
    assert!(panicked.is_err());
    assert_eq!(count.load(Ordering::Relaxed), 1);
}

/// Once the device is lost every new resource is invalid and each use of one is an error;
/// debug builds must log those instead of panicking (the loss is not a bug).
#[test]
fn errors_after_device_loss_do_not_panic_in_debug() {
    let Some(r) = renderer() else { return };
    let (_, lost) = install_error_handler(&r.device, true);
    r.device.destroy();
    // `destroy` loses the device once its in-flight work is done: the callback fires here.
    let _ = r.device.poll(wgpu::PollType::wait_indefinitely());
    let buffer = r.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("after loss"),
        size: 16,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    assert!(lost.load(Ordering::Acquire), "device loss callback ran");
    // wgpu 31 reports the failed map directly to its callback.
    let (tx, rx) = std::sync::mpsc::channel();
    buffer
        .slice(..)
        .map_async(wgpu::MapMode::Read, move |result| tx.send(result).unwrap());
    let _ = r.device.poll(wgpu::PollType::wait_indefinitely());
    assert!(rx.try_recv().expect("map callback").is_err());
}

/// Exercise the same 10-bit present pipeline a phone uses, without needing an HDR monitor.
/// ST 2084 full-range reference codes for black, 100, 203 and 1000 nits.
#[test]
fn mobile_hdr_present_encodes_pq_and_clips_at_the_selected_peak() {
    use crate::display::{PatchList, PresentParams};
    let Some(mut r) = renderer() else { return };
    let format = wgpu::TextureFormat::Rgb10a2Unorm;
    let size = wgpu::Extent3d {
        width: 5,
        height: 1,
        depth_or_array_layers: 1,
    };
    let output = r.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size,
        format,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let buffer = r.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 256,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut patches = PatchList {
        count: 5,
        ..Default::default()
    };
    for (i, nits) in [0.0, 100.0, 203.0, 1000.0, 2000.0].into_iter().enumerate() {
        patches.rects[i] = [i as f32, 0.0, i as f32 + 1.0, 1.0];
        patches.levels[i] = nits / 203.0;
    }
    let targets = r.hdr.targets(&r.device, (5, 1));
    let (scene, ui) = (targets.scene.clone(), targets.ui.clone());
    let mut encoder = r.device.create_command_encoder(&Default::default());
    r.encode_present(
        &mut encoder,
        (&scene, &ui),
        &output.create_view(&Default::default()),
        format,
        PresentParams {
            scale: 203.0 / 10000.0,
            headroom: 1000.0 / 203.0,
            color_space: wgpu::SurfaceColorSpace::Bt2100Pq,
            ui: false,
            patches,
        },
    );
    encoder.copy_texture_to_buffer(
        output.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
                rows_per_image: None,
            },
        },
        size,
    );
    r.queue.submit([encoder.finish()]);
    buffer
        .slice(..)
        .map_async(wgpu::MapMode::Read, |result| result.expect("map"));
    r.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let data = buffer.slice(..).get_mapped_range().unwrap();
    let pixels: &[u32] = bytemuck::cast_slice(&data[..20]);
    for (&pixel, expected) in pixels.iter().zip([0u32, 520, 594, 769, 769]) {
        for shift in [0, 10, 20] {
            let code = (pixel >> shift) & 1023;
            assert!(code.abs_diff(expected) <= 1, "PQ code {code}, expected {expected}");
        }
    }
    assert_eq!(r.gpu_error_count(), 0);
}
