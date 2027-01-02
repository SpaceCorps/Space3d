//! Hardware ray tracing (src/docs/graphics/ray-tracing.md): the settings change nothing while off,
//! a device without ray queries runs the screen-space effects as authored, and on ray-tracing
//! hardware the acceleration structures are built once, rebuilt only on change, and each traced
//! effect does what it promises. Every GPU test skips without an adapter, and the traced ones
//! also without `GraphicsCaps::ray_tracing` (CI has none).

use crate::common;
use crate::post_common;

use common::headless_app;
use post_common::{max_diff, render, set_post};
use space3d_core::prelude::*;
use space3d_render::*;

const W: u32 = 256;
const H: u32 = 144;

/// Tonemapper `None`, no dither, no bloom: display = radiance clamped to 1.
fn plain() -> PostProcess {
    PostProcess {
        tonemapper: Tonemapper::None,
        dither: false,
        ..PostProcess::default()
    }
    .without_bloom()
}

fn stats(app: &App) -> RenderStats {
    app.resources.expect::<RenderStats>().clone()
}

fn has_rt(app: &App) -> bool {
    app.resources.expect::<Renderer>().graphics_caps().ray_tracing
}

fn floor(app: &mut App, material: Material) -> Entity {
    let mesh = app
        .resources
        .expect_mut::<RenderAssets>()
        .add_mesh(MeshData::plane(1.0));
    app.world.spawn((
        Transform::from_xyz(0.0, 0.0, 0.0).with_scale(Vec3::new(40.0, 1.0, 40.0)),
        Mesh3d(mesh),
        material,
    ))
}

fn cuboid(app: &mut App, material: Material, center: Vec3, size: Vec3) -> Entity {
    let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(1.0));
    app.world.spawn((
        Transform::from_xyz(center.x, center.y, center.z).with_scale(size),
        Mesh3d(mesh),
        material,
    ))
}

fn camera(app: &mut App, post: PostProcess) -> Entity {
    app.world.spawn((
        Transform::from_xyz(0.0, 3.0, 7.0).looking_at(Vec3::new(0.0, 0.5, -3.0), Vec3::Y),
        Camera3d::default().with_clear_color(Vec4::new(0.0, 0.0, 0.0, 1.0)),
        post,
    ))
}

fn sun(app: &mut App) {
    app.world.spawn((
        Transform::from_xyz(0.0, 0.0, 0.0).looking_at(Vec3::new(-0.3, -1.0, -0.4), Vec3::Y),
        DirectionalLight {
            color: Vec3::ONE,
            intensity: 2.0,
        },
    ));
}

/// Pixels where `a` is darker than `b` by more than `threshold` (display value, any channel).
fn darker(a: &ImageData, b: &ImageData, threshold: u8) -> usize {
    let mut n = 0;
    for y in 0..a.height {
        for x in 0..a.width {
            let (p, q) = (a.get(x, y), b.get(x, y));
            if (0..3).any(|c| q[c] > p[c].saturating_add(threshold)) {
                n += 1;
            }
        }
    }
    n
}

fn brighter(a: &ImageData, b: &ImageData, threshold: u8) -> usize {
    darker(b, a, threshold)
}

#[test]
fn ray_tracing_settings_are_inert_while_off() {
    let Some(mut app) = headless_app(W, H) else { return };
    sun(&mut app);
    floor(
        &mut app,
        Material::color(Vec4::new(0.3, 0.3, 0.35, 1.0)).with_metallic_roughness(0.0, 0.2),
    );
    cuboid(
        &mut app,
        Material::color(Vec4::new(0.8, 0.4, 0.2, 1.0)),
        Vec3::new(0.0, 1.0, -3.0),
        Vec3::splat(2.0),
    );
    // (SSR's jitter changes with the frame number, so the deterministic effects are compared.)
    let screen = plain().with_fog(Fog::city_haze()).with_ssao(Ssao::on());
    let cam = camera(&mut app, screen);
    let base = render(&mut app);
    // Every knob changed, the master switch (and so every effect) off: the same image.
    let tweaked = screen.with_ray_tracing(RayTracing {
        enabled: false,
        shadows: RtShadows::on().with_rays(8),
        reflections: RtReflections::on().with_samples(4),
        ao: RtAo::on().with_radius(9.0),
        max_instances: 3,
    });
    set_post(&mut app, cam, tweaked);
    let img = render(&mut app);
    assert_eq!(max_diff(&base, &img), 0, "a disabled RayTracing changes nothing");
    let s = stats(&app);
    assert_eq!(
        (s.rt_blas_builds, s.rt_tlas_builds, s.rt_instances, s.rt_passes),
        (0, 0, 0, 0)
    );
    assert!(!tweaked.rt.any());
}

#[test]
fn a_device_without_ray_queries_runs_the_screen_space_effects() {
    let Some(mut app) = headless_app(W, H) else { return };
    if has_rt(&app) {
        eprintln!("skipping: this device has ray tracing (the traced tests cover it)");
        return;
    }
    sun(&mut app);
    floor(
        &mut app,
        Material::color(Vec4::new(0.3, 0.3, 0.35, 1.0)).with_metallic_roughness(0.0, 0.1),
    );
    cuboid(
        &mut app,
        Material::unlit(Vec4::new(6.0, 5.0, 3.0, 1.0)),
        Vec3::new(0.0, 1.0, -5.0),
        Vec3::new(2.0, 2.0, 0.2),
    );
    let screen = plain().with_fog(Fog::city_haze()).with_ssao(Ssao::on());
    let cam = camera(&mut app, screen);
    let base = render(&mut app);
    let asked = screen.with_ray_tracing(RayTracing::on());
    assert!(asked.rt.any());
    set_post(&mut app, cam, asked);
    let img = render(&mut app);
    assert_eq!(
        max_diff(&base, &img),
        0,
        "RT asked, unsupported: the authored fallback, exactly"
    );
    let s = stats(&app);
    assert_eq!((s.rt_blas_builds, s.rt_tlas_builds, s.rt_passes), (0, 0, 0));
    assert!(!app.resources.expect::<Renderer>().graphics_caps().ray_tracing);
}

#[test]
fn acceleration_structures_are_built_once_and_rebuilt_only_on_change() {
    let Some(mut app) = headless_app(W, H) else { return };
    if !has_rt(&app) {
        eprintln!("skipping GPU test: no hardware ray tracing");
        return;
    }
    sun(&mut app);
    floor(&mut app, Material::color(Vec4::new(0.3, 0.3, 0.35, 1.0)));
    let moving = cuboid(
        &mut app,
        Material::color(Vec4::new(0.8, 0.4, 0.2, 1.0)),
        Vec3::new(0.0, 1.0, -3.0),
        Vec3::splat(2.0),
    );
    cuboid(
        &mut app,
        Material::color(Vec4::new(0.2, 0.4, 0.8, 1.0)),
        Vec3::new(3.0, 1.0, -3.0),
        Vec3::splat(1.0),
    );
    camera(&mut app, plain().with_ray_tracing(RayTracing::on()));
    render(&mut app);
    let first = stats(&app);
    // Three meshes (floor and two cuboids): three BLASes; one TLAS over three instances.
    assert_eq!(first.rt_blas_builds, 3, "{first:?}");
    assert_eq!(first.rt_tlas_builds, 1);
    assert_eq!(first.rt_instances, 3);
    assert!(first.rt_passes > 0);
    // A static scene costs nothing: no builds at all.
    render(&mut app);
    render(&mut app);
    let still = stats(&app);
    assert_eq!((still.rt_blas_builds, still.rt_tlas_builds), (0, 0), "{still:?}");
    assert_eq!(still.rt_instances, 3);
    // A transform moved: the TLAS only.
    app.world.get::<&mut Transform>(moving).unwrap().translation.x += 0.5;
    render(&mut app);
    let moved = stats(&app);
    assert_eq!((moved.rt_blas_builds, moved.rt_tlas_builds), (0, 1), "{moved:?}");
    // A new instance of an existing mesh: the TLAS only, no new BLAS.
    let mesh = app.world.get::<&Mesh3d>(moving).unwrap().0;
    app.world.spawn((
        Transform::from_xyz(-3.0, 1.0, -3.0),
        Mesh3d(mesh),
        Material::color(Vec4::new(0.1, 0.8, 0.2, 1.0)),
    ));
    render(&mut app);
    let added = stats(&app);
    assert_eq!(
        (added.rt_blas_builds, added.rt_tlas_builds, added.rt_instances),
        (0, 1, 4)
    );
    // An instance count above the cap skips ray tracing (the screen-space effects stay).
    camera_limit(&mut app, 2);
    render(&mut app);
    let capped = stats(&app);
    assert_eq!((capped.rt_tlas_builds, capped.rt_passes), (0, 0), "{capped:?}");
    assert_eq!(app.resources.expect::<Renderer>().gpu_error_count(), 0);
}

fn camera_limit(app: &mut App, max_instances: u32) {
    let cams: Vec<Entity> = app
        .world
        .query::<(Entity, &PostProcess)>()
        .iter()
        .map(|(e, _)| e)
        .collect();
    for c in cams {
        let mut post = *app.world.get::<&PostProcess>(c).unwrap();
        post.rt.max_instances = max_instances;
        set_post(app, c, post);
    }
}

#[test]
fn traced_shadows_darken_what_the_occluder_covers() {
    let Some(mut app) = headless_app(W, H) else { return };
    if !has_rt(&app) {
        eprintln!("skipping GPU test: no hardware ray tracing");
        return;
    }
    sun(&mut app);
    floor(
        &mut app,
        Material::color(Vec4::new(0.6, 0.6, 0.6, 1.0)).with_metallic_roughness(0.0, 0.9),
    );
    // A canopy 2 units over the floor: its sun shadow lands at about (-0.6, 0, -2.8).
    cuboid(
        &mut app,
        Material::color(Vec4::new(0.3, 0.3, 0.3, 1.0)),
        Vec3::new(0.0, 2.0, -2.0),
        Vec3::new(2.5, 0.2, 2.5),
    );
    let cam = camera(&mut app, plain());
    let base = render(&mut app);
    set_post(
        &mut app,
        cam,
        plain().with_ray_tracing(RayTracing {
            enabled: true,
            ..RayTracing::default().with_shadows(RtShadows::on().with_rays(4))
        }),
    );
    for _ in 0..3 {
        render(&mut app);
    }
    let traced = render(&mut app);
    let s = stats(&app);
    assert!(s.rt_passes >= 3, "shadow pass and its two blurs: {s:?}");
    // No shadow map in this scene: every shadowed floor pixel is darker than the unshadowed base.
    let n = darker(&traced, &base, 12);
    eprintln!("pixels darkened by the traced shadow: {n}");
    assert!(n > 200, "the canopy's shadow darkens the floor ({n} pixels)");
    // Nothing gets brighter (the only light is the sun; no shadow map to correct).
    assert!(brighter(&traced, &base, 12) < 20);
}

#[test]
fn traced_reflections_mirror_a_light_in_a_smooth_floor() {
    let Some(mut app) = headless_app(W, H) else { return };
    if !has_rt(&app) {
        eprintln!("skipping GPU test: no hardware ray tracing");
        return;
    }
    floor(
        &mut app,
        Material::color(Vec4::new(0.03, 0.03, 0.035, 1.0)).with_metallic_roughness(0.0, 0.05),
    );
    // A hot emissive panel standing on the floor in front of the camera.
    cuboid(
        &mut app,
        Material::unlit(Vec4::new(12.0, 10.0, 6.0, 1.0)),
        Vec3::new(0.0, 1.5, -4.0),
        Vec3::new(3.0, 3.0, 0.2),
    );
    let cam = camera(&mut app, plain());
    let base = render(&mut app);
    set_post(
        &mut app,
        cam,
        plain().with_ray_tracing(RayTracing {
            enabled: true,
            ..RayTracing::default().with_reflections(RtReflections::on())
        }),
    );
    for _ in 0..3 {
        render(&mut app);
    }
    let traced = render(&mut app);
    let n = brighter(&traced, &base, 40);
    eprintln!("pixels brightened by the traced reflection: {n}");
    assert!(n > 300, "the panel is mirrored in the floor ({n} pixels)");
    assert_eq!(app.resources.expect::<Renderer>().gpu_error_count(), 0);
}

#[test]
fn traced_ao_darkens_the_creases() {
    let Some(mut app) = headless_app(W, H) else { return };
    if !has_rt(&app) {
        eprintln!("skipping GPU test: no hardware ray tracing");
        return;
    }
    // Ambient light only (no sun): the floor next to the box is occluded from the sky.
    app.insert_resource(AmbientLight {
        color: Vec3::ONE,
        intensity: 0.8,
    });
    floor(
        &mut app,
        Material::color(Vec4::new(0.7, 0.7, 0.7, 1.0)).with_metallic_roughness(0.0, 0.9),
    );
    cuboid(
        &mut app,
        Material::color(Vec4::new(0.7, 0.7, 0.7, 1.0)),
        Vec3::new(0.0, 1.0, -3.0),
        Vec3::splat(2.0),
    );
    let cam = camera(&mut app, plain());
    let base = render(&mut app);
    set_post(
        &mut app,
        cam,
        plain().with_ray_tracing(RayTracing {
            enabled: true,
            ..RayTracing::default().with_ao(RtAo::on().with_rays(4).with_radius(1.5))
        }),
    );
    let traced = render(&mut app);
    let n = darker(&traced, &base, 10);
    eprintln!("pixels darkened by the traced AO: {n}");
    assert!(n > 200, "the floor around the box and its walls darken ({n} pixels)");
}

fn frames(app: &mut App, n: usize) -> ImageData {
    for _ in 1..n {
        render(app);
    }
    render(app)
}

#[test]
fn traced_shadows_scale_only_the_sun_term() {
    let Some(mut app) = headless_app(W, H) else { return };
    if !has_rt(&app) {
        eprintln!("skipping GPU test: no hardware ray tracing");
        return;
    }
    app.insert_resource(AmbientLight {
        color: Vec3::ONE,
        intensity: 0.5,
    });
    let sun = app.world.spawn((
        Transform::from_xyz(0.0, 0.0, 0.0).looking_at(Vec3::new(-0.3, -1.0, -0.4), Vec3::Y),
        DirectionalLight {
            color: Vec3::ONE,
            intensity: 2.0,
        },
    ));
    floor(
        &mut app,
        Material::color(Vec4::new(0.6, 0.6, 0.6, 1.0)).with_metallic_roughness(0.0, 0.9),
    );
    cuboid(
        &mut app,
        Material::color(Vec4::new(0.3, 0.3, 0.3, 1.0)),
        Vec3::new(0.0, 2.0, -2.0),
        Vec3::new(2.5, 0.2, 2.5),
    );
    let cam = camera(&mut app, plain());
    let base = render(&mut app);
    // The same scene lit by the ambient light alone.
    app.world.get::<&mut DirectionalLight>(sun).unwrap().intensity = 0.0;
    let ambient = render(&mut app);
    app.world.get::<&mut DirectionalLight>(sun).unwrap().intensity = 2.0;
    set_post(
        &mut app,
        cam,
        plain().with_ray_tracing(RayTracing {
            enabled: true,
            ..RayTracing::default().with_shadows(RtShadows::on())
        }),
    );
    let traced = frames(&mut app, 12);
    let mut shadowed = 0;
    for y in 0..H {
        for x in 0..W {
            let (t, b, a) = (traced.get(x, y), base.get(x, y), ambient.get(x, y));
            if (0..3).any(|c| b[c] > t[c].saturating_add(12)) {
                shadowed += 1;
                // The sun's shadow never takes the ambient light with it (display values).
                for c in 0..3 {
                    assert!(
                        t[c] as i32 + 6 >= (a[c] as f32 * 0.9) as i32,
                        "pixel ({x},{y}) channel {c}: traced {} below the ambient-only {}",
                        t[c],
                        a[c]
                    );
                }
            }
        }
    }
    assert!(shadowed > 200, "the canopy's shadow exists ({shadowed} pixels)");
}

#[test]
fn traced_ao_leaves_a_lone_sphere_alone_even_when_its_mesh_is_swapped() {
    let Some(mut app) = headless_app(W, H) else { return };
    if !has_rt(&app) {
        eprintln!("skipping GPU test: no hardware ray tracing");
        return;
    }
    app.insert_resource(AmbientLight {
        color: Vec3::ONE,
        intensity: 0.8,
    });
    let (a, b) = {
        let assets = app.resources.expect_mut::<RenderAssets>();
        (
            assets.add_mesh(MeshData::sphere(1.0, 24, 12)),
            assets.add_mesh(MeshData::sphere(1.0, 32, 16)),
        )
    };
    let ball = app.world.spawn((
        Transform::from_xyz(0.0, 1.0, -3.0),
        Mesh3d(a),
        Material::color(Vec4::new(0.7, 0.7, 0.7, 1.0)).with_metallic_roughness(0.0, 0.9),
    ));
    let cam = camera(&mut app, plain());
    let base = render(&mut app);
    set_post(
        &mut app,
        cam,
        plain().with_ray_tracing(RayTracing {
            enabled: true,
            ..RayTracing::default().with_ao(RtAo::on().with_rays(4))
        }),
    );
    let mut traced = render(&mut app);
    for i in 0..6 {
        // A pose change every frame: the mesh handle swaps.
        app.world.get::<&mut Mesh3d>(ball).unwrap().0 = if i % 2 == 0 { b } else { a };
        traced = render(&mut app);
    }
    // The sphere has nothing around it: nothing may be darker than a little noise.
    assert_eq!(darker(&traced, &base, 10), 0, "AO darkened a lone sphere");
    let mut worst = 0u8;
    for y in 0..H {
        for x in 0..W {
            for c in 0..3 {
                worst = worst.max(base.get(x, y)[c].saturating_sub(traced.get(x, y)[c]));
            }
        }
    }
    assert!(worst <= 10, "worst darkening {worst}");
    // Swapping the mesh rebuilt the acceleration structure of the swapped instance, no stale one.
    assert_eq!(app.resources.expect::<Renderer>().gpu_error_count(), 0);
}

/// Total darkening (sum of channel drops) within `r` px of (cx, cy): the receiver sphere.
fn darkening_in(a: &ImageData, b: &ImageData, cx: i32, cy: i32, r: i32) -> u64 {
    let mut n = 0u64;
    for y in 0..a.height {
        for x in 0..a.width {
            let (dx, dy) = (x as i32 - cx, y as i32 - cy);
            if dx * dx + dy * dy > r * r {
                continue;
            }
            let (p, q) = (a.get(x, y), b.get(x, y));
            for c in 0..3 {
                n += u64::from(q[c].saturating_sub(p[c]));
            }
        }
    }
    n
}

#[test]
fn alpha_masked_cards_neither_occlude_nor_shade() {
    let Some(mut app) = headless_app(W, H) else { return };
    if !has_rt(&app) {
        eprintln!("skipping GPU test: no hardware ray tracing");
        return;
    }
    app.insert_resource(AmbientLight {
        color: Vec3::ONE,
        intensity: 0.8,
    });
    floor(
        &mut app,
        Material::color(Vec4::new(0.7, 0.7, 0.7, 1.0)).with_metallic_roughness(0.0, 0.9),
    );
    let mesh = app
        .resources
        .expect_mut::<RenderAssets>()
        .add_mesh(MeshData::plane(1.0));
    let card = app.world.spawn((
        // A wall card standing on the floor: the crease at its foot is occluded when it is solid.
        Transform::from_xyz(-0.75, 0.75, -3.0)
            .with_rotation(Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2))
            .with_scale(Vec3::new(1.5, 1.0, 3.0)),
        Mesh3d(mesh),
        Material {
            double_sided: true,
            ..Material::color(Vec4::new(0.1, 0.5, 0.1, 1.0))
        },
    ));
    // A receiver right in front of the card: a solid card shades its wall side.
    let ball = app
        .resources
        .expect_mut::<RenderAssets>()
        .add_mesh(MeshData::sphere(0.5, 24, 12));
    app.world.spawn((
        Transform::from_xyz(0.0, 0.5, -3.0),
        Mesh3d(ball),
        Material::color(Vec4::new(0.7, 0.7, 0.7, 1.0)).with_metallic_roughness(0.0, 0.9),
    ));
    let cam = camera(&mut app, plain());
    let base_opaque = render(&mut app);
    set_post(
        &mut app,
        cam,
        plain().with_ray_tracing(RayTracing {
            enabled: true,
            ..RayTracing::default().with_ao(RtAo::on().with_radius(1.5).with_intensity(1.5))
        }),
    );
    let opaque = frames(&mut app, 3);
    let n_opaque = darkening_in(&opaque, &base_opaque, 128, 75, 7);
    // The same card, alpha-masked: no occluder to the rays.
    app.world.get::<&mut Material>(card).unwrap().blend = BlendMode::AlphaMask;
    set_post(&mut app, cam, plain());
    let base_masked = render(&mut app);
    set_post(
        &mut app,
        cam,
        plain().with_ray_tracing(RayTracing {
            enabled: true,
            ..RayTracing::default().with_ao(RtAo::on().with_radius(1.5).with_intensity(1.5))
        }),
    );
    let masked = frames(&mut app, 3);
    let n_masked = darkening_in(&masked, &base_masked, 128, 75, 7);
    eprintln!("receiver pixels darkened by the card: opaque {n_opaque}, masked {n_masked}");
    assert!(
        n_opaque * 10 > n_masked * 13,
        "a solid card darkens the sphere beside it ({n_opaque} vs {n_masked})"
    );
}

#[test]
fn traced_passes_report_gpu_timing_scopes() {
    let Some(mut app) = headless_app(W, H) else { return };
    if !has_rt(&app) {
        eprintln!("skipping GPU test: no hardware ray tracing");
        return;
    }
    *post_common::frame_settings(&mut app) = FrameSettings::default().with_gpu_timing(true);
    sun(&mut app);
    floor(
        &mut app,
        Material::color(Vec4::new(0.3, 0.3, 0.35, 1.0)).with_metallic_roughness(0.0, 0.1),
    );
    cuboid(
        &mut app,
        Material::color(Vec4::new(0.8, 0.4, 0.2, 1.0)),
        Vec3::new(0.0, 1.0, -3.0),
        Vec3::splat(2.0),
    );
    camera(&mut app, plain().with_ray_tracing(RayTracing::on()));
    frames(&mut app, 8);
    let t = app.resources.expect::<GpuTimings>().clone();
    if !t.supported {
        eprintln!("skipping: no timestamp queries");
        return;
    }
    for label in [
        "gbuffer",
        "post.rt_shadow",
        "post.rt_reflect",
        "post.rt_accum",
        "post.rt_ao",
        "post.rt_blur",
    ] {
        assert!(
            t.scopes.iter().any(|s| s.label == label),
            "no `{label}` scope in {:?}",
            t.scopes
        );
    }
}

/// Check actual target pixels as well as dispatch counts. The primary camera is
/// deliberately left without scene effects, as in a temporal smoothing setup.
#[test]
fn hdr_texture_receives_screen_and_traced_occlusion() {
    let Some(mut app) = headless_app(W, H) else { return };
    if app.resources.expect::<Renderer>().graphics_caps().hdr_format.is_none() {
        return;
    }
    app.insert_resource(AmbientLight {
        color: Vec3::ONE,
        intensity: 0.8,
    });
    floor(&mut app, Material::color(Vec4::splat(1.0)));
    cuboid(
        &mut app,
        Material::color(Vec4::ONE),
        Vec3::new(0., 1., -3.),
        Vec3::splat(2.),
    );
    let rt = app
        .resources
        .expect_mut::<RenderAssets>()
        .add_render_target_with(W, H, RenderTargetDesc::hdr());
    let cam = camera(&mut app, plain());
    app.world.get::<&mut Camera3d>(cam).unwrap().target = RenderTarget::Texture(rt);
    camera(&mut app, plain());
    let capture = |app: &mut App| {
        render(app);
        let view = app.resources.expect::<RenderAssets>().render_target_view(rt).unwrap();
        common::read_texture(app.resources.expect::<Renderer>(), view.texture())
    };
    let base = capture(&mut app);
    let darkened = |image: &[[f32; 4]]| image.iter().zip(&base).filter(|(p, q)| p[0] + 0.05 < q[0]).count();
    set_post(&mut app, cam, plain().with_ssao(Ssao::on().with_radius(1.5)));
    let n = darkened(&capture(&mut app));
    eprintln!("SSAO on HDR texture darkened {n} pixels");
    assert!(n > 100);
    if has_rt(&app) {
        set_post(
            &mut app,
            cam,
            plain().with_ray_tracing(RayTracing {
                enabled: true,
                ..RayTracing::default().with_ao(RtAo::on().with_rays(4).with_radius(1.5))
            }),
        );
        let n = darkened(&capture(&mut app));
        eprintln!("Ray-traced AO on HDR texture darkened {n} pixels");
        assert!(stats(&app).rt_passes > 0 && n > 100);
    }
}

#[test]
fn traced_hit_reflectance_updates_without_rebuilding_geometry() {
    let Some(mut app) = headless_app(W, H) else { return };
    if !has_rt(&app) {
        return;
    }
    app.insert_resource(AmbientLight {
        color: Vec3::ZERO,
        intensity: 0.,
    });
    floor(&mut app, Material::color(Vec4::ONE).with_metallic_roughness(1., 0.));
    // Grazing light reaches the panel without directly lighting the mirror.
    app.world.spawn((
        Transform::IDENTITY,
        DirectionalLight {
            color: Vec3::ONE,
            intensity: 1.,
        },
    ));
    let panel = cuboid(
        &mut app,
        Material::color(Vec4::W)
            .with_metallic_roughness(0., 0.65)
            .with_reflectance(0.),
        Vec3::new(0., 1.5, -4.),
        Vec3::new(3., 3., 0.2),
    );
    camera(
        &mut app,
        plain().with_ray_tracing(RayTracing {
            enabled: true,
            ..RayTracing::default().with_reflections(RtReflections::on())
        }),
    );
    let dark = frames(&mut app, 4);
    app.world.get::<&mut Material>(panel).unwrap().reflectance = 1.;
    render(&mut app);
    assert_eq!(stats(&app).rt_tlas_builds, 0);
    let bright = frames(&mut app, 3);
    // Only measure the reflection, below the base of the panel.
    let count = (H * 2 / 3..H)
        .flat_map(|y| (0..W).map(move |x| (x, y)))
        .filter(|&(x, y)| bright.get(x, y)[0] > dark.get(x, y)[0].saturating_add(30))
        .count();
    eprintln!("{count} reflected pixels brightened");
    assert!(count > 100, "only {count} reflected pixels brightened");
}
