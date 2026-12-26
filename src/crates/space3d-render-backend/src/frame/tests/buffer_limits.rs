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
