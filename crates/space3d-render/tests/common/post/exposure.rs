use super::*;

/// Radiances of the auto-exposure scene at brightness 1: the backdrop (clear color), a grey
/// slab, the probe (whose displayed value measures the applied exposure), a bright panel and
/// a small light (cut by the high percentile).
const AE_BACKDROP: f32 = 0.02;
const AE_SLAB: f32 = 0.3;
const AE_PROBE: f32 = 0.05;
const AE_BRIGHT: f32 = 2.0;
const AE_LIGHT: f32 = 60.0;
/// Pixels inside the probe quad (in the 128 × 64 frame).
const AE_PROBE_RECT: [u32; 4] = [86, 15, 20, 12];

struct AeScene {
    camera: Entity,
    quads: [(Entity, f32); 4],
}

impl AeScene {
    fn spawn(app: &mut App, post: PostProcess) -> Self {
        let quads = [
            (AE_SLAB, Vec2::new(-1.0, 0.0), Vec2::new(1.5, 1.7)),
            (AE_PROBE, Vec2::new(1.0, 0.35), Vec2::new(0.8, 0.5)),
            (AE_BRIGHT, Vec2::new(1.0, -0.55), Vec2::new(0.6, 0.4)),
            (AE_LIGHT, Vec2::new(0.2, 0.7), Vec2::new(0.1, 0.1)),
        ]
        .map(|(v, center, size)| (quad(app, Vec3::splat(v), center, size), v));
        let camera = camera(
            app,
            0.0,
            Vec4::new(AE_BACKDROP, AE_BACKDROP, AE_BACKDROP, 1.0),
            Some(post),
        );
        Self { camera, quads }
    }

    /// Every radiance × `f`.
    fn brightness(&self, app: &mut App, f: f32) {
        for (e, v) in self.quads {
            app.world
                .insert_one(e, Material::unlit(Vec3::splat(v * f).extend(1.0)))
                .unwrap();
        }
        let b = AE_BACKDROP * f;
        app.world.get::<&mut Camera3d>(self.camera).unwrap().clear_color = Some(Vec4::new(b, b, b, 1.0));
    }
}

/// Auto exposure meters the scene like the exact rule (`reference_ev`: percentile window,
/// center weighting, black excluded) within ±0.1 EV on the compute path and ±0.5 EV on the
/// render-pass path (no percentile window: there it matches the untrimmed rule within
/// 0.15 EV): the first frame snaps, a 4× brighter scene is followed gradually (to-bright rate
/// 3/s: 1/60 s closes 3.4 % of the gap) and converges, and so does the way back (rate 1/s).
/// The composite applies 2^E (the displayed probe) and `camera_exposure` reads it back.
pub fn auto_exposure_converges_and_matches_reference(make: MakeApp, no_compute: bool) {
    let Some(mut app) = make(W, H) else { return };
    frame_settings(&mut app).read_exposure = true;
    frame_settings(&mut app).downlevel.no_compute = no_compute;
    let compute = meters_with_compute(&app, no_compute);
    let tolerance = if compute { 0.1 } else { 0.5 };
    let ae = AutoExposure::on();
    let scene = AeScene::spawn(&mut app, post_ae(ae));
    app.step_ticks(1);
    let img = render(&mut app);
    let hdr = scene_hdr(&mut app);
    let want = reference_ev(&hdr, &ae, true);
    let untrimmed = reference_ev(&hdr, &ae, false);
    let got = displayed_ev(&img, AE_PROBE_RECT, AE_PROBE);
    eprintln!("compute {compute}: metered {got:.3} EV, reference {want:.3} (untrimmed {untrimmed:.3})");
    assert!((got - want).abs() <= tolerance, "first frame: {got} vs {want}");
    if !compute {
        assert!((got - untrimmed).abs() <= 0.15, "render passes: {got} vs {untrimmed}");
    }
    let s = stats(&app);
    if compute {
        assert_eq!((s.compute_passes, s.post_passes), (1, 1), "{s:?}");
    } else {
        // 128 × 64: a 32 × 16 level, reduced once to 4 × 2, then the adapt pass.
        assert_eq!((s.compute_passes, s.post_passes), (0, 4), "{s:?}");
    }
    // The readback (1–3 frames late) reports the same exposure.
    app.step_ticks(4);
    let read = app
        .resources
        .expect::<Renderer>()
        .camera_exposure(scene.camera)
        .expect("read back");
    assert!((read - got).abs() < 0.03, "read back {read} vs displayed {got}");

    // 4× brighter: the target drops by 2 EV; the exposure follows gradually.
    scene.brightness(&mut app, 4.0);
    app.step_ticks(1);
    let one = displayed_ev(&render(&mut app), AE_PROBE_RECT, AE_PROBE * 4.0);
    assert!(
        one < got - 0.03 && one > got - 0.2,
        "one frame later: {one} (from {got})"
    );
    app.step_ticks(150);
    let img = render(&mut app);
    let want4 = reference_ev(&scene_hdr(&mut app), &ae, true);
    assert!((want4 - (want - 2.0)).abs() < 0.05, "reference {want4} vs {want} − 2");
    let got4 = displayed_ev(&img, AE_PROBE_RECT, AE_PROBE * 4.0);
    assert!(
        (got4 - want4).abs() <= tolerance,
        "converged to bright: {got4} vs {want4}"
    );
    assert!(
        (got4 - (got - 2.0)).abs() < 0.06,
        "the same metering 2 EV lower: {got4} vs {got}"
    );
    // Back to dark (rate 1/s: 6 s leave 1/64 of the gap).
    scene.brightness(&mut app, 1.0);
    app.step_ticks(360);
    let back = displayed_ev(&render(&mut app), AE_PROBE_RECT, AE_PROBE);
    assert!((back - got).abs() < 0.06, "back: {back} vs {got}");
    assert_eq!(app.resources.expect::<Renderer>().gpu_error_count(), 0);
}

/// `AutoExposure::instant()` converges in the frame the scene changes (even when
/// `Time::frame` does not advance), and any camera's first frame snaps: a one-shot capture
/// is exposed correctly.
pub fn instant_converges_frame_1(make: MakeApp) {
    let Some(mut app) = make(W, H) else { return };
    let compute = meters_with_compute(&app, false);
    let tolerance = if compute { 0.1 } else { 0.5 };
    let ae = AutoExposure::on();
    // Default adaptation, first frame (no step: `render_to_image` only).
    let scene = AeScene::spawn(&mut app, post_ae(ae));
    let img = render(&mut app);
    let want = reference_ev(&scene_hdr(&mut app), &ae, true);
    let first = displayed_ev(&img, AE_PROBE_RECT, AE_PROBE);
    assert!((first - want).abs() <= tolerance, "snap: {first} vs {want}");
    // Default adaptation without time: the change is not followed at all.
    scene.brightness(&mut app, 4.0);
    let frozen = displayed_ev(&render(&mut app), AE_PROBE_RECT, AE_PROBE * 4.0);
    assert!(
        (frozen - first).abs() < 0.02,
        "dt = 0 adapts nothing: {frozen} vs {first}"
    );
    // Instant: converged in the frame.
    set_post(&mut app, scene.camera, post_ae(ae.instant()));
    let now = displayed_ev(&render(&mut app), AE_PROBE_RECT, AE_PROBE * 4.0);
    assert!((now - (first - 2.0)).abs() < 0.06, "instant: {now} vs {first} − 2");
    scene.brightness(&mut app, 1.0);
    let again = displayed_ev(&render(&mut app), AE_PROBE_RECT, AE_PROBE);
    assert!((again - first).abs() < 0.02, "{again} vs {first}");
}

/// With auto exposure and animated grain and dither on, rendering the same frame twice gives
/// identical images (no adaptation and the same seeds when `Time::frame` does not advance),
/// and so do two apps stepped through the same ticks.
pub fn render_to_image_is_idempotent_with_ae_and_grain(make: MakeApp) {
    let run = |make: MakeApp| {
        let mut app = make(W, H)?;
        let post = PostProcess::default()
            .with_auto_exposure(AutoExposure::on())
            .with_film_grain(FilmGrain {
                enabled: true,
                animated: true,
                ..FilmGrain::default()
            });
        let scene = AeScene::spawn(&mut app, post);
        app.step_ticks(10);
        scene.brightness(&mut app, 3.0);
        app.step_ticks(7);
        let a = render(&mut app);
        let b = render(&mut app);
        assert_eq!(a, b, "render_to_image twice");
        Some(a)
    };
    let Some(first) = run(make) else { return };
    let second = run(make).expect("adapter");
    assert_eq!(first, second, "the same ticks give the same image");
}

/// Auto exposure feeds the bloom prefilter: a dim scene is brightened by about 3 EV, so a 0.5
/// panel (below the threshold at 0 EV) blooms; with the same compensation but no auto
/// exposure it does not.
pub fn auto_exposure_feeds_bloom(make: MakeApp) {
    let Some(mut app) = make(W, H) else { return };
    quad(&mut app, Vec3::splat(0.5), Vec2::ZERO, Vec2::splat(0.25));
    let ae = AutoExposure {
        metering: Metering::Average,
        ..AutoExposure::on()
    };
    let bloom = Bloom::glow().with_threshold(1.0, 0.0);
    let cam = camera(
        &mut app,
        0.0,
        Vec4::new(0.02, 0.02, 0.02, 1.0),
        Some(post(bloom).with_auto_exposure(ae)),
    );
    let img = render(&mut app);
    let bg = lin(&img, 4, 4).x;
    // Mostly 0.02: exposed toward 0.18, the panel far above 1.
    assert!(bg > 0.1, "backdrop brightened: {bg}");
    let halo = lin(&img, 56, 32).x - bg;
    assert!(halo > 0.02, "the exposed panel blooms: {halo}");
    set_post(&mut app, cam, post(bloom));
    let manual = render(&mut app);
    assert_eq!(lin(&manual, 56, 32).x, lin(&manual, 4, 4).x, "0.5 at 0 EV: no bloom");
}

/// Each post group meters its own rect and keeps its own history: a split screen of a dark
/// and a bright view exposes them about 2 EV apart; the Ldr fallback has no auto exposure
/// (the manual exposure applies).
pub fn auto_exposure_per_post_group(make: MakeApp) {
    let Some(mut app) = make(W, H) else { return };
    frame_settings(&mut app).read_exposure = true;
    let ae = AutoExposure {
        metering: Metering::Average,
        ..AutoExposure::on().instant()
    };
    // The left camera sees a 0.05 wall, the right one (x = 50) a 0.2 wall.
    quad(&mut app, Vec3::splat(0.05), Vec2::ZERO, Vec2::splat(4.0));
    quad(&mut app, Vec3::splat(0.2), Vec2::new(50.0, 0.0), Vec2::splat(4.0));
    let left = camera(&mut app, 0.0, BLACK, Some(post_ae(ae)));
    let right = camera(&mut app, 50.0, BLACK, Some(post_ae(ae)));
    for (e, viewport, order) in [(left, [0.0, 0.0, 0.5, 1.0], 0), (right, [0.5, 0.0, 0.5, 1.0], 1)] {
        let mut c = app.world.get::<&mut Camera3d>(e).unwrap();
        c.viewport = Some(viewport);
        c.order = order;
    }
    let img = render(&mut app);
    let (l, r) = (lin(&img, 32, 32).x, lin(&img, 96, 32).x);
    // Both exposed to middle grey.
    assert!((l - 0.18).abs() < 0.02 && (r - 0.18).abs() < 0.02, "{l} {r}");
    app.step_ticks(4);
    let renderer = app.resources.expect::<Renderer>();
    let (el, er) = (
        renderer.camera_exposure(left).unwrap(),
        renderer.camera_exposure(right).unwrap(),
    );
    assert!((el - er - 2.0).abs() < 0.1, "{el} vs {er}");
    // The Ldr fallback: manual exposure, reported as such.
    frame_settings(&mut app).downlevel.no_float_targets = true;
    set_post(&mut app, left, post_ae(ae).with_exposure(1.0));
    app.step_ticks(4);
    let img = render(&mut app);
    assert!((lin(&img, 32, 32).x - 0.1).abs() < 0.01, "0.05 at +1 EV");
    assert_eq!(app.resources.expect::<Renderer>().camera_exposure(left), Some(1.0));
}

/// `Renderer::reset_post_history` and turning auto exposure back on snap to the target;
/// after warm-up metering creates no textures, reallocates nothing and a still scene
/// uploads nothing (a steady `dt` leaves the adaptation factors unchanged).
pub fn auto_exposure_history_and_steady_state(make: MakeApp, no_compute: bool) {
    let Some(mut app) = make(W, H) else { return };
    frame_settings(&mut app).downlevel.no_compute = no_compute;
    frame_settings(&mut app).read_exposure = true;
    let ae = AutoExposure::on();
    let scene = AeScene::spawn(&mut app, post_ae(ae));
    app.step_ticks(3);
    let settled = displayed_ev(&render(&mut app), AE_PROBE_RECT, AE_PROBE);
    scene.brightness(&mut app, 4.0);
    app.step_ticks(5);
    let partial = displayed_ev(&render(&mut app), AE_PROBE_RECT, AE_PROBE * 4.0);
    assert!(partial > settled - 1.0, "still adapting: {partial} vs {settled}");
    app.resources.expect_mut::<Renderer>().reset_post_history(scene.camera);
    app.step_ticks(1);
    let snapped = displayed_ev(&render(&mut app), AE_PROBE_RECT, AE_PROBE * 4.0);
    assert!(
        (snapped - (settled - 2.0)).abs() < 0.06,
        "reset snaps: {snapped} vs {settled} − 2"
    );
    // Off (manual 0 EV), then on again: snaps.
    scene.brightness(&mut app, 1.0);
    set_post(&mut app, scene.camera, post_ae(ae).without_bloom());
    app.world
        .get::<&mut PostProcess>(scene.camera)
        .unwrap()
        .auto_exposure
        .enabled = false;
    app.step_ticks(2);
    let manual = displayed_ev(&render(&mut app), AE_PROBE_RECT, AE_PROBE);
    assert!(manual.abs() < 0.03, "manual 0 EV: {manual}");
    set_post(&mut app, scene.camera, post_ae(ae));
    app.step_ticks(1);
    let on = displayed_ev(&render(&mut app), AE_PROBE_RECT, AE_PROBE);
    assert!((on - settled).abs() < 0.03, "re-enabled snaps: {on} vs {settled}");
    // Steady state.
    app.step_ticks(8);
    for _ in 0..4 {
        app.step_ticks(1);
        let s = stats(&app);
        assert_eq!(
            (
                s.textures_created,
                s.cpu_reallocations,
                s.buffer_reallocations,
                s.bytes_uploaded
            ),
            (0, 0, 0, 0),
            "{s:?}"
        );
    }
    assert_eq!(app.resources.expect::<Renderer>().gpu_error_count(), 0);
}
