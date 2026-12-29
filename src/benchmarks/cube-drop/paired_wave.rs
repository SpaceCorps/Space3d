//! Same Space3D renderer for both wave routines. Built only for this experiment.
include!("disc.inc");

type Update = unsafe extern "C" fn(*const f32, *mut f32, *mut f32, i32, f32);

fn update_rust(x: &[f32], height: &mut [f32], green: &mut [f32], t: f32) {
    for ((&x, h), g) in x.iter().zip(height).zip(green) {
        let wave = (x * 0.15 - t * 9.0).sin();
        *h = wave * 5.0;
        *g = 0.52 + wave * 0.3;
    }
}

fn phase(frame: u64) -> f32 {
    (frame % 3600) as f32 * std::f32::consts::TAU / 3600.0
}

/// # Safety
/// Caller provides a synchronous callback valid until this function returns.
/// It must read only N inputs and write N heights and N green values without
/// retaining these pointers, aliasing buffers or unwinding through Rust.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn render_wave(update: Update, use_managed: i32) {
    let mut app = App::new();
    app.add_plugin(DefaultPlugins::headless(1920, 1080).without_physics().without_ui());
    app.insert_resource(FrameSettings::default().with_gpu_timing(true));
    app.add_system(Stage::Startup, setup);
    let managed = move |x: &[f32], height: &mut [f32], green: &mut [f32], t: f32| {
        // SAFETY: all three buffers are distinct and sized N for this call.
        unsafe { update(x.as_ptr(), height.as_mut_ptr(), green.as_mut_ptr(), N as i32, t) };
    };
    let mut x = Vec::new();
    let mut h = vec![0.0; N];
    let mut g = vec![0.0; N];
    app.add_system(Stage::Update, move |ctx| {
        let t = phase(ctx.time().frame as u64);
        ctx.resources.scope::<Disc, _>(|resources, disc| {
            if x.is_empty() {
                x.extend(disc.points.iter().map(|p| p.0));
                assert_eq!(x.len(), N);
                let mut reference_h = vec![0.0; N];
                let mut reference_g = vec![0.0; N];
                let mut max_error = [0f32; 2];
                for frame in 0..3600 {
                    let t = phase(frame);
                    update_rust(&x, &mut reference_h, &mut reference_g, t);
                    managed(&x, &mut h, &mut g, t);
                    for i in 0..N {
                        let dh = (reference_h[i] - h[i]).abs();
                        let dg = (reference_g[i] - g[i]).abs();
                        assert!(dh < 0.00001 && dg < 0.00001);
                        max_error[0] = max_error[0].max(dh);
                        max_error[1] = max_error[1].max(dg);
                    }
                }
                std::fs::write(
                    "errors.csv",
                    format!("height,green\n{},{}\n", max_error[0], max_error[1]),
                )
                .unwrap();
            }
            let start = Instant::now();
            if use_managed == 1 {
                managed(&x, &mut h, &mut g, t);
            } else {
                update_rust(&x, &mut h, &mut g, t);
            }
            let elapsed = start.elapsed().as_secs_f64() * 1000.0;
            resources.insert(UpdateTime(elapsed));
            let buffer = resources
                .expect_mut::<InstanceBuffers>()
                .get_mut::<InstancePacked>(disc.handle)
                .unwrap();
            for (i, inst) in buffer.range_mut(0..N).iter_mut().enumerate() {
                let (x, z) = disc.points[i];
                let color = Vec4::new(0.11, g[i], 0.89, 1.);
                *inst = InstancePacked::new(Vec3::new(x, h[i], z), Quat::IDENTITY, 0.9, color, 0);
            }
        });
        for (transform, _) in ctx.world.query_mut::<(&mut Transform, &Camera3d)>() {
            *transform = Transform::from_xyz(140.0 * t.sin(), 142.0, 140.0 * t.cos()).looking_at(Vec3::ZERO, Vec3::Y);
        }
    });
    let mut rows = Vec::with_capacity(10800);
    let mut previous = Instant::now();
    let mut last_gpu = None;
    let mut frames = 0;
    app.add_system(Stage::Last, move |ctx| {
        frames += 1;
        let now = Instant::now();
        let delta = now.duration_since(previous).as_secs_f64() * 1000.0;
        previous = now;
        let renderer = ctx.resources.expect::<Renderer>();
        let timing = renderer.gpu_timings();
        let gpu = timing.frame.filter(|&f| last_gpu != Some(f));
        if let Some(f) = gpu {
            last_gpu = Some(f);
        }
        if frames > 3600 && frames <= 14400 {
            rows.push((
                frames,
                ctx.resources.expect::<UpdateTime>().0,
                delta,
                gpu,
                timing.total_ms,
            ));
        }
        if frames == 14400 {
            let stats = ctx.resources.expect::<RenderStats>();
            assert_eq!(stats.instances, 20000);
            assert_eq!(stats.triangles, 240000);
            assert_eq!(renderer.gpu_error_count(), 0);
            let mut out = std::io::BufWriter::new(std::fs::File::create("frames.csv").unwrap());
            writeln!(out, "frame,update_ms,interval_ms,gpu_frame,pass_sum_ms").unwrap();
            for (frame, update, dt, gpu, total) in &rows {
                if let Some(id) = gpu {
                    writeln!(out, "{frame},{update:.6},{dt:.6},{id},{total:.6}").unwrap();
                } else {
                    writeln!(out, "{frame},{update:.6},{dt:.6},,").unwrap();
                }
            }
            std::fs::write(
                "adapter.txt",
                format!(
                    "{renderer:?} errors=0 instances={} draws={} triangles={}",
                    stats.instances, stats.draw_calls, stats.triangles
                ),
            )
            .unwrap();
            ctx.send(AppExit);
        }
    });
    app.run();
}

struct UpdateTime(f64);
