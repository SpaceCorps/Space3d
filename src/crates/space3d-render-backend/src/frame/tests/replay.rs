//! Replay, occlusion, render node phases and HDR overlays.

use super::*;

/// The scene of the capture-replay tests: a bright unlit cube and a quad under an orthographic
/// camera. With `post`: the camera has post, a PiP post camera (order 1) and a gizmo display
/// view (order 10) join it; otherwise `render_scale` makes the group an Ldr passthrough group.
fn replay_scene_app(samples: u32, scale: f32, post: bool) -> Option<space3d_core::App> {
    use crate::components::{Camera3d, Mesh3d, Projection};
    use crate::post::api::PostProcess;
    use space3d_core::{Transform, prelude::MeshData};
    let mut app = headless_app(64, 48)?;
    app.resources.expect_mut::<Renderer>().set_msaa_samples(samples);
    app.resources.expect_mut::<crate::FrameSettings>().render_scale = scale;
    let (cube, quad) = {
        let a = app.resources.expect_mut::<RenderAssets>();
        (a.add_mesh(MeshData::cube(1.0)), a.add_mesh(MeshData::plane(0.5)))
    };
    app.world.spawn((
        Transform::from_xyz(0.0, 0.0, 0.0).with_rotation(glam::Quat::from_rotation_y(0.6)),
        Mesh3d(cube),
        Material::unlit(Vec4::new(3.0, 1.0, 0.2, 1.0)),
    ));
    app.world.spawn((
        Transform::from_xyz(0.8, 0.6, 1.0).with_rotation(glam::Quat::from_rotation_x(1.2)),
        Mesh3d(quad),
        Material::unlit(Vec4::new(0.2, 0.9, 0.3, 1.0)),
    ));
    let ortho = Projection::Orthographic {
        height: 3.0,
        near: 0.1,
        far: 100.0,
    };
    let camera = |order: i32, viewport: Option<[f32; 4]>, clear: Option<Vec4>| {
        (
            Transform::from_xyz(0.0, 0.0, 5.0),
            Camera3d {
                order,
                viewport,
                clear_color: clear,
                projection: ortho,
                ..Default::default()
            },
        )
    };
    let main = app.world.spawn(camera(0, None, Some(Vec4::new(0.05, 0.05, 0.1, 1.0))));
    if post {
        app.world.insert_one(main, PostProcess::default()).unwrap();
        let pip = app.world.spawn(camera(
            1,
            Some([0.6, 0.05, 0.35, 0.35]),
            Some(Vec4::new(0.3, 0.0, 0.0, 1.0)),
        ));
        app.world
            .insert_one(pip, PostProcess::default().with_exposure(1.5))
            .unwrap();
        app.world.spawn(camera(10, Some([0.0, 0.5, 0.5, 0.5]), None));
    }
    Some(app)
}

/// Fill `view`'s texture with magenta: what a capture shows of it afterwards was redrawn.
fn paint_magenta(r: &Renderer, view: &wgpu::TextureView) {
    let mut encoder = r.device.create_command_encoder(&Default::default());
    let _ = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: None,
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color {
                    r: 1.0,
                    g: 0.0,
                    b: 1.0,
                    a: 1.0,
                }),
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    });
    r.queue.submit([encoder.finish()]);
}

/// The windowed-capture replay of an intermediate primary group (spec §1.10) re-runs only its
/// composites from the persisted scene texture, then its display views and the overlays: the
/// capture equals the frame, for an Hdr group (post camera + PiP post camera + gizmo display
/// view, dither on) and an Ldr passthrough group (render scale), with and without MSAA. The
/// offscreen target is painted magenta first, so everything the capture shows was replayed.
#[test]
fn replay_path_equals_frame_output() {
    for (samples, scale, post) in [(1, 1.0, true), (4, 1.0, true), (1, 0.5, false), (4, 0.75, false)] {
        let Some(mut app) = replay_scene_app(samples, scale, post) else {
            return;
        };
        let kinds = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        app.resources.expect_mut::<crate::RenderOverlays>().insert(
            "rect",
            0,
            RectOverlay {
                rect: [2, 2, 6, 6],
                pipeline: None,
                kinds: kinds.clone(),
                stage: crate::OverlayStage::AfterTonemap,
            },
        );
        let frame = crate::render_to_image(&mut app).expect("capture");
        let r = app.resources.expect_mut::<Renderer>();
        assert_eq!(r.stats.intermediate_groups, 1);
        assert_eq!(r.stats.post_groups, if post { 2 } else { 0 });
        // Paint the offscreen target magenta: the replay must redraw every pixel.
        paint_magenta(r, r.offscreen.color_view.as_ref().unwrap());
        r.frame.force_capture_replay = true;
        let replayed = r.capture_blocking().expect("replayed capture");
        assert_eq!(r.gpu_error_count(), 0);
        assert!(
            frame.pixels == replayed.pixels,
            "×{samples} scale {scale} post {post}: the replay differs from the frame ({} px)",
            differing_px(&frame, &replayed)
        );
        use crate::OverlayTargetKind as K;
        assert_eq!(*kinds.lock().unwrap(), [K::Offscreen, K::Capture]);
    }
}

/// Regression: a window whose frame gets no surface texture (occluded or minimized — every
/// frame of a background-mode window on macOS) skips every primary view, the scene views of an
/// intermediate group included. The capture replay composited the scene texture as it was —
/// an older frame's, or zeros — so windowed captures of post-processed frames came back
/// transparent black, and `capture_scene_hdr` returned zeros as a success. Captures now render
/// the skipped scene views into `S` first (their node draws, Distortion pass and HdrScene
/// overlays as replays), then composite: the capture equals the frame of an unoccluded
/// window, for Hdr (post + PiP post + gizmo display view, a distortion writer) and Ldr
/// passthrough groups, with and without MSAA. `S`, the offscreen target and the distortion
/// buffers are painted magenta before the occluded frame. A capture of a frame without any
/// primary view is an error, not an older frame's scene.
#[test]
fn occluded_window_captures_render_the_skipped_scene_views() {
    use crate::{FrameKind, OverlayTargetKind as K, PhaseSlot, RenderPhase};
    for (samples, scale, post) in [(1, 1.0, true), (4, 1.0, true), (1, 0.5, false), (4, 0.75, false)] {
        let Some(mut app) = replay_scene_app(samples, scale, post) else {
            return;
        };
        let (hdr_kinds, after_kinds) = (
            std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
        );
        let overlays = app.resources.expect_mut::<crate::RenderOverlays>();
        overlays.insert(
            "hdr",
            0,
            RectOverlay {
                rect: [12, 8, 8, 6],
                pipeline: None,
                kinds: hdr_kinds.clone(),
                stage: crate::OverlayStage::HdrScene,
            },
        );
        overlays.insert(
            "after",
            1,
            RectOverlay {
                rect: [2, 2, 6, 6],
                pipeline: None,
                kinds: after_kinds.clone(),
                stage: crate::OverlayStage::AfterTonemap,
            },
        );
        // A distortion writer (0.004 view heights to +x in every post group).
        let node = KindNode::new(
            vec![PhaseSlot::new(RenderPhase::Distortion, 0)],
            [0.004 / 0.0625, 0.0, 0.0, 0.0],
        );
        let draws = node.draws.clone();
        app.resources.expect_mut::<crate::RenderNodes>().insert("writer", node);
        let what = format!("×{samples} scale {scale} post {post}");

        let expected = crate::render_to_image(&mut app).expect("capture");
        let r = app.resources.expect_mut::<Renderer>();
        let expected_scene = r.capture_scene_hdr_blocking().expect("scene capture");
        let writers = draws.lock().unwrap().len();
        assert_eq!(writers, if post { 2 } else { 0 }, "{what}");
        let distortion: Vec<_> = r
            .frame
            .plan
            .cameras
            .iter()
            .filter_map(|c| r.post.distortion_view(c.id))
            .map(|(view, _, _)| view)
            .collect();
        assert_eq!(distortion.len(), writers, "{what}");
        let paint = |r: &Renderer| {
            let scene = r.frame.targets.group(GroupTarget::Primary).unwrap().scene_view.clone();
            paint_magenta(r, &scene);
            paint_magenta(r, r.offscreen.color_view.as_ref().unwrap());
            for view in &distortion {
                paint_magenta(r, view);
            }
        };
        paint(r);
        r.frame.simulate_occluded = true;
        r.frame.force_capture_replay = true;

        // The occluded frame draws nothing; its capture renders the scene views, then composites.
        let replayed = crate::render_to_image(&mut app).expect("replayed capture");
        let r = app.resources.expect_mut::<Renderer>();
        assert_eq!(r.stats.draw_calls, 0, "{what}: the occluded frame drew");
        assert_eq!(r.gpu_error_count(), 0);
        assert!(
            expected.pixels == replayed.pixels,
            "{what}: the capture of the occluded frame differs from the frame ({} px)",
            differing_px(&expected, &replayed)
        );
        assert_eq!(*hdr_kinds.lock().unwrap(), [K::Offscreen, K::Capture], "{what}");
        assert_eq!(*after_kinds.lock().unwrap(), [K::Offscreen, K::Capture], "{what}");
        let replay_draws: Vec<_> = draws.lock().unwrap()[writers..].iter().map(|d| d.1).collect();
        assert_eq!(replay_draws, vec![FrameKind::CaptureReplay; writers], "{what}");
        // `S` now holds the frame: the scene capture copies it without rendering again.
        let scene = r.capture_scene_hdr_blocking().expect("scene capture");
        assert!(scene.pixels == expected_scene.pixels, "{what}: scene texture");
        assert_eq!(hdr_kinds.lock().unwrap().len(), 2, "{what}");

        // A scene capture right after an occluded frame renders the skipped scene views itself.
        paint(r);
        let mut renderer = app.resources.remove::<Renderer>().unwrap();
        renderer.render_frame(&app.world, &mut app.resources);
        let scene = renderer.capture_scene_hdr_blocking().expect("scene capture");
        assert!(
            scene.pixels == expected_scene.pixels,
            "{what}: scene capture of an occluded frame"
        );
        assert_eq!(
            *hdr_kinds.lock().unwrap(),
            [K::Offscreen, K::Capture, K::Capture],
            "{what}"
        );
        assert_eq!(renderer.gpu_error_count(), 0);

        // No primary view: the scene texture of an earlier frame is not returned.
        renderer.frame.simulate_occluded = false;
        renderer.frame.force_capture_replay = false;
        let cameras: Vec<_> = app
            .world
            .query::<(space3d_core::Entity, &crate::Camera3d)>()
            .iter()
            .map(|(e, _)| e)
            .collect();
        for e in cameras {
            app.world.despawn(e).unwrap();
        }
        renderer.render_frame(&app.world, &mut app.resources);
        assert!(renderer.capture_scene_hdr_blocking().is_err(), "{what}");
        assert_eq!(renderer.gpu_error_count(), 0);
    }
}

/// A render node drawing a solid full-screen triangle per slot (no bind groups, depth test
/// Always, no writes), counting `prepare` calls and logging the frame kind of every draw.
struct KindNode {
    slots: Vec<crate::PhaseSlot>,
    color: [f32; 4],
    prepares: std::sync::Arc<std::sync::atomic::AtomicU32>,
    draws: std::sync::Arc<std::sync::Mutex<Vec<(usize, crate::FrameKind, crate::PassTarget)>>>,
    pipelines: Vec<(crate::PassTarget, wgpu::RenderPipeline)>,
}

impl KindNode {
    fn new(slots: Vec<crate::PhaseSlot>, color: [f32; 4]) -> Self {
        Self {
            slots,
            color,
            prepares: Default::default(),
            draws: Default::default(),
            pipelines: Vec::new(),
        }
    }
}

impl crate::RenderNode for KindNode {
    fn slots(&self) -> &[crate::PhaseSlot] {
        &self.slots
    }

    fn prepare(&mut self, _: &mut crate::PrepareContext<'_>) {
        self.prepares.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    fn draw(&mut self, pass: &mut wgpu::RenderPass<'static>, ctx: &crate::DrawContext<'_>) {
        self.draws.lock().unwrap().push((ctx.slot, ctx.frame.kind, ctx.target));
        if !self.pipelines.iter().any(|(t, _)| *t == ctx.target) {
            let [r, g, b, a] = self.color;
            let module = ctx.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("kind node"),
                source: wgpu::ShaderSource::Wgsl(
                    format!(
                        "{}\n@fragment fn fs() -> @location(0) vec4<f32> {{ return vec4<f32>({r:?}, {g:?}, {b:?}, {a:?}); }}",
                        crate::FULLSCREEN_WGSL
                    )
                    .into(),
                ),
            });
            let t = ctx.target;
            let pipeline = ctx.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("kind node"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_fullscreen"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: t.depth_stencil(wgpu::CompareFunction::Always, false),
                multisample: t.multisample(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(t.color_target(None))],
                }),
                multiview_mask: None,
                cache: space3d_pipeline_cache::of(ctx.device).as_ref(),
            });
            self.pipelines.push((t, pipeline));
        }
        let (_, p) = self.pipelines.iter().find(|(t, _)| *t == ctx.target).unwrap();
        pass.set_pipeline(p);
        pass.draw(0..3, 0..1);
    }
}

/// Capture replays never call `prepare` (or `prepare_view`): they call `draw` again with
/// `FrameKind::CaptureReplay`, SceneRead passes included, and give the frame's pixels — with
/// and without MSAA (graphics spec §1.10).
#[test]
fn prepare_once_per_frame_not_in_replay() {
    use crate::{FrameKind, PhaseSlot, RenderPhase, SceneReads};
    for samples in [1, 4] {
        let Some(mut app) = split_screen_app(64, 48, samples) else {
            return;
        };
        // One view: with MSAA, views sharing the target draw depth readers in-pass instead.
        let cameras: Vec<_> = app
            .world
            .query::<(space3d_core::Entity, &crate::Camera3d)>()
            .iter()
            .map(|(e, _)| e)
            .collect();
        for e in cameras.iter().skip(1) {
            app.world.despawn(*e).unwrap();
        }
        app.world.get::<&mut crate::Camera3d>(cameras[0]).unwrap().viewport = None;
        let node = KindNode::new(
            vec![
                PhaseSlot::new(RenderPhase::Opaque, 5),
                PhaseSlot::new(RenderPhase::Transparent, 5).reading(SceneReads::DEPTH),
            ],
            [0.0, 0.0, 0.0, 0.0],
        );
        let (prepares, draws) = (node.prepares.clone(), node.draws.clone());
        app.resources.expect_mut::<crate::RenderNodes>().insert("kind", node);
        let frame = crate::render_to_image(&mut app).expect("capture");
        let r = app.resources.expect_mut::<Renderer>();
        let read_passes = r.stats.scene_read_passes;
        r.frame.force_capture_replay = true;
        let replayed = r.capture_blocking().expect("replayed capture");
        assert_eq!(r.gpu_error_count(), 0);
        assert_eq!(prepares.load(std::sync::atomic::Ordering::Relaxed), 1, "×{samples}");
        let kinds: Vec<_> = draws.lock().unwrap().iter().map(|(s, k, _)| (*s, *k)).collect();
        assert_eq!(
            kinds,
            [
                (0, FrameKind::Frame),
                (1, FrameKind::Frame),
                (0, FrameKind::CaptureReplay),
                (1, FrameKind::CaptureReplay)
            ],
            "×{samples}"
        );
        // With MSAA the depth is resolved for the SceneRead pass; GL draws in-pass instead.
        let resolves = r.frame_graphics.msaa_depth_resolve;
        assert_eq!(
            read_passes,
            u32::from(samples == 1 || resolves),
            "×{samples}: a SceneRead pass"
        );
        assert!(
            frame.pixels == replayed.pixels,
            "×{samples}: the replay differs from the frame"
        );
    }
}

/// The Distortion phase writes the post group's distortion buffer: a writer adding a constant
/// `distortion_encode` output fills the half-resolution buffer with it (split signs), and the
/// composite binds it.
#[test]
fn distortion_buffer_holds_the_writers_output() {
    use crate::{PhaseSlot, RenderPhase};
    let Some(mut app) = headless_app(64, 48) else { return };
    app.world.spawn((
        space3d_core::Transform::from_xyz(0.0, 0.0, 5.0),
        crate::Camera3d::default(),
        crate::PostProcess::default(),
    ));
    // A writer drawing distortion_encode((0.01, -0.02), 1) = (0.16, 0, 0, 0.32) with the
    // distortion blend (One/One); the node draws a raw color: the encoded value.
    let (r, a) = (0.01 / 0.0625, 0.02 / 0.0625);
    let node = KindNode::new(vec![PhaseSlot::new(RenderPhase::Distortion, 0)], [r, 0.0, 0.0, a]);
    let draws = node.draws.clone();
    app.resources.expect_mut::<crate::RenderNodes>().insert("writer", node);
    crate::render_to_image(&mut app).expect("capture");
    let r = app.resources.expect::<Renderer>();
    assert_eq!(r.stats.distortion_passes, 1);
    let (_, kind, target) = draws.lock().unwrap()[0];
    assert_eq!(
        (kind, target.color),
        (crate::FrameKind::Frame, crate::DISTORTION_FORMAT)
    );
    let camera = r.frame.plan.cameras[0].id;
    let (view, size, _) = r.post.distortion_view(camera).expect("distortion buffer");
    assert_eq!(size, (32, 24));
    let texture = view.texture();
    let padded = align_up(size.0 as u64 * 4, 256);
    let buffer = r.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: padded * size.1 as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = r.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded as u32),
                rows_per_image: None,
            },
        },
        texture.size(),
    );
    r.queue.submit([encoder.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    r.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let data = buffer.slice(..).get_mapped_range().unwrap();
    for y in 0..size.1 as usize {
        for x in 0..size.0 as usize {
            let p = &data[y * padded as usize + x * 4..][..4];
            assert_eq!(p, [41, 0, 0, 82], "({x}, {y})");
        }
    }
    drop(data);
    assert_eq!(r.gpu_error_count(), 0);
}

/// The distortion buffer is sized from the post group's rect in the scene texture `S` (half of
/// it by default, all of it with `DistortionResolution::Full`), so it follows the render scale
/// like the scene the writers distort — and like the scene depth they occlude against, at a fixed
/// ratio of 2 (or 1). A quarter-size post camera on a 64×48 target at render scale 0.5 has a
/// 16×12 rect in `S`: an 8×6 buffer (16×12 at full resolution).
#[test]
fn distortion_buffer_is_sized_from_the_scene_rect() {
    use crate::{DistortionResolution, PhaseSlot, RenderPhase};
    for (resolution, size) in [
        (DistortionResolution::Half, (8, 6)),
        (DistortionResolution::Full, (16, 12)),
    ] {
        let Some(mut app) = headless_app(64, 48) else { return };
        app.resources.expect_mut::<crate::FrameSettings>().render_scale = 0.5;
        let mut post = crate::PostProcess::default();
        post.distortion.resolution = resolution;
        app.world.spawn((
            space3d_core::Transform::from_xyz(0.0, 0.0, 5.0),
            crate::Camera3d {
                viewport: Some([0.5, 0.0, 0.5, 0.5]),
                ..Default::default()
            },
            post,
        ));
        let node = KindNode::new(vec![PhaseSlot::new(RenderPhase::Distortion, 0)], [0.0; 4]);
        let draws = node.draws.clone();
        app.resources.expect_mut::<crate::RenderNodes>().insert("writer", node);
        crate::render_to_image(&mut app).expect("capture");
        let r = app.resources.expect::<Renderer>();
        assert_eq!(r.stats.distortion_passes, 1);
        assert_eq!(draws.lock().unwrap().len(), 1);
        let (_, actual, _) = r
            .post
            .distortion_view(r.frame.plan.cameras[0].id)
            .expect("distortion buffer");
        assert_eq!(actual, size, "{resolution:?}");
        assert_eq!(r.gpu_error_count(), 0);
    }
}

/// HdrScene overlays in capture replays (graphics spec §1.5, §1.10): a Direct primary group
/// replays them (kind `Capture`) after its re-recorded views; an intermediate group does not
/// call them again — they are already in the persisted scene color, which the replay only
/// composites (risk R12). Either way the capture equals the frame.
#[test]
fn hdr_scene_overlay_not_replayed_in_hdr() {
    use crate::OverlayTargetKind as K;
    for post in [false, true] {
        let Some(mut app) = split_screen_app(64, 48, 1) else {
            return;
        };
        if post {
            let cams: Vec<_> = app
                .world
                .query::<(space3d_core::Entity, &crate::Camera3d)>()
                .iter()
                .map(|(e, _)| e)
                .collect();
            // No bloom: the yellow square's own glow would tint the pixel checked below.
            for e in cams {
                app.world
                    .insert_one(e, crate::PostProcess::default().without_bloom())
                    .unwrap();
            }
        }
        let kinds = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        app.resources.expect_mut::<crate::RenderOverlays>().insert(
            "hdr",
            0,
            RectOverlay {
                rect: [24, 16, 16, 16],
                pipeline: None,
                kinds: kinds.clone(),
                stage: crate::OverlayStage::HdrScene,
            },
        );
        let frame = crate::render_to_image(&mut app).expect("capture");
        // Yellow, tonemapped with the scene (AgX, dithered) when post runs.
        let yellow = if post {
            crate::Tonemapper::AgX.apply(Vec3::new(1.0, 1.0, 0.0))
        } else {
            Vec3::new(1.0, 1.0, 0.0)
        };
        let px = frame.get(30, 20);
        for (c, v) in px.iter().zip(yellow.to_array()) {
            let v = (crate::linear_to_srgb(v) * 255.0).round() as u8;
            assert!(c.abs_diff(v) <= 1, "post {post}: {px:?} vs {yellow}");
        }
        let r = app.resources.expect_mut::<Renderer>();
        r.frame.force_capture_replay = true;
        let replayed = r.capture_blocking().expect("replayed capture");
        assert_eq!(r.gpu_error_count(), 0);
        assert!(frame.pixels == replayed.pixels, "post {post}: the replay differs");
        let expected: &[K] = if post {
            &[K::Offscreen]
        } else {
            &[K::Offscreen, K::Capture]
        };
        assert_eq!(*kinds.lock().unwrap(), expected, "post {post}");
    }
}

/// Depth views (shadow maps) are drawn once per frame, before the camera views, and never by a
/// capture replay (graphics spec §1.12): the replay reuses the frame's maps. Camera views and
/// depth views bind group 0 from one cache keyed by the lighting's resources (with the neutral
/// lighting: one bind group for every view).
#[test]
fn depth_views_are_never_replayed_and_share_view_bind_groups() {
    let Some(mut app) = headless_app(32, 32) else { return };
    let cube = app
        .resources
        .expect_mut::<RenderAssets>()
        .add_mesh(space3d_core::MeshData::cube(1.0));
    app.world.spawn((
        space3d_core::Transform::default(),
        crate::Mesh3d(cube),
        crate::Material::default(),
    ));
    app.world.spawn((
        space3d_core::Transform::from_xyz(0.0, 0.0, 5.0),
        crate::Camera3d::default(),
    ));
    let light = glam::camera::rh::proj::directx::orthographic(-2.0, 2.0, -2.0, 2.0, 0.0, 10.0)
        * glam::camera::rh::view::look_at_mat4(glam::Vec3::new(0.0, 5.0, 0.0), glam::Vec3::ZERO, glam::Vec3::NEG_Z);
    let r = app.resources.expect_mut::<Renderer>();
    crate::testing::add_depth_view(r, light, 16, Default::default());
    crate::testing::add_depth_view(r, light, 32, Default::default());
    crate::render_to_image(&mut app).expect("capture");
    let r = app.resources.expect_mut::<Renderer>();
    assert_eq!(r.frame.depth_passes_encoded, 2);
    assert_eq!(
        r.frame.view_bgs.len(),
        1,
        "camera and depth views share the neutral bind group"
    );
    r.frame.force_capture_replay = true;
    r.capture_blocking().expect("replayed capture");
    assert_eq!(r.frame.depth_passes_encoded, 2, "the replay draws no depth view");
    assert_eq!(r.gpu_error_count(), 0);
    crate::render_to_image(&mut app).expect("capture");
    assert_eq!(app.resources.expect::<Renderer>().frame.depth_passes_encoded, 4);
}
