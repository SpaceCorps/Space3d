//! Headless A/B captures. Run with an output directory, optionally width and height.
//! See src/docs/graphics/materials.md for the scene, timing and texture conventions.

use space3d_core::prelude::*;
use space3d_render::lightmap::{Patch, bake};
use space3d_render::*;
use std::path::Path;

fn paving() -> (ImageData, ImageData) {
    let mut base = ImageData::new(256, 256);
    let mut normal = ImageData::new(256, 256);
    for y in 0..256 {
        for x in 0..256 {
            let u = (x + (y / 64 % 2) * 32) % 64;
            let v = y % 64;
            let edge = u.min(63 - u).min(v.min(63 - v));
            let h = [0, 60, 190, 245, 255][edge.min(4) as usize];
            let shade = 70 + h / 2;
            let bevel = |a: u32| {
                if edge > 3 {
                    128
                } else if a < 4 {
                    64
                } else if a >= 60 {
                    192
                } else {
                    128
                }
            };
            base.set(x, y, [shade, shade - 8, shade - 12, 255]);
            normal.set(x, y, [bevel(u), bevel(63 - v), 240, h]);
        }
    }
    (base, normal)
}

fn save(path: &Path, image: ImageData) {
    image::RgbaImage::from_raw(image.width, image.height, image.pixels)
        .unwrap()
        .save(path)
        .unwrap();
}

fn main() {
    let mut args = std::env::args().skip(1);
    let out = std::path::PathBuf::from(args.next().expect("output directory"));
    let width = args.next().map_or(960, |s| s.parse().unwrap());
    let height = args.next().map_or(540, |s| s.parse().unwrap());
    std::fs::create_dir_all(&out).unwrap();
    // Floor extends from z=6 to -6 as chart v increases. The terracotta wall
    // faces +X and returns light to the floor. No camera-dependent bake inputs.
    let receiver = Patch {
        origin: Vec3::new(-6., 0., 6.),
        u: Vec3::X * 12.,
        v: Vec3::NEG_Z * 12.,
        radiance: Vec3::ZERO,
    };
    let wall = Patch {
        origin: Vec3::new(-3., 0., -5.),
        u: Vec3::Y * 3.,
        v: Vec3::Z * 8.,
        radiance: Vec3::new(1.6, 0.24, 0.06),
    };
    let map = bake(receiver, &[wall], [96, 96], 16).unwrap();
    let file = out.join("indirect.png");
    save(&file, map);
    let loaded = image::open(&file).unwrap().to_rgba8();
    let indirect = ImageData {
        width: loaded.width(),
        height: loaded.height(),
        pixels: loaded.into_raw(),
    };
    let mut app = App::new();
    app.add_plugin(RenderPlugin::headless(width, height));
    if !app.resources.contains::<Renderer>() {
        eprintln!("No GPU adapter for comparison");
        return;
    }
    app.insert_resource(FrameSettings::default().with_gpu_timing(true));
    app.insert_resource(AmbientLight {
        color: Vec3::ONE,
        intensity: 0.09,
    });
    let assets = app.resources.expect_mut::<RenderAssets>();
    let plane = MeshData::plane(12.);
    let uv1 = plane.uvs.iter().map(|[u, v]| [*u, 1. - v]).collect();
    let mesh = assets.add_mesh_with(plane, MeshExtras::new().with_uvs1(uv1));
    let ball = assets.add_mesh(MeshData::sphere(0.82, 80, 40));
    let cube = assets.add_mesh(MeshData::cube(1.));
    let (color, normal) = paving();
    let stone = Material::color(Vec4::ONE)
        .with_texture(assets.add_image(color))
        .with_normal_map(assets.add_image_linear(normal), 0.7)
        .with_tiling(4., 4.);
    let baked = assets.add_texture(TextureSource {
        sampler: SamplerSettings {
            filter: FilterMode::Linear,
            address: AddressMode::Clamp,
        },
        ..TextureSource::from_image(indirect)
    });
    let floor = app.world.spawn((Transform::IDENTITY, Mesh3d(mesh), stone.clone()));
    let paint = Material::srgb(0.15, 0.37, 0.67).with_metallic_roughness(0.34, 0.56);
    let object = app.world.spawn((Transform::IDENTITY, Mesh3d(ball), paint.clone()));
    app.world.spawn((
        Transform::from_xyz(-3.05, 1.5, -1.).with_scale(Vec3::new(0.1, 3., 8.)),
        Mesh3d(cube),
        Material::srgb(0.9, 0.35, 0.18),
    ));
    for z in [-2., -4.] {
        app.world.spawn((
            Transform::from_xyz(0.7, 0.82, z),
            Mesh3d(ball),
            Material::srgb(0.88, 0.71, 0.43),
        ));
    }
    app.world.spawn((
        Transform::IDENTITY.looking_at(Vec3::new(-0.45, -0.65, -0.55), Vec3::Y),
        DirectionalLight {
            color: Vec3::ONE,
            intensity: 1.65,
        },
    ));
    let post = PostProcess {
        dither: false,
        ..PostProcess::default()
    }
    .without_bloom();
    let cam = app.world.spawn((
        Transform::IDENTITY,
        Camera3d::default().with_clear_color(Vec4::new(0.28, 0.37, 0.48, 1.)),
        post,
    ));
    for name in ["base", "coat", "relief", "bounce", "focus", "motion", "all"] {
        let on = |effect| name == effect || name == "all";
        let mut surface = stone.clone();
        let mut finish = paint.clone();
        let mut lens = post;
        if on("coat") {
            finish = finish.with_clear_coat(1., 0.19);
        }
        if on("relief") {
            surface = surface.with_parallax(0.026);
        }
        if on("bounce") {
            surface = surface.with_lightmap(baked, 1.);
        }
        if on("focus") {
            lens = lens.with_depth_of_field(4.4, 10.);
        }
        if on("motion") {
            lens = lens.with_motion_blur(0.85);
        }
        app.world.insert_one(floor, surface).unwrap();
        app.world.insert_one(object, finish).unwrap();
        app.world.insert_one(cam, lens).unwrap();
        let mut times = Vec::new();
        for frame in 0..31 {
            let x = (frame as f32 - 30.) * 0.052;
            let pose = Transform::from_xyz(x, 1.5, 4.8).looking_at(Vec3::new(x, 0.55, 0.), Vec3::Y);
            app.world.insert_one(cam, pose).unwrap();
            app.world
                .insert_one(object, Transform::from_xyz(-0.75 - x * 0.18, 0.82, 0.55))
                .unwrap();
            let image = render_to_image(&mut app).expect("capture");
            let timing = app.resources.expect::<GpuTimings>();
            if frame >= 10 && timing.frame.is_some() {
                times.push(timing.total_ms);
            }
            if frame == 30 {
                save(&out.join(format!("{name}.png")), image);
            }
        }
        assert_eq!(app.resources.expect::<Renderer>().gpu_error_count(), 0);
        times.sort_by(f32::total_cmp);
        let stats = app.resources.expect::<RenderStats>();
        println!(
            "{name}: median GPU scope sum {:?} ms, {} samples, {} passes, {} target bytes",
            times.get(times.len() / 2),
            times.len(),
            stats.render_passes,
            stats.target_bytes
        );
    }
}
