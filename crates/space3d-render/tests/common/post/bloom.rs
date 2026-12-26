use super::*;

/// Bloom with a hard threshold at 1 (no knee).
fn hard() -> Bloom {
    Bloom::glow().with_threshold(1.0, 0.0)
}

/// The largest linear value outside the pixel rect `[x, y, w, h]` (grown by `margin`).
fn max_outside(img: &ImageData, [x, y, w, h]: [u32; 4], margin: u32) -> f32 {
    let (x0, y0) = (x.saturating_sub(margin), y.saturating_sub(margin));
    let (x1, y1) = (x + w + margin, y + h + margin);
    let mut m = 0.0f32;
    for py in 0..img.height {
        for px in 0..img.width {
            if (x0..x1).contains(&px) && (y0..y1).contains(&py) {
                continue;
            }
            m = m.max(lin(img, px, py).max_element());
        }
    }
    m
}

/// Bloom only takes what is above the threshold: a 0.8 quad adds nothing to the chain
/// (hard knee: bit-identical to no bloom; default knee: a faint halo), an 8.0 quad glows
/// beyond its edges, fading with distance, and in one scene the 0.8 quad changes no pixel
/// outside itself. The glow spans the same fraction of the frame as at 1080p (the reference
/// chain, `chain_size`): in this 64-px-high frame it fades out about 10 px from the quad.
pub fn bloom_only_above_threshold(make: MakeApp) {
    let Some(mut app) = make(W, H) else { return };
    // 8 × 8 px quads: 0.25 units at 32 px per unit.
    let size = Vec2::splat(0.25);
    let dim = quad(&mut app, Vec3::splat(0.8), Vec2::new(0.0, 0.0), size);
    let cam = camera(&mut app, 0.0, BLACK, Some(post(hard())));
    let bloomed = render(&mut app);
    // A 128 × 64 rect: the reference chain's 34-px level (standing for the four finer ones)
    // is taken at the prefilter's 32-px half of the rect (never resampled up), then a 16-px
    // level.
    assert_eq!(stats(&app).post_passes, 4, "prefilter, 1 down, 1 up, composite");
    set_post(&mut app, cam, post(hard()).without_bloom());
    let plain = render(&mut app);
    assert_eq!(stats(&app).post_passes, 1);
    assert_eq!(bloomed, plain, "0.8 is below a hard threshold of 1: no bloom at all");
    // The default soft knee (0.5) lets a little of 0.8 through, far less than 8.0 gets.
    set_post(&mut app, cam, post(Bloom::glow()));
    let knee = max_outside(&render(&mut app), [60, 28, 8, 8], 0);
    assert!(knee > 0.0 && knee < 0.01, "0.8 in the knee: halo {knee}");

    app.world
        .insert_one(dim, Material::unlit(Vec4::new(8.0, 8.0, 8.0, 1.0)))
        .unwrap();
    set_post(&mut app, cam, post(hard()));
    let hot = render(&mut app);
    let near = lin(&hot, 58, 32).x;
    let far = lin(&hot, 55, 32).x;
    let farther = lin(&hot, 52, 32).x;
    assert!(near > 0.15, "right next to the 8.0 quad: {near}");
    assert!(
        near > far && far > farther && farther > 0.0,
        "{near} > {far} > {farther} > 0"
    );
    // The glow of a white source stays neutral (within the chain format's precision).
    let c = lin(&hot, 58, 32);
    assert!((c.max_element() - c.min_element()) < 0.02 * c.max_element(), "{c}");

    // Both quads: the 0.8 one (right) adds nothing to the chain.
    let dim = quad(&mut app, Vec3::splat(0.8), Vec2::new(1.25, 0.0), size);
    let both = render(&mut app);
    app.world.despawn(dim).unwrap();
    let only_hot = render(&mut app);
    for y in 0..H {
        for x in 0..W {
            if (100..108).contains(&x) && (28..36).contains(&y) {
                continue;
            }
            assert_eq!(both.get(x, y), only_hot.get(x, y), "({x}, {y})");
        }
    }
}

/// The threshold applies to exposed values and the composite adds bloom after exposure
/// (never exposed twice): radiance 0.8 at +2 stops blooms exactly like 3.2 at 0 stops, and
/// 3.2 at −2 stops like 0.8 (not at all with a hard threshold).
pub fn bloom_is_in_exposed_units(make: MakeApp) {
    let Some(mut app) = make(W, H) else { return };
    let q = quad(&mut app, Vec3::splat(0.8), Vec2::ZERO, Vec2::splat(0.25));
    let cam = camera(&mut app, 0.0, BLACK, Some(post(hard()).with_exposure(2.0)));
    let exposed = render(&mut app);
    app.world
        .insert_one(q, Material::unlit(Vec4::new(3.2, 3.2, 3.2, 1.0)))
        .unwrap();
    set_post(&mut app, cam, post(hard()));
    let scaled = render(&mut app);
    assert!(max_diff(&exposed, &scaled) <= 1, "{}", max_diff(&exposed, &scaled));
    assert!(max_outside(&scaled, [60, 28, 8, 8], 0) > 0.05, "3.2 blooms");
    set_post(&mut app, cam, post(hard()).with_exposure(-2.0));
    let dark = render(&mut app);
    set_post(&mut app, cam, post(hard()).with_exposure(-2.0).without_bloom());
    assert_eq!(dark, render(&mut app), "3.2 at -2 stops is 0.8: below the threshold");
}

/// A scene of moderate contrast (every radiance below 1, so nothing clips): the
/// energy-conserving composite (`mix(scene, bloom, intensity)`) keeps the mean within 2 % at
/// any intensity, while the additive composite with threshold 0 adds `intensity × mean`.
pub fn energy_conserving_preserves_mean(make: MakeApp) {
    let Some(mut app) = make(W, H) else { return };
    let grey = Vec4::new(0.2, 0.2, 0.2, 1.0);
    quad(
        &mut app,
        Vec3::new(0.45, 0.1, 0.05),
        Vec2::new(-1.0, 0.2),
        Vec2::new(1.2, 1.0),
    );
    quad(
        &mut app,
        Vec3::new(0.05, 0.4, 0.1),
        Vec2::new(0.6, -0.3),
        Vec2::new(1.0, 0.8),
    );
    quad(
        &mut app,
        Vec3::new(0.3, 0.35, 0.45),
        Vec2::new(1.4, 0.5),
        Vec2::new(0.5, 0.5),
    );
    quad(&mut app, Vec3::splat(0.45), Vec2::new(-0.2, -0.6), Vec2::new(0.3, 0.3));
    let cam = camera(&mut app, 0.0, grey, Some(post(Bloom::natural()).without_bloom()));
    let plain = render(&mut app);
    let m0 = mean_all(&plain);
    for intensity in [0.15, 0.5, 1.0] {
        set_post(&mut app, cam, post(Bloom::natural().with_intensity(intensity)));
        let img = render(&mut app);
        let m = mean_all(&img);
        let err = (m - m0).abs() / m0;
        assert!(err.max_element() < 0.02, "intensity {intensity}: mean {m} vs {m0}");
        assert_ne!(img, plain, "intensity {intensity}: bloom ran");
    }
    // Additive, threshold 0, intensity 1: the chain is a normalized average, so the mean
    // doubles — up to the compact chain's precision: `Rg11b10Ufloat` (5–6 mantissa bits)
    // converts by truncation on some GPUs (Apple: about −5 %, −7 % in blue, over the chain's
    // writes); the energy-conserving chain above is `Rgba16Float` for that reason.
    let additive = Bloom {
        composite: BloomComposite::Additive,
        ..Bloom::natural().with_intensity(1.0)
    };
    set_post(&mut app, cam, post(additive));
    let added = (mean_all(&render(&mut app)) - m0) / m0;
    for c in added.to_array() {
        assert!(
            (0.9..=1.02).contains(&c),
            "additive: the mean grows by {added} × itself"
        );
    }
}

/// Split screen: a very bright quad at the inner edge of one half never lights the other
/// half (every bloom tap is clamped to its post group's rect), at render scale 1 and 0.5,
/// either way round.
pub fn bloom_does_not_bleed_across_viewports(make: MakeApp) {
    let Some(mut app) = make(W, H) else { return };
    let bloom = Bloom::glow().with_intensity(1.0).with_scatter(0.9);
    // The left camera (x = 0) sees 2 world units: its right edge is x = 1. The right one
    // (x = 50) looks at empty space.
    let q = quad(&mut app, Vec3::splat(64.0), Vec2::new(0.9, 0.0), Vec2::new(0.2, 0.4));
    let left = camera(&mut app, 0.0, BLACK, Some(post(bloom)));
    let right = camera(&mut app, 50.0, BLACK, Some(post(bloom)));
    for (e, viewport, order) in [(left, [0.0, 0.0, 0.5, 1.0], 0), (right, [0.5, 0.0, 0.5, 1.0], 1)] {
        let mut c = app.world.get::<&mut Camera3d>(e).unwrap();
        c.viewport = Some(viewport);
        c.order = order;
    }
    for scale in [1.0, 0.5] {
        frame_settings(&mut app).render_scale = scale;
        for bright_left in [true, false] {
            let (x, dark) = if bright_left { (0.9, W / 2..W) } else { (49.1, 0..W / 2) };
            app.world.get::<&mut Transform>(q).unwrap().translation.x = x;
            let img = render(&mut app);
            assert_eq!(stats(&app).post_groups, 2);
            for y in 0..H {
                for px in dark.clone() {
                    assert_eq!(
                        img.get(px, y),
                        [0, 0, 0, 255],
                        "scale {scale}, bright {}: bled into ({px}, {y})",
                        if bright_left { "left" } else { "right" }
                    );
                }
            }
            // The bright half glows around the quad (its pixels below the quad's 1.0).
            let half = if bright_left { 0..W / 2 } else { W / 2..W };
            let glow = (0..H)
                .flat_map(|y| half.clone().map(move |x| (x, y)))
                .map(|(x, y)| lin(&img, x, y).x)
                .filter(|v| *v < 0.9)
                .fold(0.0f32, f32::max);
            assert!(glow > 0.05, "scale {scale}: no glow around the quad ({glow})");
        }
    }
}

/// HdrScene overlays draw into the scene color before post, so they bloom; the same fill as
/// an AfterTonemap overlay (after post) does not.
pub fn hdr_scene_overlays_feed_bloom(make: MakeApp) {
    let Some(mut app) = make(W, H) else { return };
    camera(&mut app, 0.0, BLACK, Some(post(Bloom::glow())));
    let rect = [56, 24, 16, 16];
    let overlays = app.resources.expect_mut::<RenderOverlays>();
    overlays.insert(
        "fill",
        0,
        FillOverlay::new(OverlayStage::HdrScene, rect, [8.0, 8.0, 8.0, 1.0]),
    );
    let hdr = render(&mut app);
    assert_eq!(lin(&hdr, 64, 32), Vec3::ONE, "the fill itself");
    let halo = lin(&hdr, 52, 32).x;
    assert!(halo > 0.05, "HdrScene fill blooms: {halo}");
    let overlays = app.resources.expect_mut::<RenderOverlays>();
    overlays.insert(
        "fill",
        0,
        FillOverlay::new(OverlayStage::AfterTonemap, rect, [8.0, 8.0, 8.0, 1.0]),
    );
    let after = render(&mut app);
    assert_eq!(lin(&after, 64, 32), Vec3::ONE);
    assert_eq!(max_outside(&after, rect, 0), 0.0, "AfterTonemap: drawn after bloom");
}

/// The Ldr fallback (no float render targets, or `HdrMode::Ldr`) has no bloom: the same image
/// as without it, the composite as the only post pass and no chain memory.
pub fn bloom_off_in_ldr_fallback(make: MakeApp) {
    let Some(mut app) = make(W, H) else { return };
    quad(&mut app, Vec3::splat(8.0), Vec2::ZERO, Vec2::splat(0.25));
    let cam = camera(&mut app, 0.0, BLACK, Some(post(Bloom::glow())));
    let hdr = render(&mut app);
    assert_eq!(stats(&app).post_passes, 4);
    assert!(max_outside(&hdr, [60, 28, 8, 8], 0) > 0.05, "Hdr: bloom");
    frame_settings(&mut app).downlevel.no_float_targets = true;
    let ldr = render(&mut app);
    let (passes, bytes) = (stats(&app).post_passes, stats(&app).target_bytes);
    assert_eq!(passes, 1, "composite only");
    set_post(&mut app, cam, post(Bloom::glow()).without_bloom());
    assert_eq!(render(&mut app), ldr, "Ldr: exactly no bloom");
    assert_eq!(stats(&app).target_bytes, bytes, "no chain memory");
    // `HdrMode::Ldr` on a device with float targets: the same.
    frame_settings(&mut app).downlevel.no_float_targets = false;
    set_post(&mut app, cam, post(Bloom::glow()));
    app.world
        .insert_one(cam, CameraFrame::default().with_hdr(HdrMode::Ldr))
        .unwrap();
    assert_eq!(render(&mut app), ldr);
    assert_eq!(stats(&app).post_passes, 1);
}

/// game#15: a post group shorter than `Bloom::min_rect_height` gets no bloom chain (a UI
/// preview pays its composite only): exactly the image without bloom, one post pass.
pub fn bloom_skips_small_rects(make: MakeApp) {
    let Some(mut app) = make(W, H) else { return };
    quad(&mut app, Vec3::splat(8.0), Vec2::ZERO, Vec2::splat(0.25));
    let cam = camera(&mut app, 0.0, BLACK, Some(post(Bloom::glow())));
    render(&mut app);
    assert!(stats(&app).post_passes > 1, "bloom at the default");
    set_post(&mut app, cam, post(Bloom::glow()).without_bloom());
    let plain = render(&mut app);
    set_post(&mut app, cam, post(Bloom::glow().with_min_rect_height(H + 1)));
    let skipped = render(&mut app);
    assert_eq!(stats(&app).post_passes, 1, "composite only");
    assert_eq!(skipped, plain, "exactly no bloom");
    set_post(&mut app, cam, post(Bloom::glow().with_min_rect_height(H)));
    render(&mut app);
    assert!(stats(&app).post_passes > 1, "a rect of exactly the height blooms");
    assert_eq!(app.resources.expect::<Renderer>().gpu_error_count(), 0);
}

/// A render target cleared transparent: the composite weights bloom by the scene alpha, so
/// no haze appears where nothing was drawn (alpha 0 stays exactly 0), while an opaque clear
/// shows the same glow around the quad.
pub fn transparent_rt_bloom_weighted_by_alpha(make: MakeApp) {
    let Some(mut app) = make(16, 16) else { return };
    let rt = app.resources.expect_mut::<RenderAssets>().add_render_target(64, 64);
    // 10 × 10 px in the 64 px target (32 px per unit).
    quad(&mut app, Vec3::splat(8.0), Vec2::ZERO, Vec2::splat(0.3125));
    let cam = app.world.spawn((
        Transform::from_xyz(0.0, 0.0, 5.0),
        Camera3d::default()
            .with_clear_color(Vec4::ZERO)
            .with_target(RenderTarget::Texture(rt))
            .with_projection(Projection::Orthographic {
                height: 2.0,
                near: 0.1,
                far: 100.0,
            }),
        post(Bloom::glow().with_intensity(1.0)),
    ));
    camera(&mut app, 0.0, BLACK, None);
    let read = |app: &mut App| {
        render(app);
        assert_eq!(stats(app).post_groups, 1);
        let texture = {
            let assets = app.resources.expect::<RenderAssets>();
            assets.render_target_view(rt).unwrap().texture().clone()
        };
        crate::common::read_texture(app.resources.expect::<Renderer>(), &texture)
    };
    let at = |px: &[[f32; 4]], x: usize, y: usize| px[y * 64 + x];
    let transparent = read(&mut app);
    for y in 0..64 {
        for x in 0..64 {
            let p = at(&transparent, x, y);
            if p[3] == 0.0 {
                assert_eq!(p, [0.0; 4], "haze at ({x}, {y})");
            }
        }
    }
    assert_eq!(at(&transparent, 32, 32), [1.0; 4], "the quad");
    assert_eq!(at(&transparent, 24, 32), [0.0; 4], "right next to it");
    // Opaque clear: the glow is there.
    app.world.get::<&mut Camera3d>(cam).unwrap().clear_color = Some(Vec4::new(0.0, 0.0, 0.0, 1.0));
    let opaque = read(&mut app);
    let glow = at(&opaque, 24, 32);
    assert!(glow[0] > 0.05 && glow[3] == 1.0, "{glow:?}");
}

/// Two post groups of one size share one pooled chain; after warm-up nothing is created or
/// reallocated and a still scene uploads nothing, with identical frames.
pub fn bloom_steady_state(make: MakeApp) {
    let Some(mut app) = make(W, H) else { return };
    quad(&mut app, Vec3::splat(6.0), Vec2::new(0.5, 0.0), Vec2::splat(0.25));
    let left = camera(&mut app, 0.0, BLACK, Some(post(Bloom::glow())));
    let right = camera(&mut app, 0.0, BLACK, Some(PostProcess::default()));
    for (e, viewport, order) in [(left, [0.0, 0.0, 0.5, 1.0], 0), (right, [0.5, 0.0, 0.5, 1.0], 1)] {
        let mut c = app.world.get::<&mut Camera3d>(e).unwrap();
        c.viewport = Some(viewport);
        c.order = order;
    }
    let first = render(&mut app);
    let s = stats(&app);
    // 64 × 64 rects: the reference chain's 540 / 2^4 = 34-px level stands for the four
    // finer ones (taken at the prefilter's 32 × 32), then a 16-px level: two levels.
    assert_eq!(s.post_passes, 2 * (2 * 2 - 1 + 1), "{s:?}");
    let with_bloom = s.target_bytes;
    set_post(&mut app, left, post(Bloom::glow()).without_bloom());
    set_post(&mut app, right, PostProcess::default().without_bloom());
    render(&mut app);
    let no_bloom = stats(&app).target_bytes;
    set_post(&mut app, left, post(Bloom::glow()));
    set_post(&mut app, right, PostProcess::default());
    // One shared chain whose level 0 is the half rect (no separate half-resolution
    // texture): 32² + 16² = 1280 pixels of 4 (Rg11b10Ufloat) or 8 (Rgba16Float) bytes.
    let chain = with_bloom - no_bloom;
    assert!(chain == 1280 * 4 || chain == 1280 * 8, "{chain} bytes of bloom chain");
    for _ in 0..4 {
        render(&mut app);
    }
    let s = stats(&app);
    assert_eq!(s.target_bytes, with_bloom);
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
    assert_eq!(render(&mut app), first, "deterministic");
}

/// A 1 px source of radiance 30 gets the same halo wherever it sits (the reviewed failure:
/// at 720p, 1440p and 4K the prefilter's taps left gaps, and the halo of a moving spark
/// blinked between none, full and double). Moved over 12 pixel positions (every phase of
/// the chain's texels), the energy bloom adds stays within 5 % of its mean for each ratio of
/// rect to level 0 (`chain_size`, emulated on a 320 × 180 rect with a lower
/// `max_mip_height`): 2× (1080p), 2.65× capped (1440p), 4× (4K), 2.65× below the reference
/// height (720p, 360p) and 1.67× (900p).
pub fn bloom_halo_is_independent_of_position(make: MakeApp) {
    let (w, h) = (320u32, 180u32);
    let Some(mut app) = make(w, h) else { return };
    let px = 2.0 / h as f32;
    // Pixel (x, y)'s center in world units (ortho camera 2 units high at x = 0).
    let at = |x: u32, y: u32| {
        Vec2::new(
            (x as f32 + 0.5 - w as f32 / 2.0) * px,
            (h as f32 / 2.0 - y as f32 - 0.5) * px,
        )
    };
    let dot = quad(&mut app, Vec3::new(30.0, 15.0, 6.0), at(150, 80), Vec2::splat(px));
    let cam = camera(&mut app, 0.0, BLACK, None);
    let total = |img: &ImageData| mean_all(img).dot(Vec3::ONE) as f64 * (w * h) as f64;
    for (label, max_mip_height, passes) in [
        ("2× (1080p)", 90, 11),
        ("2.65×, capped (1440p)", 68, 12),
        ("4×, capped (4K)", 45, 10),
        ("2.65×, merged levels (720p)", 540, 6),
        ("2×, the half rect (900p: never resampled up)", 108, 11),
    ] {
        let bloom = Bloom {
            max_mip_height,
            ..Bloom::glow()
        };
        let mut added = Vec::new();
        for k in 0..12u32 {
            let p = at(150 + k, 80 + (5 * k) % 7);
            app.world.get::<&mut Transform>(dot).unwrap().translation = p.extend(0.0);
            set_post(&mut app, cam, post(bloom));
            let bloomed = render(&mut app);
            assert_eq!(stats(&app).post_passes, passes + 1, "{label}");
            set_post(&mut app, cam, post(bloom).without_bloom());
            let plain = render(&mut app);
            added.push(total(&bloomed) - total(&plain));
        }
        let mean = added.iter().sum::<f64>() / added.len() as f64;
        let (lo, hi) = added
            .iter()
            .fold((f64::MAX, f64::MIN), |(lo, hi), &a| (lo.min(a), hi.max(a)));
        let spread = (hi - lo) / mean;
        eprintln!(
            "{label}: bloom adds {lo:.2} … {hi:.2} (mean {mean:.2}, spread {:.1} %)",
            100.0 * spread
        );
        assert!(mean > 1.0, "{label}: a halo ({mean:.2})");
        assert!(spread < 0.05, "{label}: halo energy {lo:.2} … {hi:.2} over positions");
    }
}

/// The downlevel switches bloom does not depend on (no compute, no read-only depth, the
/// CPU draw path) change no pixel; `DownlevelOverride::webgl2()` (no float targets) is the
/// Ldr fallback without bloom.
pub fn bloom_downlevel_parity(make: MakeApp) {
    let Some(mut app) = make(W, H) else { return };
    quad(
        &mut app,
        Vec3::new(12.0, 4.0, 1.0),
        Vec2::new(-0.5, 0.2),
        Vec2::new(0.6, 0.05),
    );
    quad(
        &mut app,
        Vec3::new(1.0, 3.0, 9.0),
        Vec2::new(0.8, -0.3),
        Vec2::splat(0.15),
    );
    camera(
        &mut app,
        0.0,
        Vec4::new(0.01, 0.01, 0.02, 1.0),
        Some(PostProcess::default()),
    );
    let full = render(&mut app);
    frame_settings(&mut app).downlevel = DownlevelOverride {
        no_compute: true,
        no_read_only_depth: true,
        ..Default::default()
    };
    set_path(&mut app, DrawPath::CpuDirect);
    assert_eq!(render(&mut app), full);
    assert_eq!(stats(&app).post_passes, 4);
    frame_settings(&mut app).downlevel = DownlevelOverride::webgl2();
    render(&mut app);
    assert_eq!(stats(&app).post_passes, 1, "Ldr fallback: no bloom");
}
