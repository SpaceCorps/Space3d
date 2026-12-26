//! Bounds, visibility and culling statistics across CPU and GPU draw paths.

use super::*;

/// Regression: `set_bounds(Some)` → edits → `set_bounds(None)` kept a stale automatic AABB that
/// no longer contained any instance, so the CPU path culled the whole buffer.
#[test]
fn clearing_user_bounds_recomputes_automatic_bounds() {
    let Some(mut app) = headless_app(64, 64) else { return };
    set_path(&mut app, DrawPath::CpuDirect);
    let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(0.2));
    let data = (0..100)
        .map(|i| InstanceCompact::new(Vec3::new(i as f32 * 0.01, 0.0, 0.0), Quat::IDENTITY, 1.0))
        .collect();
    let h = app
        .resources
        .expect_mut::<InstanceBuffers>()
        .insert(InstanceBuffer::from_vec(data, BufferUsage::Dynamic));
    app.world.spawn((InstancedMesh {
        mesh,
        material: Material::unlit(Vec4::ONE),
        instances: h,
    },));
    let cam = spawn_camera(&mut app, 10.0);
    render_to_image(&mut app).expect("capture");
    app.resources
        .expect_mut::<InstanceBuffers>()
        .get_mut::<InstanceCompact>(h)
        .unwrap()
        .set_bounds(Some(Aabb::new(Vec3::splat(-1e5), Vec3::splat(1e5))));
    // Move everything to x = 1000, 10 instances (< 50 %) per frame.
    for round in 0..10 {
        let buf = app
            .resources
            .expect_mut::<InstanceBuffers>()
            .get_mut::<InstanceCompact>(h)
            .unwrap();
        for i in round * 10..round * 10 + 10 {
            buf.set(
                i,
                InstanceCompact::new(Vec3::new(1000.0 + i as f32 * 0.01, 0.0, 0.0), Quat::IDENTITY, 1.0),
            );
        }
        render_to_image(&mut app).expect("capture");
    }
    app.resources
        .expect_mut::<InstanceBuffers>()
        .get_mut::<InstanceCompact>(h)
        .unwrap()
        .set_bounds(None);
    app.world.get::<&mut Transform>(cam).unwrap().translation.x = 1000.5;
    let img = render_to_image(&mut app).expect("capture");
    let s = stats(&app);
    assert_eq!((s.instances_drawn, s.culled), (100, 0), "{s:?}");
    assert_eq!(img.get(32, 32), [255, 255, 255, 255]);
}

/// Thin quad in the XY plane along (1,1,0)/√2 (half-length `l`, half-width `w`), facing +Z.
fn diagonal_quad(l: f32, w: f32) -> MeshData {
    let a = Vec3::new(1.0, 1.0, 0.0).normalize();
    let p = Vec3::new(-1.0, 1.0, 0.0).normalize();
    let v = [-a * l - p * w, a * l - p * w, a * l + p * w, -a * l + p * w];
    MeshData {
        positions: v.iter().map(|x| x.to_array()).collect(),
        normals: vec![[0.0, 0.0, 1.0]; 4],
        uvs: vec![[0.0, 0.0]; 4],
        colors: vec![],
        indices: vec![0, 1, 2, 0, 2, 3],
    }
}

/// Regression: the bounding-sphere scale used the longest matrix column, which underestimates
/// sheared matrices (non-uniform parent scale × rotated child), so geometry crossing the frustum
/// edge was culled on every path.
#[test]
fn sheared_transforms_are_not_culled_while_visible() {
    let Some(mut app) = headless_app(256, 256) else { return };
    let best = best_path(&app);
    let quad = app
        .resources
        .expect_mut::<RenderAssets>()
        .add_mesh(diagonal_quad(1.0, 0.1));
    let material = Material {
        double_sided: true,
        ..Material::unlit(Vec4::ONE)
    };
    // Parent scale (1, 4, 1) × child rotation 45° maps the quad's long axis to (0, 4, 0): the
    // quad reaches y = -4.75, inside the ortho frustum (bottom -5), although the longest column
    // (2.92) says the sphere ends below it.
    let py = -8.75;
    let parent = app
        .world
        .spawn((Transform::from_xyz(-2.0, py, 0.0).with_scale(Vec3::new(1.0, 4.0, 1.0)),));
    app.world.spawn((
        Transform::default().with_rotation(Quat::from_rotation_z(std::f32::consts::FRAC_PI_4)),
        Parent(parent),
        Mesh3d(quad),
        material.clone(),
    ));
    // The same sheared matrix through an explicit InstanceTransform buffer.
    let m = Mat4::from_translation(Vec3::new(2.0, py, 0.0))
        * Mat4::from_scale(Vec3::new(1.0, 4.0, 1.0))
        * Mat4::from_rotation_z(std::f32::consts::FRAC_PI_4);
    let h = app
        .resources
        .expect_mut::<InstanceBuffers>()
        .insert(InstanceBuffer::from_vec(
            vec![InstanceTransform::from_mat4(m)],
            BufferUsage::Dynamic,
        ));
    app.world.spawn((InstancedMesh {
        mesh: quad,
        material,
        instances: h,
    },));
    app.world.spawn((
        Transform::from_xyz(0.0, 0.0, 5.0),
        Camera3d {
            projection: Projection::Orthographic {
                height: 10.0,
                near: 0.1,
                far: 100.0,
            },
            ..Camera3d::default().with_clear_color(Vec4::new(0.0, 0.0, 1.0, 1.0))
        },
    ));
    for path in gpu_paths_up_to(best) {
        set_path(&mut app, path);
        app.resources.expect_mut::<RenderSettings>().frustum_culling = false;
        let unculled = render_to_image(&mut app).expect("capture");
        app.resources.expect_mut::<RenderSettings>().frustum_culling = true;
        let culled = render_to_image(&mut app).expect("capture");
        let lit = |img: &ImageData, x0: u32, x1: u32| {
            (x0..x1)
                .flat_map(|x| (0..256).map(move |y| (x, y)))
                .filter(|&(x, y)| img.get(x, y) != CLEAR)
                .count()
        };
        for (name, x0, x1) in [("ecs", 0, 128), ("explicit", 128, 256)] {
            let expected = lit(&unculled, x0, x1);
            assert!(expected > 10, "{path:?} {name}: quad tip visible without culling");
            assert_eq!(
                lit(&culled, x0, x1),
                expected,
                "{path:?} {name}: visible geometry culled"
            );
        }
    }
}

/// Regression: the CPU path culled an explicit buffer only as a whole (one box around every
/// instance), so a buffer spanning the world drew all its instances whenever any part of it
/// was on screen. Blocks of instances are culled individually now, and each visible run of
/// blocks is one draw.
#[test]
fn cpu_path_culls_explicit_buffers_per_block() {
    let Some(mut app) = headless_app(96, 64) else { return };
    set_path(&mut app, DrawPath::CpuDirect);
    let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(0.4));
    // Two 10 km rows starting at x = 0: instances 0.. and n/2.. are both next to the camera.
    let n = 100_000usize;
    let data = (0..n)
        .map(|i| {
            let k = i % (n / 2);
            let y = if i < n / 2 { 0.5 } else { -0.5 };
            InstanceCompact::new(
                Vec3::new(k as f32 * 0.2 - 1.0, y, 0.0),
                Quat::from_rotation_z(i as f32),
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
        material: Material::unlit(Vec4::ONE),
        instances: h,
    },));
    spawn_camera(&mut app, 6.0);
    let culled = render_to_image(&mut app).expect("capture");
    let s = stats(&app);
    assert_eq!(s.instances, n as u64);
    assert!(
        s.instances_drawn > 0 && s.instances_drawn <= 4 * 4096,
        "only the blocks near the camera: {s:?}"
    );
    assert_eq!(s.culled + s.instances_drawn, n as u64);
    assert_eq!(s.draw_calls, 2, "one run at the start of each row: {s:?}");
    assert!(count_rgb(&culled, [255, 255, 255]) > 100);

    app.resources.expect_mut::<RenderSettings>().frustum_culling = false;
    let full = render_to_image(&mut app).expect("capture");
    assert_eq!(stats(&app).instances_drawn, n as u64);
    assert_eq!(
        diff_fraction(&culled, &full, 0),
        0.0,
        "culling must not change the image"
    );
}

/// Regression: on the CPU path every changed ECS matrix was uploaded, although culled batches
/// draw nothing and partially visible ones draw from a separate buffer. Now only batches drawn
/// straight from the ECS buffer upload; the others keep their changes pending until they are.
#[test]
fn cpu_path_uploads_ecs_matrices_only_for_drawn_batches() {
    let build = |app: &mut App| {
        set_path(app, DrawPath::CpuDirect);
        let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(0.3));
        let mut entities = Vec::new();
        // Batch A (red) in front of the camera, batch B (green) behind it.
        for (z, color) in [
            (0.0, Vec4::new(1.0, 0.0, 0.0, 1.0)),
            (16.0, Vec4::new(0.0, 1.0, 0.0, 1.0)),
        ] {
            for i in 0..100 {
                let p = Vec3::new((i % 10) as f32 * 0.5 - 2.25, (i / 10) as f32 * 0.4 - 1.8, z);
                entities.push(app.world.spawn((
                    Transform::from_xyz(p.x, p.y, p.z),
                    Mesh3d(mesh),
                    Material::unlit(color),
                )));
            }
        }
        let cam = app.world.spawn((
            Transform::from_xyz(0.0, 0.0, 8.0),
            Camera3d::default().with_clear_color(Vec4::new(0.0, 0.0, 1.0, 1.0)),
        ));
        (entities, cam)
    };
    let Some(mut app) = headless_app(64, 64) else { return };
    let (entities, cam) = build(&mut app);
    render_to_image(&mut app).expect("capture");
    for frame in 0..3 {
        for &e in &entities {
            app.world.get::<&mut Transform>(e).unwrap().translation.y += 0.01;
        }
        render_to_image(&mut app).expect("capture");
        let s = stats(&app);
        assert_eq!((s.instances_drawn, s.culled), (100, 100), "{s:?}");
        assert_eq!(s.instance_bytes_uploaded, 100 * 64, "frame {frame}: only batch A");
    }
    // Turn around: B's pending matrices are uploaded now, A's are not needed.
    *app.world.get::<&mut Transform>(cam).unwrap() =
        Transform::from_xyz(0.0, 0.0, 8.0).looking_at(Vec3::new(0.0, 0.0, 20.0), Vec3::Y);
    let img = render_to_image(&mut app).expect("capture");
    assert_eq!(stats(&app).instance_bytes_uploaded, 100 * 64);
    assert!(count_rgb(&img, [0, 255, 0]) > 200, "batch B visible");

    // Identical to a scene built in its final state.
    let Some(mut fresh) = headless_app(64, 64) else { return };
    let (fresh_entities, fresh_cam) = build(&mut fresh);
    for (&e, &f) in entities.iter().zip(&fresh_entities) {
        *fresh.world.get::<&mut Transform>(f).unwrap() = *app.world.get::<&Transform>(e).unwrap();
    }
    *fresh.world.get::<&mut Transform>(fresh_cam).unwrap() = *app.world.get::<&Transform>(cam).unwrap();
    let expected = render_to_image(&mut fresh).expect("capture");
    assert_eq!(diff_fraction(&img, &expected, 0), 0.0);
}

/// A partially visible ECS batch large enough to be culled on all threads renders exactly like
/// the unculled scene, and a still frame afterwards uploads nothing.
#[test]
fn large_partially_visible_ecs_batch_renders_like_unculled() {
    let Some(mut app) = headless_app(96, 64) else { return };
    set_path(&mut app, DrawPath::CpuDirect);
    let mesh = app
        .resources
        .expect_mut::<RenderAssets>()
        .add_mesh(MeshData::cube(0.12));
    let n = 20_000;
    for i in 0..n {
        let p = Vec3::new((i % 200) as f32 * 0.15 - 4.0, (i / 200) as f32 * 0.15 - 7.5, 0.0);
        app.world.spawn((
            Transform::from_xyz(p.x, p.y, p.z),
            Mesh3d(mesh),
            Material::unlit(Vec4::new(1.0, 1.0, 0.0, 1.0)),
        ));
    }
    spawn_camera(&mut app, 8.0);
    let culled = render_to_image(&mut app).expect("capture");
    let s = stats(&app);
    assert!(s.instances_drawn > 1000 && s.instances_drawn < n as u64 / 2, "{s:?}");
    assert_eq!(s.culled + s.instances_drawn, n as u64);
    assert_eq!(s.draw_calls, 1);
    app.resources.expect_mut::<RenderSettings>().frustum_culling = false;
    let full = render_to_image(&mut app).expect("capture");
    assert_eq!(diff_fraction(&culled, &full, 0), 0.0);
    app.resources.expect_mut::<RenderSettings>().frustum_culling = true;
    render_to_image(&mut app).expect("capture");
    render_to_image(&mut app).expect("capture");
    assert_eq!(stats(&app).instance_bytes_uploaded, 0, "{:?}", stats(&app));
}

/// `InstanceHalf` (f16 position + scale, snorm16 rotation, 16 B) is culled per instance like
/// the f32 formats: a GPU culling dispatch runs, off-screen instances are rejected (CPU path:
/// per block; GPU paths: per instance, read back a frame later) and the image matches the
/// f32 `InstanceCompact` rendering of the same instances.
#[test]
fn half_precision_instances_are_culled() {
    let Some(mut app) = headless_app(64, 64) else { return };
    let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(0.5));
    // 10 visible instances, 1000 off to the side (x = 500..).
    let pose = |i: usize| {
        let visible = i < 10;
        let p = if visible {
            Vec3::new(i as f32 * 0.5 - 2.25, 0.25 * (i % 3) as f32, 0.0)
        } else {
            Vec3::new(500.0 + i as f32 * 0.5, 0.0, 0.0)
        };
        (p, Quat::from_rotation_y(i as f32 * 0.3), 1.0 + (i % 4) as f32 * 0.25)
    };
    let half: Vec<_> = (0..1010)
        .map(pose)
        .map(|(p, r, s)| InstanceHalf::new(p, r, s))
        .collect();
    let full: Vec<_> = (0..1010)
        .map(pose)
        .map(|(p, r, s)| InstanceCompact::new(p, r, s))
        .collect();
    let buffers = app.resources.expect_mut::<InstanceBuffers>();
    let half = buffers.insert(InstanceBuffer::from_vec(half, BufferUsage::Static));
    let full = buffers.insert(InstanceBuffer::from_vec(full, BufferUsage::Static));
    let material = Material::unlit(Vec4::new(1.0, 1.0, 0.0, 1.0));
    let e = app.world.spawn((InstancedMesh {
        mesh,
        material: material.clone(),
        instances: half,
    },));
    spawn_camera(&mut app, 6.0);
    let render = |app: &mut App, instances| {
        app.world.get::<&mut InstancedMesh>(e).unwrap().instances = instances;
        render_to_image(app).expect("capture");
        render_to_image(app).expect("capture")
    };
    for path in paths_up_to(best_path(&app)) {
        set_path(&mut app, path);
        let reference = render(&mut app, full);
        let img = render(&mut app, half);
        let s = stats(&app);
        assert!(diff_fraction(&reference, &img, 0) < 0.002, "{path:?}");
        assert!(count_rgb(&img, [255, 255, 0]) > 100, "{path:?}");
        assert_eq!(s.instances, 1010, "{path:?}");
        if path == DrawPath::CpuDirect {
            // One 4096-instance culling block holds all 1010 and reaches into the view.
            assert_eq!((s.instances_drawn, s.culled, s.compute_dispatches), (1010, 0, 0));
        } else {
            assert!(
                s.compute_dispatches >= 2,
                "{path:?}: f16 positions are GPU-culled: {s:?}"
            );
            assert_eq!(s.gpu_counts_frame, Some(s.frame - 1), "{path:?}");
            assert_eq!((s.instances_drawn, s.culled), (10, 1000), "{path:?}: {s:?}");
        }
    }

    // Only off-screen instances: nothing is drawn on any path, the image is clear.
    let far: Vec<_> = (10..1010)
        .map(pose)
        .map(|(p, r, s)| InstanceHalf::new(p, r, s))
        .collect();
    app.resources
        .expect_mut::<InstanceBuffers>()
        .get_mut::<InstanceHalf>(half)
        .unwrap()
        .replace(far);
    for path in paths_up_to(best_path(&app)) {
        set_path(&mut app, path);
        let img = render(&mut app, half);
        let s = stats(&app);
        assert_eq!(count_rgb(&img, [0, 0, 255]), 64 * 64, "{path:?}");
        assert_eq!((s.instances_drawn, s.culled), (0, 1000), "{path:?}: {s:?}");
        if path == DrawPath::CpuDirect {
            assert_eq!(s.draw_calls, 0, "{path:?}: the block is culled on the CPU");
        } else {
            assert!(s.compute_dispatches >= 2, "{path:?}");
        }
    }
}

/// GPU paths report the visible (post-cull) counts of an earlier frame, read back without
/// blocking; `gpu_counts_frame` says which. CPU culling reports the current frame.
#[test]
fn gpu_culling_stats_are_read_back() {
    let Some(mut app) = headless_app(96, 96) else { return };
    let best = best_path(&app);
    let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(0.5));
    for i in 0..220 {
        let p = if i < 20 {
            Vec3::new((i % 5) as f32 - 2.0, (i / 5) as f32 - 1.5, 0.0)
        } else {
            Vec3::new(1000.0 + i as f32, 0.0, -(i as f32))
        };
        app.world
            .spawn((Transform::from_xyz(p.x, p.y, p.z), Mesh3d(mesh), Material::default()));
    }
    spawn_camera(&mut app, 8.0);
    let mut previous_gpu = false;
    for path in paths_up_to(best) {
        set_path(&mut app, path);
        render_to_image(&mut app).expect("capture");
        let first = stats(&app);
        render_to_image(&mut app).expect("capture");
        let s = stats(&app);
        assert_eq!(
            (s.instances, s.instances_drawn, s.culled),
            (220, 20, 200),
            "{path:?}: {s:?}"
        );
        assert_eq!(s.triangles, 20 * 12, "{path:?}");
        if path == DrawPath::CpuDirect {
            assert_eq!(s.gpu_counts_frame, None);
        } else {
            if previous_gpu {
                assert_eq!(first.gpu_counts_frame, Some(first.frame - 1), "{path:?}");
            } else {
                // The first GPU-culled frame has no earlier counts: it reports the upper bound.
                assert_eq!((first.gpu_counts_frame, first.instances_drawn), (None, 220), "{path:?}");
            }
            assert_eq!(s.gpu_counts_frame, Some(first.frame), "{path:?}: one frame of latency");
        }
        previous_gpu = path.gpu_culling();
    }
    if best == DrawPath::CpuDirect {
        eprintln!("GPU culling unsupported: only the CPU path was checked");
    }
}
