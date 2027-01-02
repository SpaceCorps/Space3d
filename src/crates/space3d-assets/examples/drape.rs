//! Drape one cloth, transfer its folds to a four-times smaller mesh and compare them.
//! cargo run -p space3d-assets --features render --example drape -- path/to/new-directory
use space3d_assets::edit::{mesh::*, texture::encode_png};
use space3d_core::prelude::*;
use space3d_render::*;
use std::fs;

fn grid(n: u32, position: impl Fn(u32, u32) -> [f32; 3]) -> MeshData {
    let mut m = MeshData::default();
    for y in 0..=n {
        for x in 0..=n {
            m.positions.push(position(x, y));
            m.uvs.push([x as f32 / n as f32, y as f32 / n as f32]);
            if x < n && y < n {
                let a = y * (n + 1) + x;
                let b = a + n + 1;
                m.indices.extend([a, b, a + 1, b, b + 1, a + 1]);
            }
        }
    }
    recalculate_smooth_normals(&mut m);
    m
}

fn main() {
    let out = std::path::PathBuf::from(std::env::args_os().nth(1).expect("output directory"));
    fs::create_dir(&out).expect("choose a new output directory");
    const N: u32 = 48;
    let panel = grid(N, |x, y| {
        let u = x as f32 / N as f32 - 0.5;
        let v = y as f32 / N as f32 - 0.5;
        [u * 2.7, 0.82 + 0.006 * (18. * u + 12. * v).sin(), v * 2.7]
    });
    let config = ClothConfig {
        bend: 0.03,
        damping: 5.,
        ..Default::default()
    };
    let mut cloth = Cloth::new(&panel, config).unwrap();
    // Raise the support over half a second and let the fabric settle.
    let axis = |i: u32| [Vec3::Y * (0.2 * (i.min(30) as f32 / 30. - 1.)); 2];
    for i in 0..120 {
        cloth
            .step(
                1. / 60.,
                &[ClothCollider {
                    start: axis(i),
                    end: axis(i + 1),
                    radius: 0.62,
                }],
            )
            .unwrap();
    }
    let high = cloth.bake();
    let low = grid(N / 2, |x, y| high.positions[(2 * y * (N + 1) + 2 * x) as usize]);
    let detail = bake_detail(
        &high,
        &low,
        BakeSettings {
            size: 256,
            ao_samples: 16,
            ao_radius: 0.25,
            distance: 0.12,
        },
    )
    .unwrap();
    let covered = detail
        .normal
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[3] > 0)
        .count();
    println!(
        "{} to {} triangles, {covered}/65536 projected texels",
        high.triangle_count(),
        low.triangle_count()
    );
    assert!(covered > 64000);
    fs::write(out.join("high.gltf"), to_gltf(&high)).unwrap();
    fs::write(out.join("low.gltf"), to_gltf(&low)).unwrap();
    let save = |name: &str, img: &ImageData| fs::write(out.join(name), encode_png(img).unwrap()).unwrap();
    save("normal.png", &detail.normal);
    save("ao.png", &detail.occlusion);
    let mut app = App::new();
    app.add_plugin(RenderPlugin::headless(1200, 600));
    if !app.resources.contains::<Renderer>() {
        eprintln!("No adapter. Meshes and maps are ready.");
        return;
    }
    app.insert_resource(AmbientLight {
        color: Vec3::new(0.7, 0.8, 1.),
        intensity: 0.35,
    });
    let assets = app.resources.expect_mut::<RenderAssets>();
    let mut dye = ImageData::new(512, 512);
    for y in 0..512 {
        for x in 0..512 {
            let border = x.min(511 - x).min(y.min(511 - y));
            let color = match border {
                5..=7 | 16..=21 | 26..=27 => [235, 178, 85, 255],
                0..=30 => [22, 33, 57, 255],
                _ => [27, 92, 139, 255],
            };
            dye.set(x, y, color);
        }
    }
    let mut source = TextureSource::from_image(dye);
    source.sampler.filter = FilterMode::Anisotropic(8);
    let mat = Material {
        double_sided: true,
        roughness: 0.76,
        ..Default::default()
    }
    .with_reflectance(0.24)
    .with_texture(assets.add_texture(source));
    let baked = mat
        .clone()
        .with_normal_map(assets.add_image_linear(detail.normal), 1.)
        .with_occlusion_map(assets.add_image_linear(detail.occlusion), 1.);
    let high = assets.add_mesh(high);
    let low = assets.add_mesh(low);
    let floor = assets.add_mesh(MeshData::plane(30.));
    app.world.spawn((
        Transform::from_xyz(0., -1.25, 0.),
        Mesh3d(floor),
        Material::srgb(0.13, 0.16, 0.2).with_reflectance(0.),
    ));
    for (x, mesh, material) in [(-1.19, high, mat), (1.19, low, baked)] {
        app.world.spawn((
            Transform::from_xyz(x, 0., 0.).with_rotation(Quat::from_rotation_y(0.4)),
            Mesh3d(mesh),
            material,
        ));
    }
    for (direction, color, intensity) in [
        (Vec3::new(0.8, -1., -0.4), Vec3::new(1., 0.92, 0.82), 2.1),
        (Vec3::new(-0.2, -0.5, 1.), Vec3::new(0.6, 0.75, 1.), 1.8),
    ] {
        let light = app.world.spawn((
            Transform::IDENTITY.looking_at(direction, Vec3::Y),
            DirectionalLight { color, intensity },
        ));
        if direction.y < -0.75 {
            app.world
                .insert_one(
                    light,
                    DirectionalShadow::new()
                        .with_map_size(2048)
                        .with_fit(ShadowFit::top_down(0., 2., 12.)),
                )
                .unwrap();
        }
    }
    app.world.spawn((
        Transform::from_xyz(0., 1.95, 4.7).looking_at(Vec3::new(0., -0.15, 0.), Vec3::Y),
        Camera3d {
            projection: Projection::Orthographic {
                height: 2.55,
                near: 0.05,
                far: 15.,
            },
            ..Default::default()
        },
        PostProcess::default()
            .without_bloom()
            .with_ssao(Ssao::on().with_radius(0.28)),
    ));
    let img = render_to_image(&mut app).expect("headless capture");
    assert_eq!(app.resources.expect::<Renderer>().gpu_error_count(), 0);
    save("comparison.png", &img);
}
