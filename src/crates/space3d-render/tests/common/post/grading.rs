use super::*;

/// `PostProcess::display_gamma` raises the sRGB-encoded display color to 1 / gamma, last in
/// the grading: the probe is `apply_display_gamma`'s value at 0.8, 1.2 and 1.5, black and
/// white stay where they are, and it works the same before FXAA and in the Ldr fallback. At
/// 1 (the default) the image is the one without the field, byte for byte, with the dither
/// on. It runs after the tonemapper: the bloom chain and exposure see nothing of it, and the
/// rest of the grading (lift/gamma/gain) comes before it.
pub fn display_gamma_matches_formula(make: MakeApp) {
    let Some(mut app) = make(W, H) else { return };
    let base = post(Bloom::glow()).without_bloom();
    let cam = grading_scene(&mut app, base);
    let c = GRADE_COLOR;
    let shown = |g: f32, c: Vec3| {
        let f = |v: f32| srgb_to_linear(apply_display_gamma(srgb_encode(v), g));
        Vec3::new(f(c.x), f(c.y), f(c.z))
    };
    let probe = |app: &mut App, post: PostProcess| {
        set_post(app, cam, post);
        let img = render(app);
        // The quad covers the middle half of the height; black above and below it.
        (mean(&img, [56, 24, 16, 16]), img.get(64, 2), img)
    };
    let (plain, _, plain_img) = probe(&mut app, base);
    assert_close(plain, c, 0.004, "no display gamma");
    assert_eq!(probe(&mut app, base.with_display_gamma(1.0)).2, plain_img);
    for g in [0.8f32, 1.2, 1.5] {
        let (got, black, _) = probe(&mut app, base.with_display_gamma(g));
        assert_close(got, shown(g, c), 0.005, &format!("display gamma {g}"));
        assert_eq!(black, [0, 0, 0, 255], "black stays at {g}");
        let (fxaa, _, _) = probe(&mut app, base.with_display_gamma(g).with_fxaa(FxaaQuality::Low));
        assert_close(fxaa, shown(g, c), 0.005, &format!("display gamma {g} before FXAA"));
    }
    // 0.5 encoded at 1.2 is 0.5^(1 / 1.2) = 0.561, code 143.
    assert_eq!((apply_display_gamma(0.5, 1.2) * 255.0).round(), 143.0);
    let brighter = probe(&mut app, base.with_display_gamma(1.2)).0;
    assert!(brighter.min_element() > c.min_element() * 1.2, "{brighter} vs {c}");
    // White stays (a quad of 1.0 over the probe).
    let white = quad(&mut app, Vec3::ONE, Vec2::new(0.0, 0.0), Vec2::new(0.5, 0.5));
    {
        let mut t = app.world.get::<&mut Transform>(white).unwrap();
        t.translation.z = 1.0;
    }
    assert_eq!(
        probe(&mut app, base.with_display_gamma(1.5)).2.get(64, 32),
        [255, 255, 255, 255]
    );
    app.world.despawn(white).unwrap();
    // After the grading's own gamma: (e^(1/2))^(1/1.5).
    let both = probe(
        &mut app,
        base.with_display_gamma(1.5).with_color_grading(ColorGrading {
            gamma: Vec3::splat(2.0),
            ..Default::default()
        }),
    )
    .0;
    let f = |v: f32| srgb_to_linear(srgb_encode(v).powf(0.5).powf(1.0 / 1.5));
    assert_close(
        both,
        Vec3::new(f(c.x), f(c.y), f(c.z)),
        0.006,
        "grading gamma, then display gamma",
    );
    // Setting 1 explicitly is the default (the same settings value, so this shows only that
    // the two renders agree, not that the picture is the one from before the field: that was
    // compared across commits by hand, src/docs/graphics/post.md "Free at 1"); 1.3 is not.
    let full = probe(&mut app, PostProcess::default()).2;
    assert_eq!(probe(&mut app, PostProcess::default().with_display_gamma(1.0)).2, full);
    assert_ne!(probe(&mut app, PostProcess::default().with_display_gamma(1.3)).2, full);
    // The Ldr fallback composites the tonemapped scene: the display gamma applies there too.
    frame_settings(&mut app).downlevel = DownlevelOverride::webgl2();
    let (ldr, _, _) = probe(&mut app, base.with_display_gamma(1.2));
    assert_close(ldr, shown(1.2, c), 0.01, "Ldr fallback");
}

/// Radiance of the grading probe quad (every channel different, all below 1).
const GRADE_COLOR: Vec3 = Vec3::new(0.4, 0.2, 0.08);

fn srgb_encode(v: f32) -> f32 {
    if v <= 0.0031308 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// A grading probe: a quad of `GRADE_COLOR` filling the frame's middle; returns the camera.
fn grading_scene(app: &mut App, post: PostProcess) -> Entity {
    quad(app, GRADE_COLOR, Vec2::ZERO, Vec2::new(2.0, 1.0));
    camera(app, 0.0, BLACK, Some(post))
}

/// The probe's displayed linear color with `grading` (no tonemapper, no dither, no bloom).
fn graded(app: &mut App, cam: Entity, grading: ColorGrading) -> Vec3 {
    set_post(
        app,
        cam,
        post(Bloom::glow()).without_bloom().with_color_grading(grading),
    );
    mean(&render(app), [56, 24, 16, 16])
}

fn assert_close(got: Vec3, want: Vec3, tolerance: f32, what: &str) {
    assert!((got - want).abs().max_element() <= tolerance, "{what}: {got} vs {want}");
}

/// Saturation, contrast, white balance and lift/gamma/gain do what their formulas say (the
/// probe's display value against a CPU computation: within 1.5/255 in the encoded space).
pub fn grading_matches_formulas(make: MakeApp) {
    let Some(mut app) = make(W, H) else { return };
    let cam = grading_scene(&mut app, post(Bloom::glow()).without_bloom());
    let c = GRADE_COLOR;
    let plain = graded(&mut app, cam, ColorGrading::default());
    assert_close(plain, c, 0.004, "neutral");
    let luma = c.dot(Vec3::new(0.2126, 0.7152, 0.0722));
    let grey = graded(
        &mut app,
        cam,
        ColorGrading {
            saturation: 0.0,
            ..Default::default()
        },
    );
    assert_close(grey, Vec3::splat(luma), 0.004, "saturation 0");
    let vivid = graded(
        &mut app,
        cam,
        ColorGrading {
            saturation: 1.5,
            ..Default::default()
        },
    );
    assert_close(
        vivid,
        Vec3::splat(luma) + (c - Vec3::splat(luma)) * 1.5,
        0.005,
        "saturation 1.5",
    );
    let contrast = graded(
        &mut app,
        cam,
        ColorGrading {
            contrast: 1.5,
            ..Default::default()
        },
    );
    let k = |v: f32| 0.18 * (v / 0.18).powf(1.5);
    assert_close(contrast, Vec3::new(k(c.x), k(c.y), k(c.z)), 0.005, "contrast 1.5");
    let warm = graded(
        &mut app,
        cam,
        ColorGrading {
            temperature: 0.6,
            ..Default::default()
        },
    );
    assert!(warm.x / warm.z > 1.15 * c.x / c.z, "warmer: {warm} vs {c}");
    let cool = graded(
        &mut app,
        cam,
        ColorGrading {
            temperature: -0.6,
            ..Default::default()
        },
    );
    assert!(cool.z / cool.x > 1.15 * c.z / c.x, "cooler: {cool} vs {c}");
    let magenta = graded(
        &mut app,
        cam,
        ColorGrading {
            tint: 0.6,
            ..Default::default()
        },
    );
    assert!(magenta.y / magenta.x < 0.95 * c.y / c.x, "magenta: {magenta} vs {c}");
    // Lift/gamma/gain on the encoded color: (e · gain + lift)^(1 / gamma).
    let cdl = ColorGrading {
        lift: Vec3::new(0.05, 0.0, 0.1),
        gamma: Vec3::new(1.0, 1.6, 0.8),
        gain: Vec3::new(0.9, 1.1, 1.0),
        ..Default::default()
    };
    let got = graded(&mut app, cam, cdl);
    let want = Vec3::from_array(std::array::from_fn(|i| {
        let e = srgb_encode(c[i]) * cdl.gain[i] + cdl.lift[i];
        srgb_to_linear(e.max(0.0).powf(1.0 / cdl.gamma[i]).min(1.0))
    }));
    assert_close(got, want, 0.006, "lift/gamma/gain");
    // The Ldr fallback grades too (display space, after its per-fragment tonemapping).
    frame_settings(&mut app).downlevel.no_float_targets = true;
    let grey = graded(
        &mut app,
        cam,
        ColorGrading {
            saturation: 0.0,
            ..Default::default()
        },
    );
    assert!(
        (grey.x - grey.z).abs() < 0.004 && grey.x > 0.05,
        "Ldr fallback: grey {grey}"
    );
}

/// A few colored quads and a ramp: the scene the LUT tests compare.
fn lut_scene(app: &mut App, post: PostProcess) -> Entity {
    let colors = [
        Vec3::new(0.8, 0.1, 0.05),
        Vec3::new(0.05, 0.6, 0.1),
        Vec3::new(0.1, 0.2, 0.9),
        Vec3::new(0.9, 0.85, 0.2),
        Vec3::new(0.3, 0.3, 0.3),
        Vec3::new(2.0, 1.2, 0.4),
    ];
    for (i, c) in colors.into_iter().enumerate() {
        let x = -1.6 + i as f32 * 0.64;
        quad(app, c, Vec2::new(x, 0.3), Vec2::new(0.5, 0.8));
        quad(
            app,
            Vec3::splat(i as f32 / 5.0),
            Vec2::new(x, -0.6),
            Vec2::new(0.6, 0.6),
        );
    }
    camera(app, 0.0, Vec4::new(0.01, 0.015, 0.03, 1.0), Some(post))
}

/// An identity LUT changes nothing (8-bit strips of 16 and 32 within 2/255, a `.cube`
/// identity within 1/255, an sRGB-format strip within 2/255); after warm-up nothing is
/// created or reallocated.
pub fn lut_identity_is_neutral(make: MakeApp) {
    let Some(mut app) = make(W, H) else { return };
    let base = PostProcess {
        dither: false,
        ..PostProcess::default()
    };
    let cam = lut_scene(&mut app, base);
    let plain = render(&mut app);
    let cube = {
        let mut s = String::from("LUT_3D_SIZE 17\n");
        for b in 0..17 {
            for g in 0..17 {
                for r in 0..17 {
                    s += &format!("{} {} {}\n", r as f32 / 16.0, g as f32 / 16.0, b as f32 / 16.0);
                }
            }
        }
        s
    };
    let srgb = {
        let mut t = ColorLut::identity(16);
        t.format = wgpu::TextureFormat::Rgba8UnormSrgb;
        // The strip's encoded values, stored as sRGB bytes: sampled (decoded) and
        // re-encoded by the composite.
        t
    };
    let strips = [
        (ColorLut::identity(16), 16, 2),
        (ColorLut::identity(32), 32, 2),
        (ColorLut::from_cube(&cube).unwrap(), 17, 1),
        (srgb, 16, 3),
    ];
    for (source, n, tolerance) in strips {
        let format = source.format;
        let lut = app.resources.expect_mut::<RenderAssets>().add_texture(source);
        set_post(&mut app, cam, base.with_lut(ColorLut::new(lut, n)));
        let graded = render(&mut app);
        let d = max_diff(&plain, &graded);
        assert!(d <= tolerance, "{format:?} {n}: max difference {d}");
    }
    for _ in 0..3 {
        render(&mut app);
    }
    let s = stats(&app);
    assert_eq!(
        (s.textures_created, s.cpu_reallocations, s.bytes_uploaded),
        (0, 0, 0),
        "{s:?}"
    );
}

/// A LUT that swaps red and blue turns the red quad blue; contribution 0.5 mixes; a strip of
/// the wrong size is ignored.
pub fn lut_changes_colors(make: MakeApp) {
    let Some(mut app) = make(W, H) else { return };
    let base = post(Bloom::glow()).without_bloom();
    let cam = grading_scene(&mut app, base);
    let mut cube = String::from("TITLE \"swap\"\nLUT_3D_SIZE 9\n");
    for b in 0..9 {
        for g in 0..9 {
            for r in 0..9 {
                cube += &format!("{} {} {}\n", b as f32 / 8.0, g as f32 / 8.0, r as f32 / 8.0);
            }
        }
    }
    let lut = app
        .resources
        .expect_mut::<RenderAssets>()
        .add_texture(ColorLut::from_cube(&cube).unwrap());
    let c = GRADE_COLOR;
    let swapped = graded(
        &mut app,
        cam,
        ColorGrading {
            lut: Some(ColorLut::new(lut, 9)),
            ..Default::default()
        },
    );
    assert_close(swapped, Vec3::new(c.z, c.y, c.x), 0.01, "swapped");
    let half = graded(
        &mut app,
        cam,
        ColorGrading {
            lut: Some(ColorLut {
                contribution: 0.5,
                ..ColorLut::new(lut, 9)
            }),
            ..Default::default()
        },
    );
    // Mixed in the encoded space.
    let mixed = |a: f32, b: f32| srgb_to_linear((srgb_encode(a) + srgb_encode(b)) * 0.5);
    assert_close(half, Vec3::new(mixed(c.x, c.z), c.y, mixed(c.z, c.x)), 0.01, "half");
    let wrong = graded(
        &mut app,
        cam,
        ColorGrading {
            lut: Some(ColorLut::new(lut, 8)),
            ..Default::default()
        },
    );
    assert_close(wrong, c, 0.004, "a strip of the wrong size is ignored");
}

/// Grading hooks: `post_hdr_hook` doubling the HDR color equals +1 EV, `post_ldr_hook`
/// swapping channels swaps them; a hook that does not compile (or declares a resource) is
/// replaced by identity and reported by `Renderer::shader_error`, and a hot-reload fixes it.
pub fn invalid_grading_hook_falls_back(make: MakeApp) {
    let Some(mut app) = make(W, H) else { return };
    let base = post(Bloom::glow()).without_bloom();
    let cam = grading_scene(&mut app, base);
    let plain = render(&mut app);
    let hdr = app.resources.expect_mut::<RenderAssets>().add_shader(CustomShader::new(
        "double",
        "fn post_hdr_hook(c: vec3<f32>, uv: vec2<f32>) -> vec3<f32> { return c * 2.0; }",
    ));
    set_post(
        &mut app,
        cam,
        base.with_color_grading(ColorGrading {
            shader: Some(hdr),
            ..Default::default()
        }),
    );
    let doubled = render(&mut app);
    set_post(&mut app, cam, base.with_exposure(1.0));
    assert!(max_diff(&doubled, &render(&mut app)) <= 1, "hdr hook × 2 = +1 EV");
    let ldr = app.resources.expect_mut::<RenderAssets>().add_shader(CustomShader::new(
        "swap",
        "fn post_ldr_hook(c: vec3<f32>, uv: vec2<f32>) -> vec3<f32> { return c.bgr; }",
    ));
    let swap = ColorGrading {
        shader: Some(ldr),
        ..Default::default()
    };
    let swapped = graded(&mut app, cam, swap);
    let c = GRADE_COLOR;
    assert_close(swapped, Vec3::new(c.z, c.y, c.x), 0.004, "ldr hook");
    assert!(app.resources.expect::<Renderer>().shader_error(ldr).is_none());
    // A syntax error: identity, reported.
    app.resources.expect_mut::<RenderAssets>().update_shader(
        ldr,
        CustomShader::new(
            "broken",
            "fn post_ldr_hook(c: vec3<f32>, uv: vec2<f32>) -> vec3<f32> { return c.bgr + ; }",
        ),
    );
    set_post(&mut app, cam, base.with_color_grading(swap));
    assert_eq!(render(&mut app), plain, "broken hook: identity");
    let error = app.resources.expect::<Renderer>().shader_error(ldr).map(str::to_owned);
    assert!(error.is_some(), "the error is reported");
    // A resource the composite does not bind: rejected the same way.
    app.resources.expect_mut::<RenderAssets>().update_shader(
        ldr,
        CustomShader::new(
            "resource",
            "@group(2) @binding(0) var<uniform> extra: vec4<f32>;\n\
             fn post_ldr_hook(c: vec3<f32>, uv: vec2<f32>) -> vec3<f32> { return c * extra.x; }",
        ),
    );
    assert_eq!(render(&mut app), plain, "resource hook: identity");
    let error = app
        .resources
        .expect::<Renderer>()
        .shader_error(ldr)
        .unwrap_or_default()
        .to_owned();
    assert!(error.contains("extra"), "{error}");
    // Fixed by a hot reload.
    app.resources.expect_mut::<RenderAssets>().update_shader(
        ldr,
        CustomShader::new(
            "swap again",
            "fn post_ldr_hook(c: vec3<f32>, uv: vec2<f32>) -> vec3<f32> { return c.bgr; }",
        ),
    );
    let swapped = mean(&render(&mut app), [56, 24, 16, 16]);
    assert_close(swapped, Vec3::new(c.z, c.y, c.x), 0.004, "fixed");
    assert!(app.resources.expect::<Renderer>().shader_error(ldr).is_none());
    assert_eq!(app.resources.expect::<Renderer>().gpu_error_count(), 0);
}
