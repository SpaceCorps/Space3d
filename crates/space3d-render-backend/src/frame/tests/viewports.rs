//! Surface loss, scissor clipping, viewport clears and overlay ordering.

use super::*;

#[test]
fn surface_lost_is_recreated_not_reconfigured() {
    use wgpu::CurrentSurfaceTexture as C;
    assert!(matches!(
        SurfaceAcquire::from_current(C::Lost),
        SurfaceAcquire::Recreate
    ));
    assert!(matches!(
        SurfaceAcquire::from_current(C::Outdated),
        SurfaceAcquire::Reconfigure
    ));
    assert!(matches!(SurfaceAcquire::from_current(C::Timeout), SurfaceAcquire::Skip));
    assert!(matches!(
        SurfaceAcquire::from_current(C::Occluded),
        SurfaceAcquire::Skip
    ));
}

/// Viewport rects are whole pixels with rounded edges (neighbours share edges exactly);
/// scissors are their part within the target, at least one pixel.
#[test]
fn viewport_rects_and_scissors() {
    let rect = |v, size| {
        let r = viewport_rect(v, size);
        (r.x, r.y, r.w, r.h)
    };
    assert_eq!(rect([0.25, 0.25, 0.375, 0.5], (8, 4)), (2, 1, 3, 2));
    // Thirds of 100 px: 0..33, 33..67, 67..100.
    let thirds: Vec<_> = (0..3)
        .map(|i| rect([i as f32 / 3.0, 0.0, 1.0 / 3.0, 1.0], (100, 10)))
        .collect();
    assert_eq!(thirds, [(0, 0, 33, 10), (33, 0, 34, 10), (67, 0, 33, 10)]);
    // Sevenths of 100 px (the rows of `culling_dispatches_scale_with_buffers_not_views`).
    let rows: Vec<_> = (0..7)
        .map(|i| rect([0.0, i as f32 / 7.0, 0.1, 1.0 / 7.0], (140, 100)))
        .map(|(_, y, _, h)| (y, h))
        .collect();
    assert_eq!(
        rows,
        [(0, 14), (14, 15), (29, 14), (43, 14), (57, 14), (71, 15), (86, 14)]
    );
    let r = viewport_rect([0.25, 0.25, 0.375, 0.5], (8, 4));
    assert_eq!(r.scissor((8, 4)), [2, 1, 3, 2]);
    assert!(!r.covers((8, 4)));
    assert!(viewport_rect([0.0, 0.0, 1.0, 1.0], (8, 4)).covers((8, 4)));
    assert!(viewport_rect([-0.1, 0.0, 1.2, 1.0], (8, 4)).covers((8, 4)));
    // Degenerate and out-of-range viewports: at least one pixel, scissor within the target.
    assert_eq!(rect([0.5, 0.5, 0.0, 0.0], (10, 10)), (5, 5, 1, 1));
    // Thinner than a pixel: the pixel holding the center, inside the target at its edges
    // (the far edge used to grow past the target: x = 97, nothing drawn).
    assert_eq!(rect([0.999, 0.0, 0.001, 1.0], (97, 61)), (96, 0, 1, 61));
    assert_eq!(rect([0.0, 0.999, 1.0, 0.001], (97, 61)), (0, 60, 97, 1));
    assert_eq!(rect([0.0, 0.0, 1e-6, 1e-6], (97, 61)), (0, 0, 1, 1));
    assert_eq!(rect([0.9999, 0.0, 0.001, 1.0], (97, 61)), (96, 0, 1, 61));
    assert_eq!(rect([0.52, 0.0, 0.001, 1.0], (10, 10)), (5, 0, 1, 10));
    assert_eq!(rect([0.3, 0.0, -0.1, 1.0], (10, 10)), (2, 0, 1, 10));
    // Entirely outside the target, it stays outside (nothing is drawn).
    assert_eq!(rect([1.0, 1.0, 0.0, 0.0], (10, 10)), (10, 10, 1, 1));
    assert_eq!(rect([-0.5, 0.0, 0.01, 1.0], (10, 10)), (-5, 0, 1, 10));
    // Viewports within 0..1 stay within the target.
    for size in [(1, 1), (2, 3), (97, 61), (1920, 1080)] {
        for x in [0.0f32, 0.1, 0.5, 0.97, 0.999, 0.9999, 1.0 - f32::EPSILON] {
            for w in [0.0f32, 1e-6, 1e-4, 1e-3, 0.01, 0.5, 1.0]
                .into_iter()
                .filter(|w| x + w <= 1.0)
            {
                let r = viewport_rect([x, 0.0, w, 1.0], size);
                let [sx, _, sw, _] = r.scissor(size);
                assert!(r.x >= 0 && r.x as u32 + r.w <= size.0, "{x} {w} {size:?}: {r:?}");
                assert_eq!((sx, sw), (r.x as u32, r.w), "{x} {w} {size:?}");
            }
        }
    }
    let outside = viewport_rect([1.0, 1.0, 0.5, 0.5], (10, 10));
    assert_eq!((outside.x, outside.w), (10, 5));
    assert_eq!(outside.scissor((10, 10)), [9, 9, 1, 1]);
    let wide = viewport_rect([-0.5, 0.0, 2.0, 1.0], (10, 10));
    assert_eq!((wide.x, wide.w), (-5, 20));
    assert_eq!(wide.scissor((10, 10)), [0, 0, 10, 10]);
}

/// Regression: when the presentation surface was lost after a frame's views had been
/// prepared for it (`SurfaceAcquire::Recreate`), that frame drew its primary views into
/// the offscreen target, which a windowed renderer sizes only for captures — it could
/// still have the window's first size. After the window had grown, the right viewport's
/// scissor rect lay outside it: a validation error that lost the frame's command encoder,
/// uploads included (a panic in debug builds). The frame now renders offscreen at the size
/// its views were prepared for, on every draw path, like the frames after it.
#[test]
fn a_surface_lost_mid_frame_renders_offscreen_at_the_prepared_size() {
    const RED: [u8; 3] = [255, 0, 0];
    const GREEN: [u8; 3] = [0, 255, 0];
    const BLUE: [u8; 3] = [0, 0, 255];
    const MAGENTA: [u8; 3] = [255, 0, 255];
    for samples in [1, 4] {
        let Some(mut app) = split_screen_app(64, 48, samples) else {
            return;
        };
        let best = app.resources.expect::<Renderer>().capabilities().best_draw_path;
        let mut reference = None;
        for path in [
            DrawPath::CpuDirect,
            DrawPath::GpuIndirect,
            DrawPath::GpuMultiDraw,
            DrawPath::GpuMultiDrawCount,
        ] {
            if path > best {
                continue;
            }
            set_path(&mut app, path);
            {
                let r = app.resources.expect_mut::<Renderer>();
                r.frame.simulate_surface_loss = false;
                r.resize(64, 48);
            }
            let img = crate::render_to_image(&mut app).expect("capture");
            assert_eq!((img.width, img.height), (64, 48));
            {
                // The window grows; its surface is lost at the next frame's acquire.
                let r = app.resources.expect_mut::<Renderer>();
                r.frame.simulate_surface_loss = true;
                r.resize(128, 96);
                assert_eq!((r.offscreen.width, r.offscreen.height), (64, 48));
            }
            let img = crate::render_to_image(&mut app).expect("capture");
            let r = app.resources.expect::<Renderer>();
            assert!(!r.frame.simulate_surface_loss, "the lost-surface path ran");
            assert_eq!(r.gpu_error_count(), 0, "{path:?} ×{samples}");
            assert_eq!((img.width, img.height), (128, 96), "{path:?} ×{samples}");
            let n = |xs: std::ops::Range<u32>, rgb: [u8; 3]| {
                xs.flat_map(|x| (0..96).map(move |y| (x, y)))
                    .filter(|&(x, y)| img.get(x, y)[..3] == rgb)
                    .count()
            };
            assert!(
                n(0..64, RED) > 3000 && n(0..64, GREEN) > 300,
                "{path:?} ×{samples}: left"
            );
            assert!(
                n(64..128, BLUE) > 3000 && n(64..128, MAGENTA) > 300,
                "{path:?} ×{samples}: right"
            );
            assert_eq!(
                n(0..64, BLUE) + n(0..64, MAGENTA) + n(64..128, RED) + n(64..128, GREEN),
                0
            );
            match &reference {
                None => reference = Some(img),
                Some(cpu) => assert_eq!(differing_px(cpu, &img), 0, "{path:?} ×{samples} differs from CpuDirect"),
            }
        }
    }
}

/// A pass's scissor rects stay within its attachment even if the attachment does not have
/// the size the view was prepared for (which `surface_lost` prevents): a scissor rect
/// outside it would fail validation and lose the frame's commands.
#[test]
fn scissor_rects_stay_within_the_attachment() {
    for samples in [1, 4] {
        let Some(mut app) = split_screen_app(64, 48, samples) else {
            return;
        };
        crate::render_to_image(&mut app).expect("capture");
        let r = app.resources.expect_mut::<Renderer>();
        assert_eq!(r.frame.last_primary_size, (64, 48));
        // Re-record the frame's primary views into a smaller target.
        let samples = r.config.msaa_samples;
        r.offscreen = crate::renderer::Attachments::new(&r.device, 40, 30, samples, OFFSCREEN_FORMAT, true, false);
        let scope = r.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut encoder = r.device.create_command_encoder(&Default::default());
        r.encode_views(&mut encoder, None, true);
        r.queue.submit([encoder.finish()]);
        let error = pollster::block_on(scope.pop());
        assert!(error.is_none(), "×{samples}: {error:?}");
        assert_eq!(r.gpu_error_count(), 0);
    }
}

/// A windowed capture re-records the last frame's primary views into the offscreen target
/// and runs the overlays after them (kind `Capture`): the capture is the frame, overlays on
/// top — with and without MSAA. (Recorded the other way round, the replayed views would
/// paint over the overlays.)
#[test]
fn capture_replay_draws_overlays_after_the_views() {
    for samples in [1, 4] {
        let Some(mut app) = split_screen_app(64, 48, samples) else {
            return;
        };
        let kinds = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        app.resources.expect_mut::<crate::RenderOverlays>().insert(
            "rect",
            0,
            RectOverlay {
                rect: [24, 16, 16, 16],
                pipeline: None,
                kinds: kinds.clone(),
                stage: crate::OverlayStage::AfterTonemap,
            },
        );
        let frame = crate::render_to_image(&mut app).expect("capture");
        assert_eq!(
            frame.get(30, 20)[..3],
            [255, 255, 0],
            "overlay over the scene ×{samples}"
        );
        assert_eq!(frame.get(4, 4)[..3], [255, 0, 0], "left view ×{samples}");
        let r = app.resources.expect_mut::<Renderer>();
        r.frame.force_capture_replay = true;
        let replayed = r.capture_blocking().expect("replayed capture");
        assert_eq!(r.gpu_error_count(), 0);
        assert!(
            frame.pixels == replayed.pixels,
            "×{samples}: the replay differs from the frame"
        );
        use crate::OverlayTargetKind as K;
        assert_eq!(*kinds.lock().unwrap(), [K::Offscreen, K::Capture], "×{samples}");
    }
}

/// Viewports within wgpu's limits are drawn as they are; others through their part within
/// the target, remapped so each pixel shows what the whole viewport would.
#[test]
fn out_of_range_viewport_rects_are_fitted_to_the_target() {
    // In range (incl. partly or entirely outside the target): unchanged, no correction.
    for (v, size) in [
        ([0.25, 0.25, 0.375, 0.5], (8, 4)),
        ([-0.5, 0.0, 2.0, 1.0], (10, 10)),
        ([1.0, 1.0, 0.5, 0.5], (10, 10)),
        ([0.0, 0.0, 1.0, 1.0], (8192, 8192)),
    ] {
        let r = viewport_rect(v, size);
        assert_eq!(r.fitted(size, 8192), (r, Mat4::IDENTITY), "{v:?}");
    }
    // 101× the target, centered (6464 × 4848 px > 2048): the target itself, remapped.
    let size = (64, 48);
    let big = viewport_rect([-50.0, -50.0, 101.0, 101.0], size);
    assert_eq!((big.x, big.y, big.w, big.h), (-3200, -2400, 6464, 4848));
    let (fit_rect, fit) = big.fitted(size, 2048);
    assert_eq!((fit_rect.x, fit_rect.y, fit_rect.w, fit_rect.h), (0, 0, 64, 48));
    // A clip-space point lands on the same pixel either way.
    let pixel = |r: ViewportRect, clip: Vec4| {
        let n = clip / clip.w;
        (
            r.x as f64 + (n.x as f64 + 1.0) / 2.0 * r.w as f64,
            r.y as f64 + (1.0 - n.y as f64) / 2.0 * r.h as f64,
        )
    };
    for clip in [
        Vec4::new(0.0, 0.0, 0.5, 1.0),
        Vec4::new(0.004, -0.007, 0.5, 1.0),
        Vec4::new(-0.018, 0.012, 0.4, 2.0),
    ] {
        let (a, b) = (pixel(big, clip), pixel(fit_rect, fit * clip));
        assert!(
            (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3,
            "{clip}: {a:?} vs {b:?}"
        );
    }
    // Off-center and partly outside: the visible part only.
    let wide = viewport_rect([0.5, 0.0, 1000.0, 1.0], size);
    let (r, fit) = wide.fitted(size, 2048);
    assert_eq!((r.x, r.y, r.w, r.h), (32, 0, 32, 48));
    let clip = Vec4::new(-0.9999, 0.25, 0.5, 1.0);
    let (a, b) = (pixel(wide, clip), pixel(r, fit * clip));
    assert!((a.0 - b.0).abs() < 1e-2 && (a.1 - b.1).abs() < 1e-3, "{a:?} vs {b:?}");
    // Entirely outside or non-finite: whatever is drawn is valid for wgpu.
    for v in [
        [2e5, 0.0, 1.0, 1.0],
        [-2e5, -2e5, 1.0, 1.0],
        [f32::INFINITY, 0.0, 1.0, 1.0],
        [f32::NEG_INFINITY, 0.0, 1.0, 1.0],
        [0.0, 0.0, f32::INFINITY, 1.0],
        [0.0, f32::NEG_INFINITY, 1.0, f32::INFINITY],
        [f32::NAN; 4],
    ] {
        let (r, fit) = viewport_rect(v, size).fitted(size, 2048);
        let (x, y, w, h) = (r.x as i64, r.y as i64, r.w as i64, r.h as i64);
        assert!(
            w <= 2048 && h <= 2048 && x >= -4096 && y >= -4096 && x + w < 4096 && y + h < 4096,
            "{v:?}: {r:?}"
        );
        assert!(fit.is_finite(), "{v:?}: {fit}");
    }
}

/// Regression: a camera viewport past wgpu's viewport limits (larger than the device's
/// `max_texture_dimension_2d`, or far outside the target, e.g. from non-finite values)
/// failed `set_viewport` validation, which loses the frame's whole command buffer (a panic
/// in debug builds). Such viewports now draw their part within the target: a viewport 101
/// times the target's size centered on it shows the central 1/101 of its image — what a
/// full-target camera with a 101 times narrower field of view shows — on every draw path,
/// with and without MSAA.
#[test]
fn out_of_range_viewports_draw_their_visible_part() {
    use crate::{Camera3d, Mesh3d, Projection};
    use space3d_core::{MeshData, Transform};
    let narrow = 30f32.to_radians();
    let wide = 2.0 * (101.0 * (narrow / 2.0).tan()).atan();
    let camera = |fov_y: f32, viewport: Option<[f32; 4]>| Camera3d {
        viewport,
        clear_color: Some(Vec4::new(0.0, 0.0, 1.0, 1.0)),
        ..Camera3d::default().with_projection(Projection::Perspective {
            fov_y,
            near: 0.1,
            far: 100.0,
        })
    };
    for samples in [1, 4] {
        let Some(mut app) = headless_app(64, 48) else { return };
        app.resources.expect_mut::<Renderer>().set_msaa_samples(samples);
        let best = app.resources.expect::<Renderer>().capabilities().best_draw_path;
        let cube = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(1.0));
        app.world.spawn((
            Transform::from_xyz(0.3, -0.2, 0.0).with_rotation(glam::Quat::from_rotation_y(0.6)),
            Mesh3d(cube),
            Material::unlit(Vec4::new(1.0, 0.5, 0.0, 1.0)),
        ));
        let cam = app
            .world
            .spawn((Transform::from_xyz(0.0, 0.0, 4.0), camera(narrow, None)));
        let reference = crate::render_to_image(&mut app).expect("capture");
        let orange = reference.pixels.chunks(4).filter(|p| p[0] == 255 && p[2] == 0).count();
        assert!(orange > 200, "the cube fills part of the view: {orange} px");
        for path in [DrawPath::CpuDirect, best] {
            set_path(&mut app, path);
            *app.world.get::<&mut Camera3d>(cam).unwrap() = camera(wide, Some([-50.0, -50.0, 101.0, 101.0]));
            let zoomed = crate::render_to_image(&mut app).expect("capture");
            let d = differing_px(&reference, &zoomed);
            assert!(d <= 16, "{path:?} ×{samples}: {d} px differ from the narrow camera");
            // Far outside, or not finite: nothing drawn (the first pass clears to black),
            // and no validation error.
            for v in [
                [2e5, 0.0, 1.0, 1.0],
                [f32::INFINITY, 0.0, 1.0, 1.0],
                [0.0, 0.0, f32::INFINITY, 1.0],
            ] {
                *app.world.get::<&mut Camera3d>(cam).unwrap() = camera(narrow, Some(v));
                let img = crate::render_to_image(&mut app).expect("capture");
                let black = img.pixels.chunks(4).filter(|p| p[..3] == [0, 0, 0]).count();
                if v[2].is_finite() {
                    assert_eq!(black, 64 * 48, "{v:?}: {path:?} ×{samples}");
                }
            }
            assert_eq!(app.resources.expect::<Renderer>().gpu_error_count(), 0);
        }
    }
}

/// The viewport clear writes its color — the pass's blend constant — into every color
/// format a view can render to: sRGB (encoded on store), linear 8- and 10-bit, and HDR
/// `Rgba16Float` (not clamped to 1), with 1 and 4 samples (resolved), only inside the
/// viewport and its scissor rect.
#[test]
fn viewport_clear_writes_every_target_format() {
    use crate::components::linear_to_srgb;
    use crate::instance::f16_to_f32;
    use crate::pipeline::DEPTH_FORMAT;
    use wgpu::TextureFormat as F;
    const W: u32 = 8;
    const H: u32 = 4;
    let Some(mut app) = headless_app(8, 8) else { return };
    let r = app.resources.expect_mut::<Renderer>();
    let size = wgpu::Extent3d {
        width: W,
        height: H,
        depth_or_array_layers: 1,
    };
    let rect = viewport_rect([0.25, 0.25, 0.375, 0.5], (W, H));
    let mut tested = 0;
    for format in [
        F::Rgba8UnormSrgb,
        F::Bgra8UnormSrgb,
        F::Rgba8Unorm,
        F::Bgra8Unorm,
        F::Rgb10a2Unorm,
        F::Rgba16Float,
    ] {
        let features = r.adapter.get_texture_format_features(format);
        let color = if format == F::Rgba16Float {
            [2.5, 0.5, 0.125, 1.0]
        } else {
            [0.25, 0.5, 0.75, 1.0]
        };
        for samples in [1, 4] {
            let depth_samples = r.adapter.get_texture_format_features(DEPTH_FORMAT).flags;
            if !features.allowed_usages.contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
                || !features.flags.contains(wgpu::TextureFormatFeatureFlags::BLENDABLE)
                || !features.flags.sample_count_supported(samples)
                || !depth_samples.sample_count_supported(samples)
            {
                eprintln!("{format:?} ×{samples}: not a blendable render target here, skipped");
                continue;
            }
            let texture = |format, samples, usage| {
                r.device
                    .create_texture(&wgpu::TextureDescriptor {
                        texture_binding_view_dimension: None,
                        label: None,
                        size,
                        mip_level_count: 1,
                        sample_count: samples,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage,
                        view_formats: &[],
                    })
                    .create_view(&Default::default())
            };
            use wgpu::TextureUsages as U;
            let target = texture(format, 1, U::RENDER_ATTACHMENT | U::COPY_SRC);
            let msaa = (samples > 1).then(|| texture(format, samples, U::RENDER_ATTACHMENT));
            let depth = texture(DEPTH_FORMAT, samples, U::RENDER_ATTACHMENT);
            let mut encoder = r.device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: msaa.as_ref().unwrap_or(&target),
                        depth_slice: None,
                        resolve_target: msaa.is_some().then_some(&target),
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &depth,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            store: wgpu::StoreOp::Discard,
                        }),
                        stencil_ops: None,
                    }),
                    ..Default::default()
                });
                pass.set_viewport(rect.x as f32, rect.y as f32, rect.w as f32, rect.h as f32, 0.0, 1.0);
                let [x, y, w, h] = rect.scissor((W, H));
                pass.set_scissor_rect(x, y, w, h);
                pass.set_pipeline(r.pipelines.viewport_clear(&r.device, format, samples));
                let [cr, cg, cb, ca] = color.map(f64::from);
                pass.set_blend_constant(wgpu::Color {
                    r: cr,
                    g: cg,
                    b: cb,
                    a: ca,
                });
                pass.draw(0..3, 0..1);
                // As `encode_pass` does: GL clips the MSAA resolve to the scissor rect.
                pass.set_scissor_rect(0, 0, W, H);
            }
            let texel = format.block_copy_size(None).expect("color format") as usize;
            let row = align_up((W as usize * texel) as u64, 256) as usize;
            let buffer = r.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: (row * H as usize) as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            encoder.copy_texture_to_buffer(
                target.texture().as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row as u32),
                        rows_per_image: None,
                    },
                },
                size,
            );
            r.queue.submit([encoder.finish()]);
            buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
            r.device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            assert_eq!(r.gpu_error_count(), 0, "{format:?} ×{samples}");
            let data = buffer.slice(..).get_mapped_range().expect("mapped");
            // Stored values, normalized (sRGB formats store encoded values).
            let pixel = |x: usize, y: usize| -> [f32; 4] {
                let p = &data[y * row + x * texel..][..texel];
                let unorm8 = |i: usize| p[i] as f32 / 255.0;
                match format {
                    F::Rgba8UnormSrgb | F::Rgba8Unorm => [0, 1, 2, 3].map(unorm8),
                    F::Bgra8UnormSrgb | F::Bgra8Unorm => [2, 1, 0, 3].map(unorm8),
                    F::Rgb10a2Unorm => {
                        let v = u32::from_le_bytes(p.try_into().unwrap());
                        let c = |shift: u32| ((v >> shift) & 1023) as f32 / 1023.0;
                        [c(0), c(10), c(20), (v >> 30) as f32 / 3.0]
                    }
                    F::Rgba16Float => [0, 2, 4, 6].map(|i| f16_to_f32(u16::from_le_bytes([p[i], p[i + 1]]))),
                    _ => unreachable!(),
                }
            };
            let stored = color.map(|c| if format.has_srgb_suffix() { linear_to_srgb(c) } else { c });
            let expected = [stored[0], stored[1], stored[2], color[3]];
            let step = match format {
                F::Rgb10a2Unorm => 1.0 / 1023.0,
                F::Rgba16Float => 2e-3,
                _ => 1.0 / 255.0,
            };
            for y in 0..H as usize {
                for x in 0..W as usize {
                    let inside = (2..5).contains(&x) && (1..3).contains(&y);
                    let want = if inside { expected } else { [0.0, 0.0, 0.0, 1.0] };
                    let got = pixel(x, y);
                    let tolerance = |w: f32| step * w.abs().max(1.0) * 1.01;
                    assert!(
                        got.iter().zip(want).all(|(g, w)| (g - w).abs() <= tolerance(w)),
                        "{format:?} ×{samples} at ({x}, {y}): {got:?}, expected {want:?}"
                    );
                }
            }
            drop(data);
            tested += 1;
        }
    }
    assert!(tested >= 6, "only {tested} format/sample combinations tested");
    assert_eq!(r.gpu_error_count(), 0);
}
