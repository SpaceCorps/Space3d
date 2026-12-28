//! Instancing, culling, draw paths and upload accounting.

mod culling;
mod formats;
mod streams;

use crate::common;
use common::*;
use space3d_core::prelude::*;
use space3d_render::*;

fn cube_grid(app: &mut App, n: i32, spacing: f32) -> MeshHandle {
    let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(0.5));
    let material = Material::srgb(0.7, 0.7, 0.9);
    for x in 0..n {
        for y in 0..n {
            for z in 0..n {
                let p = Vec3::new(x as f32, y as f32, z as f32) - Vec3::splat((n - 1) as f32 / 2.0);
                app.world.spawn((
                    Transform::from_xyz(p.x * spacing, p.y * spacing, p.z * spacing),
                    Mesh3d(mesh),
                    material.clone(),
                ));
            }
        }
    }
    mesh
}

#[test]
fn thousand_ecs_cubes_are_one_draw_call_on_every_path() {
    let Some(mut app) = headless_app(128, 128) else { return };
    cube_grid(&mut app, 10, 1.0);
    spawn_camera(&mut app, 25.0);
    spawn_sun(&mut app);
    let best = best_path(&app);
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
        render_to_image(&mut app).expect("capture");
        let s = stats(&app);
        assert_eq!(s.draw_path, path);
        assert_eq!(s.batches, 1, "{path:?}");
        assert_eq!(s.instances, 1000, "{path:?}");
        assert_eq!(s.draw_calls, 1, "{path:?}: 1000 cubes, same mesh+material → 1 draw");
        assert_eq!(s.triangles, 12_000, "{path:?}");
        assert_eq!(s.gpu_culling, path != DrawPath::CpuDirect);
    }
}

#[test]
fn cpu_culling_rejects_offscreen_instances() {
    let Some(mut app) = headless_app(64, 64) else { return };
    let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(0.5));
    for i in 0..10 {
        let x = i as f32 * 0.6 - 3.0;
        app.world
            .spawn((Transform::from_xyz(x, 0.0, 0.0), Mesh3d(mesh), Material::default()));
        // Behind the camera and far to the side: never visible.
        app.world
            .spawn((Transform::from_xyz(x, 0.0, 50.0), Mesh3d(mesh), Material::default()));
        app.world.spawn((
            Transform::from_xyz(500.0 + x, 0.0, 0.0),
            Mesh3d(mesh),
            Material::default(),
        ));
    }
    spawn_camera(&mut app, 8.0);
    set_path(&mut app, DrawPath::CpuDirect);
    render_to_image(&mut app).expect("capture");
    let s = stats(&app);
    assert_eq!(s.instances, 30);
    assert_eq!(s.culled, 20);
    assert_eq!(s.instances_drawn, 10);
    assert_eq!(s.draw_calls, 1);

    app.resources.expect_mut::<RenderSettings>().frustum_culling = false;
    render_to_image(&mut app).expect("capture");
    assert_eq!(stats(&app).culled, 0);
}

#[test]
fn gpu_culling_matches_visible_only_scene() {
    let Some(mut app) = headless_app(96, 96) else { return };
    let best = best_path(&app);
    if best == DrawPath::CpuDirect {
        eprintln!("skipping: GPU culling unsupported on this adapter");
        return;
    }
    let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(0.5));
    let visible: Vec<_> = (0..20)
        .map(|i| {
            let p = Vec3::new((i % 5) as f32 - 2.0, (i / 5) as f32 - 1.5, 0.0);
            app.world.spawn((
                Transform::from_xyz(p.x, p.y, p.z),
                Mesh3d(mesh),
                Material::srgb(0.9, 0.5, 0.1),
            ))
        })
        .collect();
    spawn_camera(&mut app, 8.0);
    spawn_sun(&mut app);
    set_path(&mut app, best);
    let only_visible = render_to_image(&mut app).expect("capture");
    for i in 0..200 {
        let p = Vec3::new(1000.0 + i as f32, 0.0, -(i as f32));
        app.world.spawn((
            Transform::from_xyz(p.x, p.y, p.z),
            Mesh3d(mesh),
            Material::srgb(0.9, 0.5, 0.1),
        ));
    }
    let with_hidden = render_to_image(&mut app).expect("capture");
    assert_eq!(stats(&app).instances, 220);
    assert!(
        diff_fraction(&only_visible, &with_hidden, 2) < 0.001,
        "GPU-culled instances must not change the image"
    );
    drop(visible);
}

/// 10k explicit instances: GPU-indirect path and CPU/direct path must render the same image.
#[test]
fn gpu_indirect_matches_cpu_direct_for_10k_instances() {
    let Some(mut app) = headless_app(160, 120) else { return };
    let best = best_path(&app);
    if best == DrawPath::CpuDirect {
        eprintln!("skipping: GPU culling unsupported on this adapter");
        return;
    }
    let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(0.3));
    let mut buf = InstanceBuffer::with_capacity(10_000, BufferUsage::Static);
    for i in 0..10_000 {
        let (x, y) = ((i % 100) as f32, (i / 100) as f32);
        let p = Vec3::new(x * 0.5 - 25.0, y * 0.5 - 25.0, -((i * 7919) % 13) as f32);
        let rot = Quat::from_rotation_y(i as f32 * 0.37) * Quat::from_rotation_x(i as f32 * 0.11);
        buf.push(InstanceCompact::new(p, rot, 0.8 + (i % 5) as f32 * 0.1));
    }
    let instances = app.resources.expect_mut::<InstanceBuffers>().insert(buf);
    app.world.spawn((InstancedMesh {
        mesh,
        material: Material::srgb(0.3, 0.8, 0.5),
        instances,
    },));
    // Camera sees roughly half the grid so culling is exercised.
    app.world.spawn((
        Transform::from_xyz(10.0, 5.0, 20.0).looking_at(Vec3::new(10.0, 5.0, 0.0), Vec3::Y),
        Camera3d::default().with_clear_color(Vec4::new(0.0, 0.0, 1.0, 1.0)),
    ));
    spawn_sun(&mut app);

    set_path(&mut app, DrawPath::CpuDirect);
    let cpu = render_to_image(&mut app).expect("capture");
    assert_eq!(stats(&app).draw_calls, 1);
    let mut images = vec![];
    for path in [
        DrawPath::GpuIndirect,
        DrawPath::GpuMultiDraw,
        DrawPath::GpuMultiDrawCount,
    ] {
        if path > best {
            continue;
        }
        set_path(&mut app, path);
        let gpu = render_to_image(&mut app).expect("capture");
        let s = stats(&app);
        assert!(
            s.gpu_culling && s.indirect_draw_calls == 1 && s.compute_dispatches >= 1,
            "{path:?}: {s:?}"
        );
        let d = diff_fraction(&cpu, &gpu, 3);
        assert!(
            d < 0.002,
            "{path:?} differs from CPU path in {:.3}% of pixels",
            d * 100.0
        );
        images.push(gpu);
    }
    assert!(
        cpu.pixels.chunks(4).filter(|p| *p != CLEAR).count() > 1000,
        "instances visible"
    );
}

#[test]
fn dirty_range_uploads_only_changed_instances() {
    let Some(mut app) = headless_app(32, 32) else { return };
    let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(0.1));
    let data: Vec<_> = (0..100_000)
        .map(|i| {
            InstanceCompact::new(
                Vec3::new((i % 1000) as f32 * 0.2, (i / 1000) as f32 * 0.2, 0.0),
                Quat::IDENTITY,
                1.0,
            )
        })
        .collect();
    let h = app
        .resources
        .expect_mut::<InstanceBuffers>()
        .insert(InstanceBuffer::from_vec(data, BufferUsage::Dynamic));
    app.world.spawn((InstancedMesh {
        mesh,
        material: Material::default(),
        instances: h,
    },));
    spawn_camera(&mut app, 50.0);
    render_to_image(&mut app).expect("capture");
    let first = stats(&app);
    assert_eq!(first.instance_bytes_uploaded, 100_000 * 32);

    let bufs = app.resources.expect_mut::<InstanceBuffers>();
    bufs.get_mut::<InstanceCompact>(h)
        .unwrap()
        .set(54_321, InstanceCompact::new(Vec3::ONE, Quat::IDENTITY, 1.0));
    render_to_image(&mut app).expect("capture");
    let s = stats(&app);
    assert_eq!(s.instance_bytes_uploaded, 32, "exactly one 32-byte instance uploaded");
    assert_eq!(s.buffer_reallocations, 0);

    // Many scattered edits coalesce but stay far below a full upload.
    let buf = app
        .resources
        .expect_mut::<InstanceBuffers>()
        .get_mut::<InstanceCompact>(h)
        .unwrap();
    for i in (0..100_000).step_by(10_000) {
        buf.get_mut(i).scale = 2.0;
    }
    render_to_image(&mut app).expect("capture");
    assert_eq!(stats(&app).instance_bytes_uploaded, 10 * 32);
}

#[test]
fn static_buffer_and_static_scene_upload_nothing_after_first_frame() {
    let Some(mut app) = headless_app(32, 32) else { return };
    let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(0.2));
    let buf = InstanceBuffer::from_vec(
        (0..5000)
            .map(|i| InstanceTransform::from_trs(Vec3::new(i as f32 * 0.01, 0.0, 0.0), Quat::IDENTITY, Vec3::ONE))
            .collect(),
        BufferUsage::Static,
    );
    let h = app.resources.expect_mut::<InstanceBuffers>().insert(buf);
    app.world.spawn((InstancedMesh {
        mesh,
        material: Material::default(),
        instances: h,
    },));
    cube_grid(&mut app, 3, 1.0);
    spawn_camera(&mut app, 10.0);
    spawn_sun(&mut app);
    for frame in 0..4 {
        app.step_ticks(1);
        let s = stats(&app);
        if frame == 0 {
            assert!(s.instance_bytes_uploaded >= 5000 * 64);
        } else {
            assert_eq!(s.instance_bytes_uploaded, 0, "frame {frame}: {s:?}");
            assert_eq!(
                s.bytes_uploaded, 0,
                "frame {frame}: unchanged scene uploads nothing: {s:?}"
            );
            assert_eq!(s.buffer_reallocations, 0, "frame {frame}");
            assert_eq!(
                s.cpu_reallocations, 0,
                "frame {frame}: no scratch growth in steady state"
            );
        }
    }
}

#[test]
fn moving_ecs_entities_upload_only_changed_matrices() {
    let Some(mut app) = headless_app(32, 32) else { return };
    let mesh = cube_grid(&mut app, 10, 1.0);
    let mover = app
        .world
        .spawn((Transform::default(), Mesh3d(mesh), Material::srgb(0.7, 0.7, 0.9)));
    spawn_camera(&mut app, 30.0);
    app.step_ticks(2);
    app.world.get::<&mut Transform>(mover).unwrap().translation.x += 1.0;
    app.step_ticks(1);
    let s = stats(&app);
    assert_eq!(s.instance_bytes_uploaded, 64, "one moved entity = one matrix: {s:?}");
    assert_eq!(s.cpu_reallocations, 0);
}

fn gpu_paths_up_to(best: DrawPath) -> Vec<DrawPath> {
    [
        DrawPath::CpuDirect,
        DrawPath::GpuIndirect,
        DrawPath::GpuMultiDraw,
        DrawPath::GpuMultiDrawCount,
    ]
    .into_iter()
    .filter(|p| *p <= best)
    .collect()
}

/// Tiny deterministic PRNG for test scenes.
fn lcg(seed: &mut u32) -> f32 {
    *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    (*seed >> 8) as f32 / (1u32 << 24) as f32
}

/// Regression: GPU culling compacted visible instances (and draws) with atomics, so their order
/// changed from dispatch to dispatch and overlapping alpha-blended instances flickered. The
/// compaction is now order-preserving: every path renders identical bytes frame after frame,
/// and GPU paths draw in exactly the CPU path's order.
#[test]
fn blended_instances_render_deterministically_on_every_path() {
    let Some(mut app) = headless_app(64, 64) else { return };
    let best = best_path(&app);
    let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(1.0));
    let mut seed = 12_345;
    let mut buf = InstanceBuffer::new(BufferUsage::Static);
    for i in 0..5000 {
        // 79 workgroups (scan lanes own blocks of several), a few culled instances between.
        let x = if i % 97 == 0 { 500.0 } else { 0.0 };
        let c = Vec4::new(lcg(&mut seed), lcg(&mut seed), lcg(&mut seed), 0.35);
        buf.push(InstanceTransformColor::new(
            Mat4::from_translation(Vec3::new(x, 0.0, 0.0)),
            c,
        ));
    }
    let instances = app.resources.expect_mut::<InstanceBuffers>().insert(buf);
    let blend = Material {
        alpha_blend: true,
        double_sided: true,
        ..Material::unlit(Vec4::ONE)
    };
    app.world.spawn((InstancedMesh {
        mesh,
        material: blend.clone(),
        instances,
    },));
    // Plain ECS entities with a blended material take the same GPU path.
    let small = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(0.4));
    for i in 0..300 {
        let m = Material {
            base_color: Vec4::new(lcg(&mut seed), lcg(&mut seed), lcg(&mut seed), 0.4),
            ..blend.clone()
        };
        // Two materials alternate so ECS batches form several runs.
        let m = if i % 2 == 0 {
            m
        } else {
            Material {
                base_color: Vec4::new(0.2, 0.9, 0.3, 0.3),
                ..m
            }
        };
        app.world.spawn((
            Transform::from_xyz(lcg(&mut seed) * 0.5, lcg(&mut seed) * 0.5, 0.6)
                .with_rotation(Quat::from_rotation_z(lcg(&mut seed) * 6.0)),
            Mesh3d(if i % 3 == 0 { small } else { mesh }),
            m,
        ));
    }
    spawn_camera(&mut app, 4.0);

    let mut reference: Option<ImageData> = None;
    for path in gpu_paths_up_to(best) {
        set_path(&mut app, path);
        let first = render_to_image(&mut app).expect("capture");
        for frame in 1..8 {
            let img = render_to_image(&mut app).expect("capture");
            let differing = first
                .pixels
                .chunks(4)
                .zip(img.pixels.chunks(4))
                .filter(|(a, b)| a != b)
                .count();
            assert_eq!(
                differing, 0,
                "{path:?}: frame {frame} differs from frame 0 in {differing} px"
            );
        }
        match &reference {
            None => reference = Some(first),
            Some(cpu) => {
                let d = cpu
                    .pixels
                    .chunks(4)
                    .zip(first.pixels.chunks(4))
                    .filter(|(a, b)| a != b)
                    .count();
                assert_eq!(
                    d, 0,
                    "{path:?} draws in a different order than CpuDirect ({d} px differ)"
                );
            }
        }
    }
    let img = reference.expect("CpuDirect ran");
    assert!(img.pixels.chunks(4).filter(|p| *p != CLEAR).count() > 500);
}

/// Interleaved spawn order of 2 meshes × 2 materials still draws material-major: each
/// pipeline and material is bound once, and multi-draw paths merge both meshes of a material
/// into one multi-draw (the first test with several meshes in one run).
#[test]
fn batches_are_ordered_by_pipeline_then_material_then_mesh() {
    let Some(mut app) = headless_app(96, 64) else { return };
    let (cube, sphere) = {
        let a = app.resources.expect_mut::<RenderAssets>();
        (
            a.add_mesh(MeshData::cube(0.8)),
            a.add_mesh(MeshData::sphere(0.5, 16, 8)),
        )
    };
    let m0 = Material::unlit(Vec4::new(1.0, 0.0, 0.0, 1.0));
    let m1 = Material::unlit(Vec4::new(0.0, 1.0, 0.0, 1.0));
    for (i, (mesh, material)) in [(cube, &m0), (sphere, &m1), (sphere, &m0), (cube, &m1)]
        .into_iter()
        .enumerate()
    {
        for k in 0..3 {
            app.world.spawn((
                Transform::from_xyz(i as f32 * 1.1 - 1.65, k as f32 * 1.1 - 1.1, 0.0),
                Mesh3d(mesh),
                material.clone(),
            ));
        }
    }
    spawn_camera(&mut app, 5.0);
    let mut reference = None;
    for path in paths_up_to(best_path(&app)) {
        set_path(&mut app, path);
        let img = render_to_image(&mut app).expect("capture");
        let s = stats(&app);
        assert_eq!(s.batches, 4, "{path:?}");
        assert_eq!(s.pipeline_switches, 1, "{path:?}: {s:?}");
        assert_eq!(s.material_switches, 2, "{path:?}: {s:?}");
        match path {
            DrawPath::CpuDirect | DrawPath::GpuIndirect => assert_eq!(s.draw_calls, 4, "{path:?}"),
            DrawPath::GpuMultiDraw | DrawPath::GpuMultiDrawCount => {
                assert_eq!(
                    (s.draw_calls, s.multi_draw_calls),
                    (2, 2),
                    "{path:?}: one run per material"
                )
            }
        }
        match &reference {
            None => reference = Some(img),
            Some(cpu) => assert!(diff_fraction(cpu, &img, 0) < 0.002, "{path:?} differs from CpuDirect"),
        }
    }
}

/// Dynamic buffers upload their dirty ranges, or everything once more than half is dirty.
#[test]
fn more_than_half_dirty_uploads_the_whole_buffer() {
    let Some(mut app) = headless_app(32, 32) else { return };
    let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(0.1));
    let data = (0..1000)
        .map(|i| InstanceCompact::new(Vec3::new(i as f32 * 0.01, 0.0, 0.0), Quat::IDENTITY, 1.0))
        .collect();
    let h = app
        .resources
        .expect_mut::<InstanceBuffers>()
        .insert(InstanceBuffer::from_vec(data, BufferUsage::Dynamic));
    app.world.spawn((InstancedMesh {
        mesh,
        material: Material::default(),
        instances: h,
    },));
    spawn_camera(&mut app, 10.0);
    render_to_image(&mut app).expect("capture");
    let edit = |app: &mut App, range: std::ops::Range<usize>| {
        let buf = app
            .resources
            .expect_mut::<InstanceBuffers>()
            .get_mut::<InstanceCompact>(h)
            .unwrap();
        for i in range {
            buf.get_mut(i).scale += 0.5;
        }
        render_to_image(app).expect("capture");
        stats(app)
    };
    let s = edit(&mut app, 0..400);
    assert_eq!((s.instance_bytes_uploaded, s.buffer_reallocations), (400 * 32, 0));
    let s = edit(&mut app, 0..600);
    assert_eq!(
        (s.instance_bytes_uploaded, s.buffer_reallocations),
        (1000 * 32, 0),
        "60 % dirty → one full copy"
    );
}

/// Uploads of 1 MiB or more are copied into staging memory by several rayon workers. Every
/// instance of a 3.2 MB buffer must arrive: each one covers exactly one pixel of an
/// orthographic view, so a misplaced or missing chunk leaves background pixels.
#[test]
fn parallel_staging_copies_deliver_every_instance() {
    let (w, h) = (400u32, 250u32);
    let Some(mut app) = headless_app(w, h) else { return };
    set_path(&mut app, DrawPath::CpuDirect);
    app.resources.expect_mut::<RenderSettings>().frustum_culling = false;
    let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(0.8));
    let n = (w * h) as usize;
    let pixel = |i: usize| {
        let (x, y) = ((i % w as usize) as f32, (i / w as usize) as f32);
        Vec3::new(x + 0.5, h as f32 - y - 0.5, 0.0)
    };
    let data = (0..n)
        .map(|i| InstanceCompact::new(pixel(i), Quat::IDENTITY, 1.0))
        .collect();
    let buf = app
        .resources
        .expect_mut::<InstanceBuffers>()
        .insert(InstanceBuffer::from_vec(data, BufferUsage::Dynamic));
    app.world.spawn((InstancedMesh {
        mesh,
        material: Material::unlit(Vec4::ONE),
        instances: buf,
    },));
    app.world.spawn((
        Transform::from_xyz(w as f32 / 2.0, h as f32 / 2.0, 10.0),
        Camera3d::default()
            .with_clear_color(Vec4::new(0.0, 0.0, 1.0, 1.0))
            .with_projection(Projection::Orthographic {
                height: h as f32,
                near: 0.1,
                far: 100.0,
            }),
    ));
    let img = render_to_image(&mut app).expect("capture");
    assert!(stats(&app).instance_bytes_uploaded >= 1 << 20);
    assert_eq!(count_rgb(&img, [255, 255, 255]), n, "every instance covers its pixel");

    // A full rewrite with every instance shifted one row down: the top row empties.
    let b = app
        .resources
        .expect_mut::<InstanceBuffers>()
        .get_mut::<InstanceCompact>(buf)
        .unwrap();
    for (i, v) in b.as_mut_slice().iter_mut().enumerate() {
        v.translation = (pixel(i) - Vec3::Y).to_array();
    }
    let img = render_to_image(&mut app).expect("capture");
    assert_eq!(stats(&app).instance_bytes_uploaded, n as u64 * 32);
    assert_eq!(count_rgb(&img, [255, 255, 255]), n - w as usize);
    assert!((0..w).all(|x| img.get(x, 0) == CLEAR));
}

/// Dynamic buffers grow geometrically: pushing one instance per frame reallocates the GPU
/// buffer O(log n) times, not every frame.
#[test]
fn growing_dynamic_buffers_reallocate_logarithmically() {
    let Some(mut app) = headless_app(16, 16) else { return };
    set_path(&mut app, DrawPath::CpuDirect);
    let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(0.1));
    let h = app
        .resources
        .expect_mut::<InstanceBuffers>()
        .insert(InstanceBuffer::<InstanceCompact>::new(BufferUsage::Dynamic));
    app.world.spawn((InstancedMesh {
        mesh,
        material: Material::default(),
        instances: h,
    },));
    spawn_camera(&mut app, 10.0);
    app.step_ticks(3); // renderer-owned buffers settle
    let mut reallocations = 0;
    for i in 0..1000 {
        app.resources
            .expect_mut::<InstanceBuffers>()
            .get_mut::<InstanceCompact>(h)
            .unwrap()
            .push(InstanceCompact::new(
                Vec3::new(i as f32 * 0.001, 0.0, 0.0),
                Quat::IDENTITY,
                1.0,
            ));
        app.step_ticks(1);
        let s = stats(&app);
        assert_eq!(s.instances, i as u64 + 1);
        reallocations += s.buffer_reallocations;
    }
    // 32 B → 32 kB with 1.5× growth from 256 B: about a dozen steps.
    assert!(reallocations <= 20, "{reallocations} reallocations for 1000 pushes");
}

/// ECS extraction walks archetype columns (large ones gathered on all workers): entities of
/// every archetype that has a mesh and a material are drawn exactly once, hidden ones never,
/// and moving all of them (a parallel diff of the whole ECS buffer) keeps every one in place.
#[test]
fn ecs_extraction_covers_every_archetype() {
    #[derive(Clone, Copy)]
    struct Tag(#[allow(dead_code)] u32);
    let (w, h) = (200u32, 200u32);
    let Some(mut app) = headless_app(w, h) else { return };
    let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(0.8));
    let white = Material::unlit(Vec4::ONE);
    let at = |i: u32| Transform::from_xyz((i % w) as f32 + 0.5, (h - i / w) as f32 - 0.5, 0.0);
    let mut hidden = Vec::new();
    for i in 0..w * h {
        match i % 20 {
            // 90 %: plain archetype (36 000 entities: parallel gather and diff).
            0..=17 => {
                app.world.spawn((at(i), Mesh3d(mesh), white.clone()));
            }
            18 => {
                if i % 40 == 18 {
                    app.world
                        .spawn((at(i), Mesh3d(mesh), white.clone(), Visibility::Visible));
                } else {
                    hidden.push(i);
                    app.world
                        .spawn((at(i), Mesh3d(mesh), white.clone(), Visibility::Hidden));
                }
            }
            _ => {
                app.world.spawn((at(i), Mesh3d(mesh), white.clone(), Tag(i)));
            }
        }
    }
    app.world.spawn((
        Transform::from_xyz(w as f32 / 2.0, h as f32 / 2.0, 10.0),
        Camera3d::default()
            .with_clear_color(Vec4::new(0.0, 0.0, 1.0, 1.0))
            .with_projection(Projection::Orthographic {
                height: h as f32,
                near: 0.1,
                far: 100.0,
            }),
    ));
    let visible = (w * h) as usize - hidden.len();
    for path in paths_up_to(best_path(&app)) {
        set_path(&mut app, path);
        let img = render_to_image(&mut app).expect("capture");
        assert_eq!(count_rgb(&img, [255, 255, 255]), visible, "{path:?}");
        assert!(hidden.iter().all(|&i| img.get(i % w, i / w) == CLEAR), "{path:?}");
        assert_eq!(stats(&app).batches, 1);
    }
    // Move everything one pixel to the right: the first column empties.
    for (_, t) in app.world.query_mut::<(Entity, &mut Transform)>() {
        if t.translation.z == 0.0 {
            t.translation.x += 1.0;
        }
    }
    for path in paths_up_to(best_path(&app)) {
        set_path(&mut app, path);
        let img = render_to_image(&mut app).expect("capture");
        let expected = visible - (0..h).filter(|y| !hidden.contains(&(y * w + w - 1))).count();
        assert_eq!(count_rgb(&img, [255, 255, 255]), expected, "{path:?}");
        assert!((0..h).all(|y| img.get(0, y) == CLEAR), "{path:?}");
    }
}
