//! GPU timing gates for sky baking and the forward pass.

use super::*;

/// What [`ibl_bake_times`] measured for one sky: GPU times (`ibl.bake` scope) in ms, and the
/// steps (`RenderStats::ibl_bake_passes`) of each cubemap's upload and bake.
struct IblTimes {
    /// Upload + bake of the first cubemap (cold: the renderer's first of its kind).
    cold: f32,
    /// Median upload + bake of the cubemaps.
    median: f32,
    steps: Vec<(u32, u32)>,
    caps: GraphicsCaps,
}

/// The GPU time (`ibl.bake` scope) of uploading 5 cubemaps made by `make` (each uploaded in one
/// frame, its environment baked in the next) at 1080p headless, the first on a fresh renderer.
/// `loaded`: [`GpuLoad`] runs before every frame (the timed passes never overlap it), so the
/// GPU clocks as it does under a game's frames. `None` without an adapter or `TIMESTAMP_QUERY`.
fn ibl_bake_times(label: &str, no_compute: bool, loaded: bool, make: &dyn Fn(u8) -> CubemapSource) -> Option<IblTimes> {
    let mut app = headless_app(1920, 1080)?;
    if !app.resources.expect::<Renderer>().graphics_caps().timestamps {
        eprintln!("skipping: no TIMESTAMP_QUERY");
        return None;
    }
    app.insert_resource(FrameSettings {
        gpu_timing: true,
        downlevel: DownlevelOverride {
            no_compute,
            ..Default::default()
        },
        ..FrameSettings::default()
    });
    let sphere = app
        .resources
        .expect_mut::<RenderAssets>()
        .add_mesh(MeshData::sphere(1.0, 64, 32));
    app.world
        .spawn((Transform::IDENTITY, Mesh3d(sphere), Material::default()));
    let camera = app
        .world
        .spawn((Transform::from_xyz(0.0, 0.0, 3.0), Camera3d::default()));
    // (A device without compute shaders runs unloaded.)
    let compute = app.resources.expect::<Renderer>().graphics_caps().compute;
    let load = (loaded && compute).then(|| GpuLoad::new(app.resources.expect::<Renderer>(), 4.0));
    let frame = |app: &mut App| {
        if let Some(load) = &load {
            load.run(app.resources.expect::<Renderer>());
        }
        space3d_core::transform::propagate_transforms(&mut app.world);
        app.run_stage(Stage::Render);
        let _ = app
            .resources
            .expect::<Renderer>()
            .device()
            .poll(wgpu::PollType::wait_indefinitely());
        app.resources.expect::<RenderStats>().frame
    };
    // The `ibl.bake` time of frame `f` (timings arrive a few frames late).
    let timed = |app: &mut App, f: u64| {
        for _ in 0..10 {
            frame(app);
            let t = app.resources.expect::<GpuTimings>();
            if t.frame == Some(f) {
                return t.scope_ms("ibl.bake");
            }
        }
        panic!("no timings for frame {f}");
    };
    for _ in 0..60 {
        frame(&mut app);
    }
    let path = match (no_compute, loaded) {
        (false, true) => "default path",
        (false, false) => "default path, unloaded GPU",
        (true, _) => "fragment path",
    };
    let (mut totals, mut steps) = (Vec::new(), Vec::new());
    for k in 0..5u8 {
        let cube = add_cubemap(&mut app, make(k));
        let f = frame(&mut app);
        let upload_steps = app.resources.expect::<RenderStats>().ibl_bake_passes;
        let upload = timed(&mut app, f);
        app.world.insert_one(camera, EnvironmentLight::new(cube)).unwrap();
        let f = frame(&mut app);
        let bake_steps = app.resources.expect::<RenderStats>().ibl_bake_passes;
        let bake = timed(&mut app, f);
        assert_eq!(
            app.resources.expect::<Renderer>().environment_state(cube),
            EnvironmentState::Ready
        );
        eprintln!(
            "{label}, {path}, cubemap {k}: upload {upload:.3} ms ({upload_steps} steps), bake {bake:.3} ms ({bake_steps} steps)"
        );
        totals.push(upload + bake);
        steps.push((upload_steps, bake_steps));
        app.world.remove_one::<EnvironmentLight>(camera).unwrap();
        app.resources.expect_mut::<RenderAssets>().remove_cubemap(cube);
    }
    assert_eq!(gpu_errors(&app), 0);
    let cold = totals[0];
    totals.sort_by(f32::total_cmp);
    let median = totals[totals.len() / 2];
    eprintln!("{label}, {path}: upload + bake {cold:.3} ms cold, {median:.3} ms median");
    let caps = app.resources.expect::<Renderer>().graphics_caps().clone();
    Some(IblTimes {
        cold,
        median,
        steps,
        caps,
    })
}

/// A compute load of about `ms` of GPU time (calibrated by wall time), run to completion
/// before each frame of [`ibl_bake_times`]: without it the gate's near-empty frames leave an
/// Apple GPU at a low clock, where the same upload and bake take 2–5 times longer, depending
/// on its power state from run to run.
struct GpuLoad {
    pipeline: wgpu::ComputePipeline,
    bind: wgpu::BindGroup,
    groups: u32,
}

impl GpuLoad {
    fn new(r: &Renderer, ms: f32) -> Self {
        let device = r.device();
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gpu load"),
            source: wgpu::ShaderSource::Wgsl(
                "@group(0) @binding(0) var<storage, read_write> out: array<f32>;
                 @compute @workgroup_size(64)
                 fn main(@builtin(global_invocation_id) id: vec3<u32>) {
                     var x = f32(id.x % 4096u) * 1e-4;
                     for (var i = 0u; i < 2048u; i++) { x = fract(sin(x) * 43758.5453 + 0.1); }
                     out[id.x % 65536u] = x;
                 }"
                .into(),
            ),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("gpu load"),
            layout: None,
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gpu load"),
            size: 65536 * 4,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gpu load"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            }],
        });
        let mut load = Self {
            pipeline,
            bind,
            groups: 256,
        };
        for _ in 0..8 {
            let t = std::time::Instant::now();
            for _ in 0..4 {
                load.run(r);
            }
            let each = t.elapsed().as_secs_f32() * 1e3 / 4.0;
            load.groups = ((load.groups as f32 * ms / each.max(0.01)) as u32).clamp(1, 65535);
        }
        load
    }

    fn run(&self, r: &Renderer) {
        let mut encoder = r.device().create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind, &[]);
            pass.dispatch_workgroups(self.groups, 1, 1);
        }
        r.queue().submit([encoder.finish()]);
        let _ = r.device().poll(wgpu::PollType::wait_indefinitely());
    }
}

/// The gate's skies.
#[derive(Clone, Copy, Debug, PartialEq)]
enum GateSky {
    LdrFaces,
    HdrFaces,
    HdrPanorama,
}

impl GateSky {
    fn label(self) -> &'static str {
        match self {
            Self::LdrFaces => "LDR faces",
            Self::HdrFaces => "HDR faces",
            Self::HdrPanorama => "HDR panorama",
        }
    }

    /// The sky's `k`th cubemap.
    fn make(self, k: u8) -> CubemapSource {
        match self {
            Self::LdrFaces => ldr_gate_faces(k),
            Self::HdrFaces => hdr_gate_faces(k),
            Self::HdrPanorama => hdr_gate_panorama(k),
        }
    }
}

/// The upload and bake steps of a gate sky on the default path: one compute dispatch per mip
/// where compute shaders exist, a render pass per face and mip elsewhere. 1024² faces: 10 mips
/// below mip 0, after a conversion unless the cube keeps the source's format (LDR faces; HDR
/// faces where `GraphicsCaps::hdr_sky_format` is `Rgba16Float`); the panorama renders its
/// second mip first (a render pass) and is converted into the cube. The bake: 6 specular mips
/// (256²) and the irradiance cube.
fn gate_steps(sky: GateSky, caps: &GraphicsCaps) -> (u32, u32) {
    use wgpu::TextureFormat as F;
    let per_mip = if caps.compute { 1 } else { 6 };
    let upload = match sky {
        GateSky::LdrFaces => per_mip * 10,
        GateSky::HdrFaces => per_mip * (10 + u32::from(caps.hdr_sky_format() != Some(F::Rgba16Float))),
        GateSky::HdrPanorama => u32::from(caps.hdr_format == Some(F::Rgba16Float)) + per_mip * 11,
    };
    (upload, per_mip * 7)
}

/// 1024² LDR faces (an sRGB XOR pattern, varied by `k`).
fn ldr_gate_faces(k: u8) -> CubemapSource {
    let faces = std::array::from_fn(|i| {
        let mut img = ImageData::new(1024, 1024);
        for y in 0..1024 {
            for x in 0..1024 {
                let v = ((x ^ y) as u8).wrapping_add(k.wrapping_mul(40).wrapping_add(i as u8 * 20));
                img.set(x, y, [v, v / 2, 255 - v, 255]);
            }
        }
        img
    });
    CubemapSource::from_faces(faces).unwrap()
}

/// Linear HDR radiance of the gate's HDR skies at texel `(x, y)` of a layer (values up to 40, a
/// sun-like hot spot, varied by `k`).
fn hdr_gate_texel(x: u32, y: u32, layer: u32, k: u8) -> [f32; 4] {
    let v = ((x ^ y) & 255) as f32 / 255.0;
    let hot = if (x / 64 + y / 64 + layer + k as u32).is_multiple_of(29) {
        40.0
    } else {
        0.0
    };
    [v * 2.0 + hot, v * 0.5 + 0.1 * k as f32, 1.5 - v + hot * 0.8, 1.0]
}

/// 1024² linear HDR faces in `Rgba16Float` (the showcase's sky format).
fn hdr_gate_faces(k: u8) -> CubemapSource {
    let size = 1024u32;
    let mut data = Vec::with_capacity((size * size * 6 * 8) as usize);
    for layer in 0..6 {
        for y in 0..size {
            for x in 0..size {
                for c in hdr_gate_texel(x, y, layer, k) {
                    data.extend_from_slice(&f32_to_f16(c).to_le_bytes());
                }
            }
        }
    }
    CubemapSource::Faces(TextureSource {
        width: size,
        height: size,
        layers: 6,
        format: wgpu::TextureFormat::Rgba16Float,
        mip_level_count: 1,
        data,
        generate_mipmaps: true,
        sampler: Default::default(),
    })
}

/// A 4096 × 2048 linear HDR panorama (1024² faces; the stories' nebula sky size).
fn hdr_gate_panorama(k: u8) -> CubemapSource {
    let (w, h) = (4096u32, 2048u32);
    let pixels = (0..w * h).map(|i| hdr_gate_texel(i % w, i / w, 0, k)).collect();
    CubemapSource::from_equirect_hdr(&HdrImageData::new(w, h, pixels))
}

/// Perf gate "IBL bake" (graphics spec §4.4: one-time, ≤ 3 ms on T1; design-materials §9: a
/// 1024² cubemap → 256² specular + 32² irradiance): the GPU time (`ibl.bake` scope) of the
/// cubemap's upload (its conversion and mip chain) plus its environment bake, 1080p headless,
/// each cubemap uploaded in one frame and baked in the next, on a loaded GPU ([`GpuLoad`]).
/// Three skies: 1024² LDR faces, 1024² HDR faces (`Rgba16Float`, the showcase's sky: a compact
/// `Rg11b10Ufloat` radiance cube where that renders) and a 4096 × 2048 HDR panorama (the
/// stories' nebula). For each, on the default path (compute dispatches where available):
/// * the steps of every upload and bake are [`gate_steps`] (deterministic: a sky rendered a
///   pass per face and mip where compute exists, as at the M2 review's round 1, fails here);
/// * the first cubemap's upload + bake (cold: what a game pays once) and the median of 5 are
///   ≤ 3 ms (M2 final review: the median alone missed round 1's cold 7–9 ms).
///
/// The same on an unloaded GPU (idle clocks: 2–5 times longer, varying from run to run) and
/// the fragment path (WebGL2's, forced with `no_compute`) are printed for the record. Needs
/// `TIMESTAMP_QUERY`; run alone:
/// `cargo test -p space3d-render --release --test it -- --ignored --nocapture ibl_bake_gate`.
#[test]
#[ignore = "perf gate: run alone with --ignored"]
fn ibl_bake_gate() {
    let scale = std::env::var("SPACE3D_PERF_BUDGET_SCALE")
        .ok()
        .and_then(|s| s.parse::<f32>().ok())
        .unwrap_or(1.0);
    let mut failed = Vec::new();
    for sky in [GateSky::LdrFaces, GateSky::HdrFaces, GateSky::HdrPanorama] {
        let (label, make) = (sky.label(), &|k| sky.make(k));
        let Some(t) = ibl_bake_times(label, false, true, make) else {
            return;
        };
        ibl_bake_times(label, false, false, make);
        ibl_bake_times(label, true, true, make);
        let expected = gate_steps(sky, &t.caps);
        if let Some((k, steps)) = t.steps.iter().enumerate().find(|(_, s)| **s != expected) {
            failed.push(format!(
                "{label}: (upload, bake) steps {steps:?} for cubemap {k}, expected {expected:?}"
            ));
        }
        for (what, ms) in [("cold", t.cold), ("median", t.median)] {
            if ms > 3.0 * scale {
                failed.push(format!(
                    "{label}: upload + bake {ms:.3} ms {what}, over {:.1} ms",
                    3.0 * scale
                ));
            }
        }
    }
    assert!(failed.is_empty(), "IBL bake gate: {}", failed.join("; "));
}

/// Perf gate "forward full-screen lit pixels, all maps + IBL + PCF9, vs today's shader ≤ +0.20
/// ms" (graphics spec §4.4): the `scene` pass of a 1080p view filled by one plane, lit by a sun
/// and 4 point lights, with a legacy material (Classic, no maps, no environment, no shadow) vs
/// every map at 1024² (base color, normal, ORM, emissive), Standard shading, image-based
/// lighting and the sun's 2048² shadow with the 9-tap filter (its depth pass is timed apart, as
/// `shadow`). Frames alternate between the two; the gate is the median of 120 paired differences
/// of adjacent frames.
/// Needs `TIMESTAMP_QUERY`; run alone:
/// `cargo test -p space3d-render --release --test it -- --ignored --nocapture forward_full_screen_gate`.
#[test]
#[ignore = "perf gate: run alone with --ignored"]
fn forward_full_screen_gate() {
    let Some(mut app) = headless_app(1920, 1080) else {
        return;
    };
    if !app.resources.expect::<Renderer>().graphics_caps().timestamps {
        eprintln!("skipping: no TIMESTAMP_QUERY");
        return;
    }
    app.insert_resource(FrameSettings::default().with_gpu_timing(true));
    let noise = |seed: u32| {
        let mut img = ImageData::new(1024, 1024);
        for y in 0..1024u32 {
            for x in 0..1024u32 {
                let h = (x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663) ^ seed).wrapping_mul(2_654_435_761);
                let v = (h >> 24) as u8;
                img.set(x, y, [v, v.wrapping_add(90), 255 - v, 255]);
            }
        }
        img
    };
    let a = app.resources.expect_mut::<RenderAssets>();
    let plane = a.add_mesh(MeshData::plane(1.0));
    let base = a.add_image(noise(1));
    let normal = a.add_image_linear(noise(2));
    let orm = a.add_image_linear(noise(3));
    let emissive = a.add_image(noise(4));
    let env = a.add_cubemap(CubemapSource::from_faces(solid_faces(256)).unwrap());
    let legacy = Material::srgb(0.7, 0.7, 0.7).with_metallic_roughness(0.5, 0.5);
    let mapped = legacy
        .clone()
        .with_texture(base)
        .with_normal_map(normal, 1.0)
        .with_orm_map(orm)
        .with_emissive_map(emissive, Vec3::splat(0.5));
    let quad = app.world.spawn((
        Transform::IDENTITY
            .with_rotation(Quat::from_rotation_x(std::f32::consts::FRAC_PI_2))
            .with_scale(Vec3::new(4.0, 1.0, 2.0)),
        Mesh3d(plane),
        legacy.clone(),
    ));
    let camera = app.world.spawn((
        Transform::from_xyz(0.0, 0.0, 5.0),
        Camera3d::default().with_projection(Projection::Orthographic {
            height: 1.5,
            near: 0.1,
            far: 100.0,
        }),
    ));
    let sun = app.world.spawn((
        Transform::from_xyz(0.0, 0.0, 0.0).looking_at(Vec3::new(-0.3, -1.0, -0.6), Vec3::Y),
        DirectionalLight {
            color: Vec3::ONE,
            intensity: 2.0,
        },
    ));
    for i in 0..4 {
        app.world.spawn((
            Transform::from_xyz(-1.5 + i as f32, 0.3, 1.0),
            PointLight {
                color: Vec3::ONE,
                intensity: 3.0,
                range: 6.0,
            },
        ));
    }
    let set = |app: &mut App, full: bool| {
        *app.world.get::<&mut Material>(quad).unwrap() = if full { mapped.clone() } else { legacy.clone() };
        app.resources.expect_mut::<LightingSettings>().shading = if full {
            ShadingModel::Standard
        } else {
            ShadingModel::Classic
        };
        if full {
            app.world.insert_one(camera, EnvironmentLight::new(env)).unwrap();
            app.world.insert_one(sun, DirectionalShadow::new()).unwrap();
        } else {
            let _ = app.world.remove_one::<EnvironmentLight>(camera);
            let _ = app.world.remove_one::<DirectionalShadow>(sun);
        }
    };
    let frame = |app: &mut App| {
        space3d_core::transform::propagate_transforms(&mut app.world);
        app.run_stage(Stage::Render);
        let _ = app
            .resources
            .expect::<Renderer>()
            .device()
            .poll(wgpu::PollType::wait_indefinitely());
        app.resources.expect::<RenderStats>().frame
    };
    // Warm up both variants (pipelines, the bake, the textures).
    for i in 0..40 {
        set(&mut app, i % 2 == 0);
        frame(&mut app);
    }
    // Frame index → variant; timings arrive a few frames late.
    let mut variant = std::collections::HashMap::new();
    let mut timed: Vec<(u64, bool, f32)> = Vec::new();
    let mut i = 0;
    while timed.len() < 240 {
        let full = i % 2 == 0;
        set(&mut app, full);
        variant.insert(frame(&mut app), full);
        let t = app.resources.expect::<GpuTimings>();
        if let Some(f) = t.frame
            && let Some(full) = variant.remove(&f)
        {
            timed.push((f, full, t.scope_ms("scene")));
        }
        i += 1;
        assert!(i < 2000, "timings do not arrive");
    }
    let median = |mut v: Vec<f32>| {
        v.sort_by(f32::total_cmp);
        v[v.len() / 2]
    };
    // Paired differences of adjacent frames (the GPU's clocks drift slower than a frame).
    let mut diffs = Vec::new();
    for w in timed.windows(2) {
        let (a, b) = (w[0], w[1]);
        if b.0 == a.0 + 1 && a.1 != b.1 {
            let (full, legacy) = if a.1 { (a.2, b.2) } else { (b.2, a.2) };
            diffs.push(full - legacy);
        }
    }
    let l = median(timed.iter().filter(|t| !t.1).map(|t| t.2).collect());
    let f = median(timed.iter().filter(|t| t.1).map(|t| t.2).collect());
    let d = median(diffs);
    eprintln!(
        "scene pass, 1080p full screen: legacy {l:.3} ms, all maps + Standard + IBL + PCF9 {f:.3} ms; paired difference {d:+.3} ms"
    );
    let scale = std::env::var("SPACE3D_PERF_BUDGET_SCALE")
        .ok()
        .and_then(|s| s.parse::<f32>().ok())
        .unwrap_or(1.0);
    assert!(d <= 0.20 * scale, "{d:+.3} ms > +0.20 ms");
}
