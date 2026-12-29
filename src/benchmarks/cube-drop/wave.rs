//! A reconstruction of Framedash's disc workload. See README for the differences.
use space3d::prelude::*;
use space3d::render::{FrameSettings, Renderer};
use std::io::Write;
use std::time::Instant;

const N: usize = 20_000;

struct Disc {
    points: Vec<(f32, f32)>,
    handle: InstanceBufferHandle,
}

fn setup(ctx: &mut SystemCtx) {
    let points = (0..N)
        .map(|i| {
            let r = ((i as f32 + 0.5) / N as f32).sqrt() * 85.0;
            let a = i as f32 * 2.3999631;
            (r * a.cos(), r * a.sin())
        })
        .collect();
    let item = InstancePacked::new(Vec3::ZERO, Quat::IDENTITY, 1.0, Vec4::ONE, 0);
    let handle = ctx
        .resources
        .expect_mut::<InstanceBuffers>()
        .insert(InstanceBuffer::from_vec(
            vec![item; N],
            BufferUsage::Dynamic,
        ));
    let cube = ctx
        .resources
        .expect_mut::<RenderAssets>()
        .add_mesh(MeshData::cube(1.0));
    ctx.world.spawn((InstancedMesh {
        mesh: cube,
        material: Material::default(),
        instances: handle,
    },));
    ctx.resources.insert(Disc { points, handle });
    ctx.world.spawn((
        Transform::default().looking_at(Vec3::new(-0.3, -1.0, -0.4), Vec3::Y),
        DirectionalLight {
            color: Vec3::ONE,
            intensity: 1.4,
        },
    ));
    ctx.resources.insert(AmbientLight {
        color: Vec3::ONE,
        intensity: 0.32,
    });
    ctx.world.spawn((
        Transform::default(),
        Camera3d::default()
            .with_clear_color(Vec4::new(0.008, 0.015, 0.04, 1.0))
            .with_projection(Projection::Perspective {
                fov_y: 55f32.to_radians(),
                near: 0.5,
                far: 500.0,
            }),
    ));
}

fn update(ctx: &mut SystemCtx) {
    let t = (ctx.time().frame % 3600) as f32 * std::f32::consts::TAU / 3600.0;
    ctx.resources.scope::<Disc, _>(|resources, disc| {
        let buffer = resources
            .expect_mut::<InstanceBuffers>()
            .get_mut::<InstancePacked>(disc.handle)
            .unwrap();
        for (inst, &(x, z)) in buffer.range_mut(0..N).iter_mut().zip(&disc.points) {
            let wave = (x * 0.15 - t * 9.0).sin();
            let color = Vec4::new(0.11, 0.52 + wave * 0.3, 0.89, 1.);
            *inst = InstancePacked::new(Vec3::new(x, wave * 5.0, z), Quat::IDENTITY, 0.9, color, 0);
        }
    });
    for (transform, _) in ctx.world.query_mut::<(&mut Transform, &Camera3d)>() {
        *transform = Transform::from_xyz(140.0 * t.sin(), 142.0, 140.0 * t.cos())
            .looking_at(Vec3::ZERO, Vec3::Y);
    }
}

fn main() {
    let mut app = App::new();
    app.add_plugin(
        DefaultPlugins::headless(1920, 1080)
            .without_physics()
            .without_ui(),
    );
    app.insert_resource(FrameSettings::default().with_gpu_timing(true));
    app.add_system(Stage::Startup, setup);
    app.add_system(Stage::Update, update);
    let mut rows = Vec::with_capacity(400_000);
    let mut started = None;
    let mut previous = Instant::now();
    let mut last_gpu = None;
    app.add_system(Stage::Last, move |ctx| {
        let now = Instant::now();
        let delta = now.duration_since(previous).as_secs_f64() * 1000.0;
        previous = now;
        let secs = now
            .duration_since(*started.get_or_insert(now))
            .as_secs_f64();
        let renderer = ctx.resources.expect::<Renderer>();
        let timing = renderer.gpu_timings();
        let gpu = timing.frame.filter(|&f| last_gpu != Some(f));
        if let Some(f) = gpu {
            last_gpu = Some(f);
        }
        if secs >= 15.0 && secs < 135.0 {
            rows.push((secs, delta, gpu, timing.total_ms, timing.scope_ms("scene")));
        }
        if secs >= 135.0 {
            let stats = ctx.resources.expect::<RenderStats>();
            println!(
                "{renderer:?} errors={} draws={} instances={} triangles={}",
                renderer.gpu_error_count(),
                stats.draw_calls,
                stats.instances,
                stats.triangles
            );
            let mut out = std::io::BufWriter::new(std::fs::File::create("wave.csv").unwrap());
            writeln!(out, "seconds,interval_ms,gpu_frame,pass_sum_ms,scene_ms").unwrap();
            for (s, dt, g, all, scene) in &rows {
                if let Some(id) = g {
                    writeln!(out, "{s:.6},{dt:.6},{id},{all:.6},{scene:.6}").unwrap();
                } else {
                    writeln!(out, "{s:.6},{dt:.6},,,").unwrap();
                }
            }
            ctx.send(AppExit);
        }
    });
    app.run();
}
