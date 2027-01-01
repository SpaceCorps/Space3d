//! Adjacent multi-draw runs that change material but share an instance stream.
use super::*;

fn grid(second_mesh_every: Option<usize>) -> Option<space3d_core::App> {
    use crate::{Camera3d, Mesh3d};
    use space3d_core::{MeshData, Transform};

    let mut app = headless_app(384, 384)?;
    let assets = app.resources.expect_mut::<RenderAssets>();
    let meshes = [0.31, 0.27].map(|size| assets.add_mesh(MeshData::cube(size)));
    for i in 0usize..256 {
        let x = (i % 16) as f32 - 7.5;
        let y = (i / 16) as f32 - 7.5;
        let color = Vec4::new((x + 8.0) / 16.0, (y + 8.0) / 16.0, 0.65, 1.0);
        // Include both isolated meshes and materials with a second mesh.
        let count = if second_mesh_every.is_some_and(|step| i.is_multiple_of(step)) {
            2
        } else {
            1
        };
        for (mesh, dx) in meshes.into_iter().zip([-0.21, 0.21]).take(count) {
            app.world.spawn((
                Transform::from_xyz(x + dx, y, -17.0),
                Mesh3d(mesh),
                Material::unlit(color),
            ));
        }
    }
    app.world.spawn((Transform::default(), Camera3d::default()));
    Some(app)
}

fn binding_changes(renderer: &Renderer) -> usize {
    let mut changes = 0;
    let mut previous = None;
    for draw in &renderer.frame.draws {
        let next = Some((draw.vb, draw.vb_offset));
        changes += usize::from(next != previous);
        previous = next;
    }
    changes
}

#[test]
fn material_changes_keep_one_instance_binding_and_the_same_pixels() {
    let Some(mut app) = grid(Some(1)) else { return };
    let best = app.resources.expect::<Renderer>().capabilities().best_draw_path;
    set_path(&mut app, DrawPath::CpuDirect);
    let reference = crate::render_to_image(&mut app).expect("direct");
    let pixels = reference.pixels.as_chunks::<4>().0;
    assert!(pixels.iter().any(|p| *p != pixels[0]));
    for path in paths_up_to(best).skip(1) {
        set_path(&mut app, path);
        let image = crate::render_to_image(&mut app).expect("GPU culling");
        assert!(reference.pixels == image.pixels, "{path:?} pixels differ");
        let renderer = app.resources.expect::<Renderer>();
        assert_eq!(renderer.gpu_error_count(), 0);
        let multi = path >= DrawPath::GpuMultiDraw;
        assert_eq!(renderer.frame.jobs.len(), 512);
        assert_eq!(renderer.frame.draws.len(), if multi { 256 } else { 512 });
        assert_eq!(binding_changes(renderer), if multi { 1 } else { 512 });
    }
}

#[test]
fn isolated_materials_share_the_ecs_buffer_and_preserve_pixels() {
    for second_mesh_every in [None, Some(2), Some(5)] {
        let Some(mut app) = grid(second_mesh_every) else { return };
        let best = app.resources.expect::<Renderer>().capabilities().best_draw_path;
        set_path(&mut app, DrawPath::CpuDirect);
        let reference = crate::render_to_image(&mut app).expect("direct");
        for path in paths_up_to(best).filter(|p| *p >= DrawPath::GpuMultiDraw) {
            set_path(&mut app, path);
            let image = crate::render_to_image(&mut app).expect("multi-draw");
            assert!(reference.pixels == image.pixels, "{path:?} {second_mesh_every:?}");
            let r = app.resources.expect::<Renderer>();
            assert_eq!(r.gpu_error_count(), 0);
            assert_eq!(r.frame.draws.len(), 256);
            match second_mesh_every {
                None => {
                    assert!(r.frame.jobs.is_empty());
                    assert_eq!(binding_changes(r), 1);
                    assert!(
                        r.frame
                            .draws
                            .iter()
                            .all(|d| d.vb == VertexSource::Ecs
                                && matches!(d.kind, DrawKind::Direct { instances: 1, .. }))
                    );
                }
                Some(2) => assert!(binding_changes(r) <= 3, "alternating runs should stay together"),
                _ => assert!(!r.frame.jobs.is_empty() && r.frame.jobs.len() < 256),
            }
        }
    }
}

#[test]
#[ignore = "GPU replay of 256 materials with one or two meshes each"]
fn material_run_cpu() {
    for step in [Some(1), None, Some(2), Some(5)] {
        measure_runs(step);
    }
}

fn measure_runs(step: Option<usize>) {
    let Some(mut app) = grid(step) else { return };
    let best = app.resources.expect::<Renderer>().capabilities().best_draw_path;
    if best < DrawPath::GpuMultiDraw {
        eprintln!("skipping: adapter lacks multi-draw");
        return;
    }
    set_path(&mut app, DrawPath::CpuDirect);
    let expected = crate::render_to_image(&mut app).expect("direct");
    for path in paths_up_to(best).filter(|p| *p >= DrawPath::GpuMultiDraw) {
        set_path(&mut app, path);
        let image = crate::render_to_image(&mut app).expect("multi-draw");
        assert!(expected.pixels == image.pixels, "{path:?} pixels differ");
        let mut renderer = app.resources.remove::<Renderer>().unwrap();
        let mut times = Vec::new();
        for n in 0..660 {
            let start = std::time::Instant::now();
            renderer.render_frame(&app.world, &mut app.resources);
            if n >= 60 {
                times.push(start.elapsed().as_nanos());
            }
        }
        assert_eq!(renderer.gpu_error_count(), 0);
        times.sort_unstable();
        eprintln!(
            "material_run {path:?} second_mesh_every={step:?} draws={} bindings={} ns={} {} {}",
            renderer.frame.draws.len(),
            binding_changes(&renderer),
            times[299],
            times[569],
            times[593]
        );
        app.insert_resource(renderer);
    }
}
