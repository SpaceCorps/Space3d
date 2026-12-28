//! Many live fleets split their instances by material. Every buffer gets its own
//! frustum job, even when the jobs share a dispatch.
use super::*;

fn fleet(app: &mut App, groups: usize) {
    let mesh = app
        .resources
        .expect_mut::<RenderAssets>()
        .add_mesh(MeshData::cube(0.13));
    for g in 0..groups {
        let mut buf = InstanceBuffer::with_capacity(32, BufferUsage::Stream);
        for i in 0..32 {
            let at = Vec3::new(
                (i as f32 - 15.0) * 0.21,
                (g as f32 - 20.0) * 0.17,
                if i % 4 == 0 { 14.0 } else { 0.0 },
            );
            buf.push(InstanceCompact::new(at, Quat::IDENTITY, 1.0));
        }
        let instances = app.resources.expect_mut::<InstanceBuffers>().insert(buf);
        app.world.spawn((InstancedMesh {
            mesh,
            instances,
            material: Material::unlit(Vec4::new(0.2 + g as f32 * 0.01, 0.7, 0.2, 1.0)),
        },));
    }
    spawn_camera(app, 9.0);
}

#[test]
#[ignore = "manual CPU timing on an idle GPU host"]
fn stream_dispatch_cpu() {
    for groups in [16, 44] {
        let Some(mut app) = headless_app(192, 160) else { return };
        fleet(&mut app, groups);
        let path = best_path(&app);
        if !path.gpu_culling() {
            return;
        }
        set_path(&mut app, path);
        render_to_image(&mut app).expect("capture");
        let mut times = Vec::new();
        for frame in 0..350 {
            app.resources
                .expect::<Renderer>()
                .device()
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
            let start = std::time::Instant::now();
            app.run_stage(Stage::Render);
            if frame >= 50 {
                times.push(start.elapsed().as_secs_f64() * 1e6);
            }
        }
        times.sort_by(f64::total_cmp);
        let s = stats(&app);
        assert_eq!(s.instance_bytes_uploaded, groups as u64 * 32 * 32);
        assert_eq!(app.resources.expect::<Renderer>().gpu_error_count(), 0);
        eprintln!(
            "{path:?} {groups} groups {} dispatches {} draws median {:.2} us p95 {:.2} us p99 {:.2} us",
            s.compute_dispatches, s.draw_calls, times[150], times[285], times[297]
        );
    }
}

#[test]
fn streamed_draws_share_culling_and_match_direct_pixels() {
    let Some(mut app) = headless_app(192, 160) else { return };
    fleet(&mut app, 44);
    let best = best_path(&app);
    set_path(&mut app, DrawPath::CpuDirect);
    let reference = render_to_image(&mut app).expect("direct");
    assert!(
        reference
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[1] > 128 && p[1] > p[0])
    );
    for path in paths_up_to(best).into_iter().skip(1) {
        set_path(&mut app, path);
        let image = render_to_image(&mut app).expect("GPU");
        let s = stats(&app);
        assert!(reference.pixels == image.pixels, "{path:?}");
        assert_eq!(s.draw_calls, 44);
        assert_eq!(s.compute_dispatches, 3 + u32::from(path == DrawPath::GpuMultiDrawCount));
        assert_eq!(s.instance_bytes_uploaded, 44 * 32 * 32);
        assert_eq!(app.resources.expect::<Renderer>().gpu_error_count(), 0);
    }
}
