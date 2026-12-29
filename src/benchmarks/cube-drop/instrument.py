"""Add timing probes to an expendable Space3D v0.3.0 source export only."""
from pathlib import Path
import sys

def change(folder, find, replacement):
    f = Path(sys.argv[1]) / 'src/crates' / ('space3d-' + folder) / 'src/lib.rs'
    old = f.read_text(encoding='utf8')
    if old.count(find) != 1:
        raise RuntimeError(f'Expected an unmodified v0.3.0 export at {f}')
    f.write_text(old.replace(find, replacement), encoding='utf8')

# Give the fresh world the reference acceleration before its first step.
change('dotnet-host', 'ctx.resources.insert(Physics::default());',
       'ctx.resources.insert(Physics::new(space3d::glam::Vec3::new(0.0, -10.0, 0.0)));')
change('physics', 'app.add_system_named(Stage::FixedUpdate, "physics::step", physics_step);', r'''
        let mut times = Vec::with_capacity(320);
        app.add_system_named(Stage::FixedUpdate, "physics::step", move |ctx| {
            let start = std::time::Instant::now();
            physics_step(ctx);
            let elapsed = start.elapsed().as_secs_f64() * 1000.0;
            times.push(elapsed);
            if times.len() == 300 {
                let sim = ctx.resources.expect::<Physics>();
                let awake = sim.raw().bodies.iter()
                    .filter(|(_, body)| body.is_dynamic() && !body.is_sleeping()).count();
                let mut out = String::from("step,ms,bodies,awake_at_end\n");
                for (i, ms) in times.iter().enumerate() {
                    out.push_str(&format!("{},{ms:.6},{},{awake}\n", i+1, sim.body_count()));
                }
                std::fs::write("physics.csv", out).unwrap();
            }
        });
''')
change('dotnet-window', 'app.add_plugin(BridgePlugin::new(rules));', r'''
    app.add_plugin(BridgePlugin::new(rules));
    app.insert_resource(space3d::render::FrameSettings::default().with_gpu_timing(true));
    let mut measurements = std::collections::BTreeMap::new();
    app.add_system_named(Stage::Last, "drop::gpu", move |ctx| {
        let renderer = ctx.resources.expect::<Renderer>();
        let t = renderer.gpu_timings();
        if let Some(frame) = t.frame.filter(|f| (31..=300).contains(f)) {
            measurements.insert(frame, (t.total_ms, t.scope_ms("scene"), t.scope_ms("shadow")));
        }
        if ctx.time().frame == 315 {
            let info = format!("{renderer:?}, gpu errors: {}", renderer.gpu_error_count());
            std::fs::write("adapter.txt", info).unwrap();
            let mut out = String::from("frame,pass_sum_ms,scene_ms,shadow_ms\n");
            for (f, (all, scene, shadow)) in &measurements {
                out.push_str(&format!("{f},{all:.6},{scene:.6},{shadow:.6}\n"));
            }
            std::fs::write("gpu.csv", out).unwrap();
        }
    });
''')
