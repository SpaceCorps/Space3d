//! Exercise the real GPU overlay with several meshes in the same upload.
use super::*;
use egui::epaint::{ClippedPrimitive, Mesh, Primitive};
use egui::{Color32, Rect, TextureId, pos2};
use space3d_core::prelude::*;
use space3d_render::{Camera3d, OverlayTargetKind, RenderOverlays, RenderPlugin, Renderer, render_to_image};

fn quad(id: u64, x: f32, clip_rect: Rect) -> ClippedPrimitive {
    let mut m = Mesh::with_texture(TextureId::Managed(id));
    m.add_rect_with_uv(
        Rect::from_min_max(pos2(x, 0.0), pos2(x + 16.0, 16.0)),
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        Color32::WHITE,
    );
    ClippedPrimitive {
        clip_rect,
        primitive: Primitive::Mesh(m),
    }
}

fn textures() -> egui::TexturesDelta {
    let mut delta = egui::TexturesDelta::default();
    for (id, color) in [(0, Color32::RED), (1, Color32::GREEN)] {
        let image = egui::ColorImage::filled([2, 2], color);
        let full = egui::epaint::ImageDelta::full(image, egui::TextureOptions::NEAREST);
        delta.set.insert(TextureId::Managed(id), [full].into_iter().collect());
    }
    delta
}

struct ResetScissor;

impl egui_wgpu::CallbackTrait for ResetScissor {
    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        _: &egui_wgpu::CallbackResources,
    ) {
        pass.set_scissor_rect(0, 0, 1, 1);
    }
}

#[test]
fn overlay_offsets_survive_clips_clears_and_callbacks() {
    let Ok(renderer) = pollster::block_on(Renderer::new_headless(96, 16)) else {
        return;
    };
    let mut app = App::new();
    app.add_plugin(RenderPlugin::default());
    app.insert_resource(renderer);
    app.world.spawn((
        Transform::IDENTITY,
        Camera3d::default().with_clear_color(Vec4::new(0.0, 0.0, 1.0, 1.0)),
    ));
    let overlay = app
        .resources
        .init::<RenderOverlays>()
        .insert("offsets", 0, EguiOverlay::new(false));
    let full = Rect::from_min_max(pos2(0.0, 0.0), pos2(96.0, 16.0));
    let rect = |x, end| Rect::from_min_max(pos2(x, 0.0), pos2(end, 16.0));
    let jobs = vec![
        quad(0, 0.0, full),
        quad(1, 16.0, Rect::NOTHING),
        quad(1, 32.0, rect(36.0, 44.0)),
        ClippedPrimitive {
            clip_rect: full,
            primitive: Primitive::Clear(rect(4.0, 12.0)),
        },
        quad(1, 48.0, full),
        ClippedPrimitive {
            clip_rect: full,
            primitive: Primitive::Callback(egui_wgpu::Callback::new_paint_callback(rect(0.0, 8.0), ResetScissor)),
        },
        quad(1, 64.0, full),
        quad(0, 80.0, full),
    ];
    lock(&overlay).set_frame(jobs, 1.0, textures(), Vec::new());
    let img = render_to_image(&mut app).expect("capture");
    if app.resources.expect::<Renderer>().capabilities().base_vertex {
        lock(&overlay).base_vertex = true;
        let fast = render_to_image(&mut app).expect("capture shared vertex binding");
        for y in 0..16 {
            for x in 0..96 {
                assert_eq!(fast.get(x, y), img.get(x, y), "pixel {x},{y}");
            }
        }
    }
    let (red, green, blue) = ([255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]);
    for (x, expected) in [
        (2, red),
        (24, blue),
        (34, blue),
        (40, green),
        (46, blue),
        (56, green),
        (72, green),
        (88, red),
    ] {
        assert_eq!(img.get(x, 8), expected, "pixel {x}");
    }
    assert_eq!(&img.get(8, 8)[..3], &[0, 0, 0]);
}

#[test]
#[ignore = "CPU cost of recording and finishing a UI pass on a real device"]
fn overlay_encoder_cpu() {
    let Ok(renderer) = pollster::block_on(Renderer::new_headless(1920, 1080)) else {
        return;
    };
    let device = renderer.device();
    let target = OverlayTarget {
        size: (1920, 1080),
        scale_factor: 1.0,
        kind: OverlayTargetKind::Offscreen,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("overlay bench"),
        size: wgpu::Extent3d {
            width: 1920,
            height: 1080,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: target.format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let attachment = texture.create_view(&Default::default());
    for count in [64, 256, 1024] {
        let jobs = (0..count)
            .map(|i| {
                // Text and icons with changing clips, texture switches and repeated runs.
                let clip = Rect::from_min_max(pos2((i % 3) as f32, 0.0), pos2(1920.0, 1080.0));
                quad((i / 4 % 2) as u64, (i % 120) as f32 * 16.0, clip)
            })
            .collect();
        let mut overlay = EguiOverlay::new(false);
        overlay.base_vertex = renderer.capabilities().base_vertex;
        overlay.set_frame(jobs, 1.0, textures(), Vec::new());
        let mut encoder = device.create_command_encoder(&Default::default());
        overlay.prepare(device, renderer.queue(), &mut encoder, &target);
        renderer.queue().submit([encoder.finish()]);
        let mut samples = Vec::new();
        for n in 0..110 {
            let mut encoder = device.create_command_encoder(&Default::default());
            let start = std::time::Instant::now();
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("overlay bench"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &attachment,
                        resolve_target: None,
                        depth_slice: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                })
                .forget_lifetime();
            overlay.render(&mut pass, &target);
            drop(pass);
            let commands = encoder.finish();
            let us = start.elapsed().as_secs_f64() * 1e6;
            // Keep GPU and queue latency outside the CPU interval.
            if n == 0 {
                renderer.queue().submit([commands]);
            }
            if n >= 10 {
                samples.push(us);
            }
        }
        samples.sort_by(f64::total_cmp);
        eprintln!("{count} meshes median {:.3} us p95 {:.3} us", samples[50], samples[94]);
    }
}

#[test]
fn atlas_patch_matches_full_upload_across_repeated_captures() {
    let Ok(renderer) = pollster::block_on(Renderer::new_headless(16, 16)) else {
        return;
    };
    let mut app = App::new();
    app.add_plugin(RenderPlugin::default());
    app.insert_resource(renderer);
    app.world.spawn((Transform::IDENTITY, Camera3d::default()));
    let overlay = app
        .resources
        .init::<RenderOverlays>()
        .insert("atlas", 0, EguiOverlay::new(false));
    let jobs = || vec![quad(0, 0.0, Rect::EVERYTHING)];
    lock(&overlay).set_frame(jobs(), 1.0, textures(), Vec::new());
    let first = render_to_image(&mut app).expect("initial texture");
    assert_eq!(first.get(12, 4), [255, 0, 0, 255]);

    let id = TextureId::Managed(0);
    let dot = |pos, color| {
        egui::epaint::ImageDelta::partial(
            pos,
            egui::ColorImage::filled([1, 1], color),
            egui::TextureOptions::NEAREST,
        )
    };
    let mut delta = egui::TexturesDelta::default();
    delta
        .set
        .insert(id, [dot([1, 0], Color32::GREEN)].into_iter().collect());
    lock(&overlay).set_frame(jobs(), 1.0, delta, Vec::new());
    assert!(lock(&overlay).patches.contains_key(&id));
    let patched = render_to_image(&mut app).expect("one changed texel");
    assert_eq!(patched.get(12, 4), [0, 255, 0, 255]);
    assert_eq!(patched.get(4, 4), [255, 0, 0, 255]);
    let again = render_to_image(&mut app).expect("same frame twice");

    // Force a full upload by issuing two edits, including an overlapping one.
    let mut delta = egui::TexturesDelta::default();
    delta.set.insert(
        id,
        [dot([1, 0], Color32::BLUE), dot([1, 0], Color32::GREEN)]
            .into_iter()
            .collect(),
    );
    lock(&overlay).set_frame(jobs(), 1.0, delta, Vec::new());
    assert!(!lock(&overlay).patches.contains_key(&id));
    let full = render_to_image(&mut app).expect("full mirror");
    for y in 0..16 {
        for x in 0..16 {
            assert_eq!(patched.get(x, y), full.get(x, y));
            assert_eq!(again.get(x, y), full.get(x, y));
        }
    }
}

#[test]
#[ignore = "CPU cost of updating a managed font texture on a real device"]
fn atlas_upload_cpu() {
    let Ok(renderer) = pollster::block_on(Renderer::new_headless(16, 16)) else {
        return;
    };
    let (device, queue) = (renderer.device(), renderer.queue());
    let target = OverlayTarget {
        size: (16, 16),
        scale_factor: 1.0,
        kind: OverlayTargetKind::Offscreen,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
    };
    let id = TextureId::Managed(0);
    let frame = |delta| {
        let mut changes = egui::TexturesDelta::default();
        changes.set.insert(id, [delta].into_iter().collect());
        changes
    };
    let mut overlay = EguiOverlay::new(false);
    let opts = egui::TextureOptions::LINEAR;
    for (atlas, patch) in [
        ([2048, 32], [10, 16]),
        ([2048, 256], [32, 24]),
        ([2048, 512], [256, 64]),
    ] {
        let full = egui::epaint::ImageDelta::full(egui::ColorImage::filled(atlas, Color32::BLACK), opts);
        overlay.set_frame(Vec::new(), 1.0, frame(full), Vec::new());
        let mut encoder = device.create_command_encoder(&Default::default());
        overlay.prepare(device, queue, &mut encoder, &target);
        queue.submit([encoder.finish()]);
        let mut samples = [Vec::new(), Vec::new()];
        for n in 0..440 {
            let mode = usize::from(matches!(n % 4, 1 | 2));
            let ink = if n % 2 == 0 { Color32::WHITE } else { Color32::RED };
            let delta = egui::epaint::ImageDelta::partial([7, 3], egui::ColorImage::filled(patch, ink), opts);
            let mut encoder = device.create_command_encoder(&Default::default());
            overlay.set_frame(Vec::new(), 1.0, frame(delta), Vec::new());
            // Exercise the same full upload as a renderer that missed a frame.
            if mode == 0 {
                overlay.patches.clear();
            }
            let start = std::time::Instant::now();
            overlay.prepare(device, queue, &mut encoder, &target);
            let us = start.elapsed().as_secs_f64() * 1e6;
            queue.submit([encoder.finish()]);
            device
                .poll(wgpu::PollType::wait_indefinitely())
                .expect("wait for upload");
            if n >= 40 {
                samples[mode].push(us);
            }
        }
        for (name, mut times) in ["full", "patch"].into_iter().zip(samples) {
            times.sort_by(f64::total_cmp);
            eprintln!(
                "{atlas:?} {patch:?} {name} prepare us p50 {:.3} p95 {:.3} p99 {:.3}",
                times[100], times[190], times[198]
            );
        }
    }
}
