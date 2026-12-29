//! ECS batches above the adapter buffer and storage limits.

use super::*;

/// `n` unlit cubes in a grid `side` wide, from `(x0, -3)` spanning 4 × 6 units.
fn spawn_grid(app: &mut space3d_core::App, mesh: MeshHandle, n: usize, side: usize, x0: f32, rgb: [f32; 3]) {
    spawn_grid_part(app, mesh, n, n, side, x0, rgb);
}

/// The first `n` cubes of the [`spawn_grid`] of `total` cubes (at the same positions).
fn spawn_grid_part(
    app: &mut space3d_core::App,
    mesh: MeshHandle,
    n: usize,
    total: usize,
    side: usize,
    x0: f32,
    rgb: [f32; 3],
) {
    use crate::Mesh3d;
    use space3d_core::Transform;
    let material = Material::unlit(glam::Vec4::new(rgb[0], rgb[1], rgb[2], 1.0));
    for i in 0..n {
        let x = x0 + (i % side) as f32 * 4.0 / side as f32;
        let y = (i / side) as f32 * 6.0 / (total.div_ceil(side)) as f32 - 3.0;
        app.world
            .spawn((Transform::from_xyz(x, y, 0.0), Mesh3d(mesh), material.clone()));
    }
}

/// Regression: the `ecs` instance buffer grew to whatever the scene needed. Past the
/// device's `max_buffer_size` creating it failed validation and every frame was lost,
/// unrelated objects included (a panic in debug builds). Then the matrices past the limit
/// were dropped in batch order, so a small batch sorting after a huge one vanished whole.
/// Now the largest batch is cut (logged once): the frame equals the scene without the cut
/// entities, and the small batches are all drawn.
#[test]
fn ecs_instances_past_max_buffer_size_are_cut_not_fatal() {
    use crate::{Camera3d, RenderStats};
    use space3d_core::{MeshData, Transform};
    // 4 MiB (one staging chunk): 65 536 matrices.
    const MAX: u64 = crate::gpu::STAGING_CHUNK;
    const FIT: usize = (MAX / 64) as usize;
    const RED: usize = 60_000;
    const GREEN: usize = 10_000;
    // A red grid on the left, a green one on the right and one cyan cube (its own
    // material, the last batch); `red` of the RED red cubes are spawned.
    let build = |red: usize| {
        let mut app = limited_app(96, 64, MAX, MAX)?;
        let mesh = app
            .resources
            .expect_mut::<RenderAssets>()
            .add_mesh(MeshData::cube(0.04));
        spawn_grid_part(&mut app, mesh, red, RED, 250, -5.0, [1.0, 0.0, 0.0]);
        for i in 0..GREEN {
            let x = 1.0 + (i % 100) as f32 * 0.04;
            let y = (i / 100) as f32 * 0.06 - 3.0;
            app.world.spawn((
                Transform::from_xyz(x, y, 0.0),
                crate::Mesh3d(mesh),
                Material::unlit(glam::Vec4::new(0.0, 1.0, 0.0, 1.0)),
            ));
        }
        let cube = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(0.6));
        app.world.spawn((
            Transform::from_xyz(-0.5, 2.0, 0.0),
            crate::Mesh3d(cube),
            Material::unlit(glam::Vec4::new(0.0, 1.0, 1.0, 1.0)),
        ));
        app.world.spawn((
            Transform::from_xyz(0.0, 0.0, 8.0),
            Camera3d::default().with_clear_color(glam::Vec4::new(0.0, 0.0, 0.0, 1.0)),
        ));
        Some(app)
    };
    let Some(probe) = limited_app(8, 8, MAX, MAX) else {
        return;
    };
    let best = probe.resources.expect::<Renderer>().capabilities().best_draw_path;
    drop(probe);
    for path in paths_up_to(best) {
        let mut app = build(RED).expect("adapter");
        set_path(&mut app, path);
        // Two frames: the first allocates, the second diffs against the shadow.
        crate::render_to_image(&mut app).expect("capture");
        let cut = crate::render_to_image(&mut app).expect("capture");
        let r = app.resources.expect::<Renderer>();
        assert_eq!(r.gpu_error_count(), 0, "{path:?}");
        assert!(r.frame.scene.ecs_overflow, "{path:?}");
        assert!(r.frame.scene.ecs.gpu.capacity() <= MAX, "{path:?}");
        assert_eq!(
            r.frame.scene.ecs_kept,
            [(FIT - GREEN - 1) as u32, GREEN as u32, 1],
            "{path:?}"
        );
        let stats = app.resources.expect::<RenderStats>();
        assert_eq!((stats.instances, stats.batches), (FIT as u64, 3), "{path:?}");

        // The same scene without the red cubes that were cut.
        let mut app = build(FIT - GREEN - 1).expect("adapter");
        set_path(&mut app, path);
        let reference = crate::render_to_image(&mut app).expect("capture");
        assert!(
            !app.resources.expect::<Renderer>().frame.scene.ecs_overflow,
            "exactly at the limit"
        );
        let d = differing_px(&cut, &reference);
        assert_eq!(
            d, 0,
            "{path:?}: differs from the scene without the cut entities in {d} px"
        );
        assert!(count_px(&cut, [255, 0, 0]) > 500, "{path:?}: red grid");
        assert!(count_px(&cut, [0, 255, 0]) > 300, "{path:?}: green grid");
        assert!(count_px(&cut, [0, 255, 255]) > 20, "{path:?}: the cyan cube");
    }
}

/// Regression: `cpu_visible` collects the partially visible ECS matrices of every view, so
/// with several views it outgrew `max_buffer_size` even though the `ecs` buffer fit, and
/// every frame was lost. A batch that no longer fits is now drawn whole from `ecs`
/// (unculled): the image is unchanged.
#[test]
fn partially_visible_ecs_past_max_buffer_size_is_drawn_unculled() {
    use crate::{Camera3d, RenderTarget};
    use space3d_core::{MeshData, Transform};
    const MAX: u64 = crate::gpu::STAGING_CHUNK;
    // 50 000 matrices (3.2 MB) fit; two render-target views each partially see about two
    // thirds of them (2.1 MB each), the primary view about 90 %. A 1 MiB storage binding
    // keeps the batch on CPU culling on every path.
    let build = |app: &mut space3d_core::App| {
        let mesh = app
            .resources
            .expect_mut::<RenderAssets>()
            .add_mesh(MeshData::cube(0.04));
        // Saturated channels avoid backend-dependent sRGB rounding in the visibility check.
        spawn_grid(app, mesh, 50_000, 250, -6.0, [1.0, 0.0, 1.0]);
        for (order, x) in [(-2, -1.5), (-1, 1.5)] {
            let rt = app.resources.expect_mut::<RenderAssets>().add_render_target(64, 64);
            app.world.spawn((
                Transform::from_xyz(x, 0.0, 7.0),
                Camera3d {
                    order,
                    target: RenderTarget::Texture(rt),
                    ..Default::default()
                },
            ));
        }
        app.world.spawn((
            Transform::from_xyz(1.0, 0.0, 7.0),
            Camera3d::default().with_clear_color(glam::Vec4::new(0.0, 0.0, 0.0, 1.0)),
        ));
    };
    let Some(mut reference) = headless_app(96, 64) else {
        return;
    };
    build(&mut reference);
    set_path(&mut reference, DrawPath::CpuDirect);
    let expected = crate::render_to_image(&mut reference).expect("capture");
    assert!(!reference.resources.expect::<Renderer>().frame.visible_overflow);
    assert!(count_px(&expected, [255, 0, 255]) > 500, "the grid is visible");
    let best = reference.resources.expect::<Renderer>().capabilities().best_draw_path;
    drop(reference);
    for path in paths_up_to(best) {
        let mut app = limited_app(96, 64, MAX, 1 << 20).expect("adapter");
        build(&mut app);
        set_path(&mut app, path);
        crate::render_to_image(&mut app).expect("capture");
        let img = crate::render_to_image(&mut app).expect("capture");
        let r = app.resources.expect::<Renderer>();
        assert_eq!(r.gpu_error_count(), 0, "{path:?}");
        let f = &r.frame;
        assert!(f.visible_overflow, "{path:?}");
        assert!(!f.cpu_visible.is_empty(), "{path:?}: the first view still culls");
        assert!(f.cpu_visible.gpu.capacity() <= MAX, "{path:?}");
        let d = differing_px(&expected, &img);
        assert_eq!(d, 0, "{path:?} differs in {d} px");
    }
}

/// GPU culling binds the `ecs` buffer from offset 0 up to the storage-binding limit, so ECS
/// batches that end inside it keep GPU culling when the whole buffer is larger (before,
/// ECS data past the limit moved every ECS batch to CPU culling).
#[test]
fn ecs_batches_inside_the_storage_binding_keep_gpu_culling() {
    use crate::Camera3d;
    use space3d_core::{MeshData, Transform};
    const BINDING: u64 = 32 << 10;
    let build = |app: &mut space3d_core::App| {
        let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(0.1));
        // 200 matrices (12.8 KB) first, then 1000 (64 KB, past the binding).
        spawn_grid(app, mesh, 200, 20, -5.0, [1.0, 0.0, 0.0]);
        spawn_grid(app, mesh, 1000, 40, 1.0, [0.0, 0.0, 1.0]);
        app.world.spawn((
            Transform::from_xyz(-1.0, 0.0, 6.0),
            Camera3d::default().with_clear_color(glam::Vec4::new(0.0, 0.0, 0.0, 1.0)),
        ));
    };
    let Some(mut app) = limited_app(96, 64, 256 << 20, BINDING) else {
        return;
    };
    build(&mut app);
    let best = app.resources.expect::<Renderer>().capabilities().best_draw_path;
    if best == DrawPath::CpuDirect {
        return;
    }
    set_path(&mut app, DrawPath::CpuDirect);
    let cpu = crate::render_to_image(&mut app).expect("capture");
    for path in paths_up_to(best).skip(1) {
        set_path(&mut app, path);
        let img = crate::render_to_image(&mut app).expect("capture");
        let d = differing_px(&cpu, &img);
        assert_eq!(d, 0, "{path:?} differs from CpuDirect in {d} px");
        let r = app.resources.expect::<Renderer>();
        assert_eq!(r.gpu_error_count(), 0, "{path:?}");
        let f = &r.frame;
        let ecs: Vec<_> = f
            .scene
            .sources
            .iter()
            .filter(|s| s.buffer == SourceBuffer::Ecs)
            .collect();
        assert_eq!(ecs.len(), 2);
        for s in ecs {
            let inside = (s.first + s.count) as u64 * 64 <= BINDING;
            assert_eq!(s.cull != CullSource::None, inside, "{path:?}: batch at {}", s.first);
        }
        assert_eq!(
            f.jobs.iter().filter(|(b, _)| *b == SourceBuffer::Ecs).count(),
            1,
            "{path:?}: the first batch is GPU-culled"
        );
    }
    assert!(count_px(&cpu, [255, 0, 0]) > 50 && count_px(&cpu, [0, 0, 255]) > 50);
}

/// Meshes that draw ranges of one buffer draw what they draw from buffers of their own, on
/// every draw path, and nothing of what lies between the ranges. The GPU culls them all with
/// the dispatches of one buffer; the CPU culls each block of the buffer that a range touches.
#[test]
fn ranges_of_one_buffer_draw_like_buffers_of_their_own() {
    use crate::components::srgb_to_linear;
    use crate::{Camera3d, InstanceBuffer, InstanceRange, InstanceTransformColor, InstancedMesh, RenderStats};
    use space3d_core::{MeshData, Transform};
    let Some(mut app) = headless_app(96, 64) else { return };
    let best = app.resources.expect::<Renderer>().capabilities().best_draw_path;
    let block = crate::instance::CULL_BLOCK;
    // Each row is what one mesh draws. The second has a whole culling block of its own.
    let rows = [30, 2 * block + 700, 1, 10];
    let meshes = {
        let a = app.resources.expect_mut::<RenderAssets>();
        [
            a.add_mesh(MeshData::cube(0.6)),
            a.add_mesh(MeshData::sphere(0.35, 16, 8)),
            a.add_mesh(MeshData::cube(0.4)),
            a.add_mesh(MeshData::sphere(0.3, 8, 6)),
        ]
    };
    let instance = |p: Vec3, rgb: [u8; 3]| {
        let color = Vec3::from(rgb.map(|c| srgb_to_linear(c as f32 / 255.0))).extend(1.0);
        InstanceTransformColor::new(Mat4::from_translation(p), color)
    };
    // The first and the last instance of a row are in view, each in a color of its own.
    let color = |row: usize, last: bool| [60 * row as u8, 255, if last { 200 } else { 80 }];
    let row = |row: usize| {
        let n = rows[row];
        (0..n).map(move |i| match i {
            0 => instance(Vec3::new(row as f32 - 1.5, 0.8, 0.0), color(row, false)),
            _ if i == n - 1 => instance(Vec3::new(row as f32 - 1.5, -0.8, 0.0), color(row, true)),
            _ => instance(Vec3::new(0.0, -1000.0 - i as f32, 0.0), [255, 255, 255]),
        })
    };
    // In view as well, but in no row.
    let between = |n: usize| (0..n).map(move |i| instance(Vec3::new(i as f32 - 1.5, 0.0, 0.0), [255, 0, 0]));
    app.world.spawn((
        Transform::from_xyz(0.0, 0.0, 5.0),
        Camera3d::default().with_clear_color(Vec4::new(0.0, 0.0, 1.0, 1.0)),
    ));
    let paths: Vec<_> = paths_up_to(best).collect();
    let mut draw = |own: bool| {
        let mut parts = Vec::new();
        if own {
            parts.extend((0..rows.len()).map(|r| (r, row(r).collect::<Vec<_>>(), None)));
        } else {
            let mut all: Vec<_> = between(3).collect();
            let mut ranges = Vec::new();
            for (r, &count) in rows.iter().enumerate() {
                ranges.push((all.len() as u32, count as u32));
                all.extend(row(r));
                if r + 1 < rows.len() {
                    all.extend(between(2));
                }
            }
            // The last one asks for more than there is, two others have nothing to draw.
            ranges.last_mut().unwrap().1 = u32::MAX;
            ranges.extend([(all.len() as u32, 5), (0, 0)]);
            parts.push((usize::MAX, all, Some(ranges)));
        }
        let mut entities = Vec::new();
        for (r, data, ranges) in parts {
            let instances = app
                .resources
                .expect_mut::<InstanceBuffers>()
                .insert(InstanceBuffer::from_vec(data, crate::BufferUsage::Static));
            let mesh = |r: usize| InstancedMesh {
                mesh: meshes[r % meshes.len()],
                material: Material::unlit(Vec4::ONE),
                instances,
            };
            match ranges {
                None => entities.push(app.world.spawn((mesh(r),))),
                Some(ranges) => entities.extend(
                    ranges
                        .into_iter()
                        .enumerate()
                        .map(|(r, (first, count))| app.world.spawn((mesh(r), InstanceRange { first, count }))),
                ),
            }
        }
        let pictures: Vec<_> = paths
            .iter()
            .map(|&path| {
                set_path(&mut app, path);
                let picture = crate::render_to_image(&mut app).expect("capture");
                assert_eq!(app.resources.expect::<Renderer>().gpu_error_count(), 0, "{path:?}");
                (picture, app.resources.expect::<RenderStats>().clone())
            })
            .collect();
        for e in entities {
            app.world.despawn(e).unwrap();
        }
        pictures
    };
    let (own, shared) = (draw(true), draw(false));
    let all: usize = rows.iter().sum();
    for (i, path) in paths.iter().enumerate() {
        let ((a, a_stats), (b, b_stats)) = (&own[i], &shared[i]);
        for (what, picture) in [("own buffers", a), ("ranges", b)] {
            let d = differing_px(&own[0].0, picture);
            assert_eq!(d, 0, "{path:?}: {what} differ in {d} px");
        }
        assert_eq!(
            (a_stats.instances, b_stats.instances),
            (all as u64, all as u64),
            "{path:?}"
        );
        if path.gpu_culling() {
            let compact = u32::from(*path == DrawPath::GpuMultiDrawCount);
            assert_eq!(
                a_stats.compute_dispatches,
                2 * rows.len() as u32 + 1 + compact,
                "{path:?}"
            );
            assert_eq!(b_stats.compute_dispatches, 2 + 1 + compact, "{path:?}");
        } else {
            assert_eq!(
                (a_stats.culled, b_stats.culled),
                (block as u64, block as u64),
                "{path:?}"
            );
        }
    }
    let count = |rgb: [u8; 3]| {
        let is = |p: &[u8]| p.iter().zip(rgb).all(|(a, b)| a.abs_diff(b) <= 2);
        own[0].0.pixels.chunks(4).filter(|p| is(p)).count()
    };
    for (r, &n) in rows.iter().enumerate() {
        for last in [false, true] {
            let seen = count(color(r, last));
            assert_eq!(seen >= 6, n > 1 || !last, "row {r}, last {last}: {seen} px");
        }
    }
    assert_eq!(count([255, 0, 0]), 0, "what lies between the rows is not drawn");
}
