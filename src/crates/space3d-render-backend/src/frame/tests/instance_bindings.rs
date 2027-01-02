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

// A small matrix batch can use the uploaded range directly only while all
// its instances are visible. Recheck on every frame, including after repacking.
#[test]
fn tiny_matrix_batches_preserve_ranges_and_mixed_visibility() {
    use crate::{BufferUsage, Camera3d, InstanceBuffer, InstanceRange, InstanceTransform, InstancedMesh, Mesh3d};
    use space3d_core::{MeshData, Transform};

    let Some(mut app) = headless_app(192, 128) else { return };
    let best = app.resources.expect::<Renderer>().capabilities().best_draw_path;
    let mesh = app
        .resources
        .expect_mut::<RenderAssets>()
        .add_mesh(MeshData::cube(0.45));
    let white = Material::unlit(Vec4::ONE);
    let at = |x| InstanceTransform::from_mat4(Mat4::from_translation(Vec3::new(x, -0.6, -6.0)));
    let instances = app
        .resources
        .expect_mut::<InstanceBuffers>()
        .insert(InstanceBuffer::from_vec(
            vec![at(0.0), at(-1.0), at(1.0), at(0.5)],
            BufferUsage::Stream,
        ));
    app.world.spawn((
        InstancedMesh {
            mesh,
            material: Material::unlit(Vec4::new(0.1, 0.8, 0.3, 1.0)),
            instances,
        },
        InstanceRange { first: 1, count: 2 },
    ));
    app.world.spawn((Transform::default(), Camera3d::default()));
    let mut previous_offset = None;
    for (count, x, y, expected) in [
        (2, -1.0, 1.0, Some(2)),
        (1, 200.0, 1.0, None),
        (1, 200.0, 199.0, Some(0)),
        (1, 1.4, -1.4, Some(2)),
    ] {
        for i in 0..count {
            app.world.spawn((
                Transform::from_xyz(i as f32 * 0.7 - 0.8, 0.6, -6.0),
                Mesh3d(mesh),
                white.clone(),
            ));
        }
        let buffers = app.resources.expect_mut::<InstanceBuffers>();
        let stream = buffers.get_mut::<InstanceTransform>(instances).unwrap();
        stream.set(1, at(x));
        stream.set(2, at(y));
        set_path(&mut app, DrawPath::CpuDirect);
        let reference = crate::render_to_image(&mut app).expect("direct");
        assert!(
            reference
                .pixels
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| p != &reference.pixels[..4])
        );
        for path in paths_up_to(best).filter(|p| *p >= DrawPath::GpuMultiDraw) {
            set_path(&mut app, path);
            let image = crate::render_to_image(&mut app).expect("GPU culling");
            assert!(reference.pixels == image.pixels, "{path:?} {x} {y}");
            let r = app.resources.expect::<Renderer>();
            assert_eq!(r.gpu_error_count(), 0);
            let f = &r.frame;
            let offset = f.scene.explicit[instances.index() as usize]
                .as_ref()
                .unwrap()
                .stream_offset
                .unwrap();
            if path == best {
                assert_ne!(previous_offset, Some(offset));
                previous_offset = Some(offset);
            }
            if let Some(visible) = expected {
                assert_eq!(f.draws.len(), if visible == 0 { 1 } else { 2 });
                if visible > 0 {
                    assert!(f.draws.iter().any(|d| d.vb == VertexSource::Ecs
                        && matches!(d.kind, DrawKind::Direct { first, instances: 2 } if first == offset / 64 + 1)));
                }
                if count == 2 {
                    assert!(f.jobs.is_empty());
                    assert_eq!(binding_changes(r), 1);
                }
            } else {
                assert!(f.jobs.iter().any(|(_, j)| j.count == 2));
            }
        }
    }
}
