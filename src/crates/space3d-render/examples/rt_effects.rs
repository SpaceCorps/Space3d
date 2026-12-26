//! Render a wet street (mirror-like asphalt, a glass-like slab, neon and lamp emissives, a
//! canopy that shades the sun) with the screen-space fallbacks and each hardware ray-traced
//! effect, save one PNG per variant and print the GPU time of each pass.
//!
//! `cargo run -p space3d-render --example rt_effects -- out_dir [width height [dusk]]`
//!
//! Writes `base.png`, `fallback.png` (SSR + SSAO + shadow map), `rt_shadow.png`,
//! `rt_reflect.png`, `rt_ao.png` and `rt_all.png` (src/docs/graphics/ray-tracing.md). Without ray
//! tracing hardware (or with `SPACE3D_RT=0`) only the first two are written.

use space3d_core::HdrImageData;
use space3d_core::prelude::*;
use space3d_render::*;

/// A vertical sky gradient panorama (linear HDR): bright warm horizon, blue zenith, dark ground.
fn sky_panorama(dusk: bool) -> HdrImageData {
    let (w, h) = (128u32, 64u32);
    let mut pixels = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        let t = (y as f32 + 0.5) / h as f32;
        let elev = 1.0 - 2.0 * t;
        let c = if dusk {
            Vec3::new(0.13, 0.07, 0.16).lerp(Vec3::new(0.006, 0.012, 0.045), elev.max(0.0).sqrt())
        } else if elev >= 0.0 {
            let k = elev.powf(0.5);
            Vec3::new(0.95, 0.85, 0.75).lerp(Vec3::new(0.25, 0.45, 0.95), k) * 1.4
        } else {
            Vec3::new(0.12, 0.12, 0.13)
        };
        for _ in 0..w {
            pixels.push([c.x, c.y, c.z, 1.0]);
        }
    }
    HdrImageData::new(w, h, pixels)
}

fn build(app: &mut App, post: PostProcess, dusk: bool) -> (Entity, Vec<Entity>, [MeshHandle; 2]) {
    let (cube, sphere, plane) = {
        let a = app.resources.expect_mut::<RenderAssets>();
        (
            a.add_mesh(MeshData::cube(1.0)),
            a.add_mesh(MeshData::sphere(1.0, 48, 24)),
            a.add_mesh(MeshData::plane(160.0)),
        )
    };
    let sky = app
        .resources
        .expect_mut::<RenderAssets>()
        .add_cubemap(CubemapSource::from_equirect_hdr(&sky_panorama(dusk)));
    // Wet asphalt: dark, very smooth.
    app.world.spawn((
        Transform::from_xyz(0.0, 0.0, 0.0),
        Mesh3d(plane),
        Material::color(Vec4::new(0.04, 0.04, 0.045, 1.0)).with_metallic_roughness(0.0, 0.12),
    ));
    // Two rows of buildings along a street (x = +-9.5), with lit windows (emissive strips).
    for i in 0..9 {
        let z = -2.0 - i as f32 * 7.0;
        for (side, shade) in [(-1.0f32, 0.0f32), (1.0, 0.12)] {
            let height = 6.0 + ((i * 7 + side as i32 * 3).rem_euclid(5)) as f32 * 3.0;
            let tone = 0.35 + shade + 0.04 * (i % 3) as f32;
            let mesh = app
                .resources
                .expect_mut::<RenderAssets>()
                .add_mesh(MeshData::cuboid_tiled(Vec3::new(6.0, height, 5.5), 4.0));
            app.world.spawn((
                Transform::from_xyz(side * 9.5, height * 0.5, z),
                Mesh3d(mesh),
                Material::color(Vec4::new(tone, tone * 0.95, tone * 0.9, 1.0)).with_metallic_roughness(0.0, 0.85),
            ));
            // A street lamp: a hot emissive bulb above the sidewalk.
            app.world.spawn((
                Transform::from_xyz(side * 5.2, 4.5, z).with_scale(Vec3::splat(0.25)),
                Mesh3d(sphere),
                Material::unlit(Vec4::new(30.0, 22.0, 12.0, 1.0)),
            ));
            // A neon strip on the facade facing the street.
            let neon = if (i + (side > 0.0) as i32) % 2 == 0 {
                Vec3::new(2.0, 0.2, 9.0)
            } else {
                Vec3::new(0.2, 8.0, 3.0)
            };
            app.world.spawn((
                Transform::from_xyz(side * 6.4, 3.0, z).with_scale(Vec3::new(0.1, 0.4, 3.0)),
                Mesh3d(cube),
                Material::unlit(neon.extend(1.0)),
            ));
            // Keep each source just outside the emissive mesh so secondary shadow
            // rays can reach it. Limit the scene to 16 local lights.
            if dusk && i < 4 {
                for (x, y, color, intensity) in [
                    (5.2, 4.1, Vec3::new(1.0, 0.54, 0.24), 16.0),
                    (5.95, 3.0, neon.normalize(), 24.0),
                ] {
                    app.world.spawn((
                        Transform::from_xyz(side * x, y, z),
                        PointLight {
                            color,
                            intensity,
                            range: 9.0,
                        },
                    ));
                }
            }
        }
    }
    // A glass-like slab (smooth dark metal), a metal sphere, a red car-like box.
    app.world.spawn((
        Transform::from_xyz(-3.2, 2.0, -9.0).with_scale(Vec3::new(0.3, 4.0, 3.5)),
        Mesh3d(cube),
        Material::color(Vec4::new(0.15, 0.25, 0.3, 1.0)).with_metallic_roughness(0.9, 0.04),
    ));
    app.world.spawn((
        Transform::from_xyz(2.2, 1.0, -7.0),
        Mesh3d(sphere),
        Material::color(Vec4::new(0.9, 0.9, 0.95, 1.0)).with_metallic_roughness(1.0, 0.08),
    ));
    app.world.spawn((
        Transform::from_xyz(-1.0, 0.6, -5.0).with_rotation(Quat::from_rotation_y(0.4)),
        Mesh3d(cube),
        Material::color(Vec4::new(0.8, 0.05, 0.04, 1.0)).with_metallic_roughness(0.0, 0.3),
    ));
    // Headlights of the box: two hot emissive squares.
    for dx in [-0.35f32, 0.35] {
        app.world.spawn((
            Transform::from_xyz(-1.0 + dx, 0.55, -4.1).with_scale(Vec3::new(0.25, 0.15, 0.05)),
            Mesh3d(cube),
            Material::unlit(Vec4::new(60.0, 55.0, 45.0, 1.0)),
        ));
    }
    // A canopy over part of the street: its sun shadow falls on the wet road.
    app.world.spawn((
        Transform::from_xyz(2.0, 4.0, -12.0).with_scale(Vec3::new(5.0, 0.2, 5.0)),
        Mesh3d(cube),
        Material::color(Vec4::new(0.3, 0.3, 0.32, 1.0)).with_metallic_roughness(0.0, 0.7),
    ));
    // A tree: a trunk and alpha-masked leaf cards (solid quads to the acceleration structure:
    // they must neither shade nor occlude).
    let (card, ped_a, ped_b) = {
        let a = app.resources.expect_mut::<RenderAssets>();
        (
            a.add_mesh(MeshData::plane(1.0)),
            a.add_mesh(MeshData::sphere(1.0, 12, 8)),
            a.add_mesh(MeshData::sphere(1.0, 16, 10)),
        )
    };
    app.world.spawn((
        Transform::from_xyz(5.2, 1.5, -3.0).with_scale(Vec3::new(0.25, 3.0, 0.25)),
        Mesh3d(cube),
        Material::color(Vec4::new(0.25, 0.15, 0.08, 1.0)).with_metallic_roughness(0.0, 0.9),
    ));
    for i in 0..14 {
        let a = i as f32 * 0.9;
        app.world.spawn((
            Transform::from_xyz(5.2 + a.cos() * 0.8, 3.2 + (i % 3) as f32 * 0.4, -3.0 + a.sin() * 0.8)
                .with_rotation(Quat::from_rotation_y(a) * Quat::from_rotation_x(0.6))
                .with_scale(Vec3::splat(1.1)),
            Mesh3d(card),
            Material {
                blend: BlendMode::AlphaMask,
                double_sided: true,
                ..Material::color(Vec4::new(0.1, 0.45, 0.12, 1.0))
            },
        ));
    }
    // Pedestrians: many small meshes whose mesh is swapped every frame (a walking pose).
    let walkers: Vec<Entity> = (0..24)
        .map(|i| {
            let x = -4.0 + (i % 8) as f32 * 1.1;
            let z = -1.0 - (i / 8) as f32 * 1.6;
            app.world.spawn((
                Transform::from_xyz(x, 0.9, z).with_scale(Vec3::new(0.25, 0.9, 0.2)),
                Mesh3d(ped_a),
                Material::color(Vec4::new(0.35, 0.3, 0.5, 1.0)).with_metallic_roughness(0.0, 0.7),
            ))
        })
        .collect();
    // A lone sphere on the street (it must not be darkened by its own ambient occlusion).
    app.world.spawn((
        Transform::from_xyz(-2.0, 1.2, -3.0).with_scale(Vec3::splat(0.7)),
        Mesh3d(sphere),
        Material::color(Vec4::new(0.8, 0.8, 0.8, 1.0)).with_metallic_roughness(0.0, 0.8),
    ));
    app.world.spawn((
        Transform::from_xyz(0.0, 0.0, 0.0).looking_at(Vec3::new(-0.4, -0.5, -0.6), Vec3::Y),
        DirectionalLight {
            color: Vec3::new(1.0, 0.92, 0.8),
            intensity: if dusk { 0.14 } else { 3.0 },
        },
        DirectionalShadow::default(),
    ));
    let camera = app.world.spawn((
        Transform::from_xyz(0.0, 2.2, 14.0).looking_at(Vec3::new(0.0, 3.0, -20.0), Vec3::Y),
        Camera3d::default().with_clear_color(Vec4::new(0.5, 0.65, 0.95, 1.0)),
        post,
        Skybox::new(sky).with_ground(Vec3::new(0.60, 0.70, 0.82) * if dusk { 0.04 } else { 0.9 }, 0.08),
        EnvironmentLight::new(sky),
    ));
    (camera, walkers, [ped_a, ped_b])
}

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args.next().unwrap_or_else(|| "rt_effects_out".into());
    let width: u32 = args.next().and_then(|v| v.parse().ok()).unwrap_or(1920);
    let height: u32 = args.next().and_then(|v| v.parse().ok()).unwrap_or(1080);
    std::fs::create_dir_all(&out).expect("output directory");

    let mut app = App::new();
    app.add_plugin(RenderPlugin::headless(width, height));
    let Some(renderer) = app.resources.get::<Renderer>() else {
        eprintln!("no GPU adapter available");
        return;
    };
    let rt = renderer.graphics_caps().ray_tracing;
    println!(
        "adapter {} ({:?}), ray tracing: {rt}",
        renderer.capabilities().adapter.name,
        renderer.capabilities().adapter.backend
    );
    app.insert_resource(FrameSettings::default().with_gpu_timing(true));
    let fxaa = |p: PostProcess| p.with_fxaa(FxaaQuality::Medium);
    let dusk = args.next().as_deref() == Some("dusk");
    let (camera, walkers, poses) = build(&mut app, fxaa(PostProcess::default()), dusk);
    let mut frame = 0usize;
    let fog = Fog::city_haze()
        .with_density(if dusk { 0.001 } else { 0.006 })
        .with_height(0.0, 0.06);
    let screen = |p: PostProcess| {
        p.with_fog(fog)
            .with_ssao(Ssao::on().with_radius(1.5))
            .with_ssr(Ssr::on())
    };
    let tracing = |r: RayTracing| screen(PostProcess::default()).with_ray_tracing(r);
    let mut variants = vec![
        ("base", PostProcess::default().with_fog(fog)),
        ("fallback", screen(PostProcess::default())),
    ];
    if rt {
        let on = RayTracing::on();
        variants.extend([
            (
                "rt_shadow",
                tracing(RayTracing {
                    enabled: true,
                    ..RayTracing::default().with_shadows(RtShadows::on().with_rays(4))
                }),
            ),
            (
                "rt_reflect",
                tracing(RayTracing {
                    enabled: true,
                    ..RayTracing::default().with_reflections(RtReflections::on().with_samples(2))
                }),
            ),
            (
                "rt_ao",
                tracing(RayTracing {
                    enabled: true,
                    ..RayTracing::default().with_ao(RtAo::on().with_rays(4))
                }),
            ),
            ("rt_all", tracing(on)),
        ]);
    }
    for (name, post) in variants {
        *app.world.get::<&mut PostProcess>(camera).expect("camera post") = fxaa(post);
        // A few frames: the timings arrive a frame or two late, the first frame builds the
        // acceleration structures.
        let mut swap = |app: &mut App| {
            frame += 1;
            for &w in &walkers {
                app.world.get::<&mut Mesh3d>(w).expect("walker").0 = poses[frame % 2];
            }
        };
        for _ in 0..24 {
            swap(&mut app);
            render_to_image(&mut app).expect("capture");
        }
        swap(&mut app);
        let img = render_to_image(&mut app).expect("capture");
        let timings = app.resources.expect::<GpuTimings>().clone();
        if timings.supported {
            let ms = |l: &str| timings.scope_ms(l);
            println!(
                "{name}: gpu ms  total {:.3}  scene {:.3}  gbuffer {:.3}  shadow {:.3}  ssao {:.3}  ssr {:.3}  rt_shadow {:.3}  rt_reflect {:.3}  rt_ao {:.3}  rt_accum {:.3}  blurs {:.3}  apply {:.3}",
                timings.total_ms,
                ms("scene"),
                ms("gbuffer"),
                ms("shadow"),
                ms("post.ssao"),
                ms("post.ssr"),
                ms("post.rt_shadow"),
                ms("post.rt_reflect"),
                ms("post.rt_ao"),
                ms("post.rt_accum"),
                ms("post.ssao_blur") + ms("post.ssr_blur") + ms("post.rt_blur"),
                ms("post.screenfx"),
            );
        }
        let stats = app.resources.expect::<RenderStats>();
        println!(
            "{name}: rt blas {} tlas {} instances {} rt_passes {}  screen_fx_passes {}  target_bytes {}",
            stats.rt_blas_builds,
            stats.rt_tlas_builds,
            stats.rt_instances,
            stats.rt_passes,
            stats.screen_fx_passes,
            stats.target_bytes
        );
        let path = format!("{out}/{name}.png");
        image::RgbaImage::from_raw(img.width, img.height, img.pixels)
            .expect("size")
            .save(&path)
            .expect("write png");
        println!("wrote {path}");
    }
}
