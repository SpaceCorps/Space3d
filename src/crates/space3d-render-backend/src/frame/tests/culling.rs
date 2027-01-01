//! GPU culling dispatches, storage limits and draw compaction.

use super::*;

/// Regression: `cull_out` accumulates every GPU-culled source of every view but is bound as
/// one storage binding; regions past `max_storage_buffer_binding_size` (128 MiB on many
/// mobile GPUs and WebGPU) were silently dropped while the draws still counted them, and
/// the ECS source was never checked. Such sources now fall back to CPU culling.
#[test]
fn sources_past_the_storage_binding_limit_fall_back_to_cpu_culling() {
    use crate::{Camera3d, InstanceBuffer, InstanceTransform, InstancedMesh, Mesh3d};
    use space3d_core::{MeshData, Transform};
    let Some(mut app) = headless_app(96, 64) else { return };
    let best = app.resources.expect::<Renderer>().capabilities().best_draw_path;
    if best == DrawPath::CpuDirect {
        return;
    }
    let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(0.3));
    // ECS: 1000 matrices = 64000 B.
    for i in 0..1000 {
        let p = Vec3::new((i % 40) as f32 * 0.25 - 5.0, (i / 40) as f32 * 0.25 - 3.0, 0.0);
        app.world.spawn((
            Transform::from_xyz(p.x, p.y, p.z),
            Mesh3d(mesh),
            Material::srgb(0.9, 0.4, 0.1),
        ));
    }
    // Two explicit buffers of 400 × 64 B = 25600 B each.
    for (k, y) in [(0, 1.0), (1, -1.5)] {
        let data = (0..400)
            .map(|i| {
                InstanceTransform::from_trs(
                    Vec3::new((i % 40) as f32 * 0.25 + 0.5, y + (i / 40) as f32 * 0.2, -1.0),
                    glam::Quat::from_rotation_y(i as f32),
                    Vec3::ONE,
                )
            })
            .collect();
        let instances = app
            .resources
            .expect_mut::<InstanceBuffers>()
            .insert(InstanceBuffer::from_vec(data, crate::BufferUsage::Static));
        app.world.spawn((InstancedMesh {
            mesh,
            material: Material::srgb(0.2, 0.5 + 0.3 * k as f32, 0.9),
            instances,
        },));
    }
    // Two views of the same scene (left and right half).
    for (x, order) in [(0.0, 0), (0.5, 1)] {
        app.world.spawn((
            Transform::from_xyz(0.0, 0.0, 12.0),
            Camera3d {
                viewport: Some([x, 0.0, 0.5, 1.0]),
                order,
                ..Camera3d::default().with_clear_color(glam::Vec4::new(0.0, 0.0, 1.0, 1.0))
            },
        ));
    }
    set_path(&mut app, DrawPath::CpuDirect);
    let cpu = crate::render_to_image(&mut app).expect("capture");
    // Only 32 KiB per storage binding: each explicit buffer fits on its own, the ECS
    // batch does not, and neither does the sum of all regions across the two views.
    app.resources.expect_mut::<Renderer>().frame.scene.max_storage_binding = 32 << 10;
    set_path(&mut app, best);
    let limited = crate::render_to_image(&mut app).expect("capture");
    let d = differing_px(&cpu, &limited);
    assert_eq!(d, 0, "{best:?} with a 32 KiB binding differs in {d} px");
    let f = &app.resources.expect::<Renderer>().frame;
    assert_eq!(
        f.jobs.len(),
        1,
        "only the first explicit buffer of view 1 is GPU-culled"
    );
    assert!(app.resources.expect::<crate::RenderStats>().compute_dispatches > 0);
}

/// Regression: culling ran one mark and one scatter dispatch per (view, source buffer), so
/// a scene with 120 small buffers and 13 views took 3121 dispatches (and wgpu-hal's Metal
/// backend allocates in each). The jobs of all views reading one buffer now share a
/// dispatch, each job selecting its view's frustum: 70 views (two windows of frustums) ×
/// 74 buffers take 2 × 2 × 74 + 1 dispatches (not 70 × 74 × 2).
///
/// Every one of the 70 viewports is checked against what its own camera sees — its own
/// clear color, its ECS cube, its own uniquely colored instance in a shared explicit buffer,
/// its own marker cube in a single-instance explicit buffer, and nothing else — on every
/// draw path. A view culled with another view's frustum (on the CPU or the GPU), drawn with
/// another view's matrix or wiped by a later viewport fails.
///
/// The marker buffers are what catches a wrong frustum in the CPU culling of *explicit*
/// buffers: that path culls whole blocks of `CULL_BLOCK` instances, and each shared
/// buffer's single block spans every view, so it is drawn in every view whatever frustum
/// tests it. A marker buffer's block holds only its view's cube: tested against another
/// view's frustum it is culled (the marker vanishes), and skipping the test altogether
/// changes the exact `culled` count checked on `CpuDirect`.
#[test]
fn culling_dispatches_scale_with_buffers_not_views() {
    use crate::components::srgb_to_linear;
    use crate::{Camera3d, InstanceBuffer, InstanceTransformColor, InstancedMesh, Mesh3d, RenderStats};
    use space3d_core::{ImageData, MeshData, Transform};
    const VIEWS: usize = 70;
    const ECS: usize = 300;
    const W: u32 = 140;
    const H: u32 = 100;
    let Some(mut app) = headless_app(W, H) else { return };
    let best = app.resources.expect::<Renderer>().capabilities().best_draw_path;
    if best == DrawPath::CpuDirect {
        return;
    }
    let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(1.2));
    // View v's camera looks at `center(v)` from 4 units away (its frustum spans ±2.3 units
    // there); the next view's point is 10 units away, far outside it.
    let center = |v: usize| Vec3::new((v % 10) as f32 * 10.0, (v / 10) as f32 * 10.0, 0.0);
    // Seen by no view.
    let nowhere = |i: usize| Vec3::new(-1000.0 - i as f32 * 2.0, 0.0, 0.0);
    // sRGB colors of view v: its clear color, its shared-buffer instance and its marker.
    let clear_rgb = |v: usize| [(v % 10) as u8 * 6, (v / 10) as u8 * 6, 60];
    let own_rgb = |v: usize| [40 + (v % 10) as u8 * 20, 40 + (v / 10) as u8 * 30, 200];
    let mark_rgb = |v: usize| [255, 120 + (v % 10) as u8 * 12, (v / 10) as u8 * 20];
    let linear = |c: [u8; 3]| c.map(|x| srgb_to_linear(x as f32 / 255.0));
    let linear4 = |c: [u8; 3]| Vec3::from(linear(c)).extend(1.0);
    // ECS: a white cube left of each view's point, and cubes no view sees.
    for i in 0..ECS {
        let p = if i < VIEWS {
            center(i) - Vec3::X * 0.9
        } else {
            nowhere(i)
        };
        app.world.spawn((
            Transform::from_xyz(p.x, p.y, p.z),
            Mesh3d(mesh),
            Material::unlit(Vec4::ONE),
        ));
    }
    let instanced = |app: &mut space3d_core::App, data: Vec<InstanceTransformColor>| {
        let instances = app
            .resources
            .expect_mut::<InstanceBuffers>()
            .insert(InstanceBuffer::from_vec(data, crate::BufferUsage::Static));
        app.world.spawn((InstancedMesh {
            mesh,
            material: Material::unlit(Vec4::ONE),
            instances,
        },));
    };
    // Three explicit buffers of 200 instances: view v's cube, right of its point and in its
    // own color, is instance 8 × (v / 3) of buffer v % 3 (in several culling workgroups);
    // the other instances are seen by no view.
    for k in 0..3 {
        let data = (0..200)
            .map(|i| {
                let v = i / 8 * 3 + k;
                let (p, rgb) = if i % 8 == 0 && v < VIEWS {
                    (center(v) + Vec3::X * 0.9, own_rgb(v))
                } else {
                    (nowhere(ECS + 200 * k + i), [255, 255, 255])
                };
                InstanceTransformColor::new(Mat4::from_translation(p), linear4(rgb))
            })
            .collect();
        instanced(&mut app, data);
    }
    // One single-instance buffer per view: its marker cube, above its point (clear of the
    // other two cubes).
    for v in 0..VIEWS {
        let p = center(v) + Vec3::Y * 1.25;
        instanced(
            &mut app,
            vec![InstanceTransformColor::new(
                Mat4::from_translation(p),
                linear4(mark_rgb(v)),
            )],
        );
    }
    // A 10 × 7 grid of viewports (14 × 14.3 px), each with its own clear color.
    for v in 0..VIEWS {
        let (col, row) = ((v % 10) as f32, (v / 10) as f32);
        let c = center(v);
        app.world.spawn((
            Transform::from_xyz(c.x, c.y, 4.0),
            Camera3d {
                viewport: Some([col / 10.0, row / 7.0, 0.1, 1.0 / 7.0]),
                order: v as i32,
                ..Camera3d::default().with_clear_color(linear4(clear_rgb(v)))
            },
        ));
    }
    // Inside each viewport (1 px margin), every pixel is the view's clear color, its white
    // ECS cube, its own instance or its marker, and each of the four is visible.
    let check = |img: &ImageData, path: DrawPath| {
        for v in 0..VIEWS {
            let (col, row) = ((v % 10) as u32, (v / 10) as u32);
            let cell_h = H as f32 / 7.0;
            let ys = (row as f32 * cell_h).ceil() as u32 + 1..((row + 1) as f32 * cell_h).floor() as u32 - 1;
            let expected = [clear_rgb(v), [255, 255, 255], own_rgb(v), mark_rgb(v)];
            let mut seen = [0usize; 4];
            for y in ys {
                for x in col * 14 + 1..col * 14 + 13 {
                    let p = img.get(x, y);
                    let is = |c: &[u8; 3]| p.iter().zip(c).all(|(a, b)| a.abs_diff(*b) <= 2);
                    match expected.iter().position(is) {
                        Some(i) => seen[i] += 1,
                        None => {
                            panic!("{path:?}: viewport {v} shows {p:?} at ({x}, {y}), expected one of {expected:?}")
                        }
                    }
                }
            }
            assert!(
                seen[0] >= 40 && seen[1] >= 6 && seen[2] >= 6 && seen[3] >= 6,
                "{path:?}: viewport {v}: clear color / ECS cube / own instance / marker cover {seen:?} px"
            );
        }
    };
    set_path(&mut app, DrawPath::CpuDirect);
    let cpu = crate::render_to_image(&mut app).expect("capture");
    check(&cpu, DrawPath::CpuDirect);
    // Each view sees one ECS cube and one marker buffer; the shared buffers' blocks span
    // every view and are never culled.
    let stats = app.resources.expect::<RenderStats>();
    assert_eq!(
        stats.culled,
        (VIEWS * (ECS - 1) + VIEWS * (VIEWS - 1)) as u64,
        "CPU culling of every view with its own frustum"
    );
    assert_eq!(stats.instances_drawn, (VIEWS * (1 + 3 * 200 + 1)) as u64);
    for path in paths_up_to(best).skip(1) {
        set_path(&mut app, path);
        let img = crate::render_to_image(&mut app).expect("capture");
        check(&img, path);
        let d = differing_px(&cpu, &img);
        assert_eq!(d, 0, "{path:?} differs from CpuDirect in {d} px");
        let r = app.resources.expect::<Renderer>();
        assert_eq!(r.gpu_error_count(), 0, "{path:?}");
        let buffers = 1 + 3 + VIEWS;
        assert_eq!(r.frame.jobs.len(), VIEWS * buffers, "{path:?}: every source GPU-culled");
        let compact = u32::from(path == DrawPath::GpuMultiDrawCount);
        assert_eq!(
            app.resources.expect::<RenderStats>().compute_dispatches,
            2 * 2 * buffers as u32 + 1 + compact,
            "{path:?}: mark + scatter per buffer and frustum window, one scan"
        );
    }
}

/// `compact.wgsl` (GpuMultiDrawCount) keeps the non-empty draws of each run in order. Run
/// directly so it is covered on adapters without MULTI_DRAW_INDIRECT_COUNT (e.g. Metal).
#[test]
fn draw_compaction_is_order_preserving() {
    use wgpu::util::DeviceExt;
    let Ok(r) = pollster::block_on(Renderer::new_headless(8, 8)) else {
        return;
    };
    let Some(cull) = &r.pipelines.cull else { return };
    let device = &r.device;
    // Two runs: 150 draws (every third empty) and 7 draws (all empty but one).
    let runs: [[u32; 2]; 2] = [[0, 150], [150, 7]];
    let mut args_in = Vec::new();
    for d in 0..157u32 {
        let instances = if d < 150 {
            if d % 3 == 0 { 0 } else { d }
        } else if d == 153 {
            5
        } else {
            0
        };
        args_in.extend_from_slice(&[1000 + d, instances, d, d * 2, d * 3]);
    }
    let params = GpuCompactParams {
        run_start: 0,
        run_count: 2,
        workgroups_x: 2,
        pad: 0,
    };
    use wgpu::BufferUsages as U;
    let init = |label, contents: &[u8], usage| {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents,
            usage,
        })
    };
    let params_buf = init("params", bytemuck::bytes_of(&params), U::UNIFORM);
    let runs_buf = init("runs", bytemuck::cast_slice(&runs), U::STORAGE);
    let args_buf = init("args", bytemuck::cast_slice(&args_in), U::STORAGE);
    let counts = init("counts", &[0xff; 8], U::STORAGE | U::COPY_SRC);
    let out = init("out", &vec![0xff; args_in.len() * 4], U::STORAGE | U::COPY_SRC);
    let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &cull.compact_bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_binding(&params_buf, 16),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: runs_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: args_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: counts.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: out.as_entire_binding(),
            },
        ],
    });
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 8 + out.size(),
        usage: U::MAP_READ | U::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&cull.compact);
        pass.set_bind_group(0, &bg, &[0]);
        pass.dispatch_workgroups(2, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&counts, 0, &readback, 0, 8);
    encoder.copy_buffer_to_buffer(&out, 0, &readback, 8, out.size());
    r.queue.submit([encoder.finish()]);
    readback.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
    let words: Vec<u32> = bytemuck::cast_slice(&readback.slice(..).get_mapped_range().expect("mapped")).to_vec();
    let (counts, out) = words.split_at(2);
    for (r, [first, n]) in runs.iter().enumerate() {
        let expected: Vec<u32> = (*first..first + n)
            .filter(|d| args_in[*d as usize * 5 + 1] != 0)
            .collect();
        assert_eq!(counts[r], expected.len() as u32, "run {r}");
        for (slot, d) in expected.iter().enumerate() {
            let o = (*first as usize + slot) * 5;
            assert_eq!(
                &out[o..o + 5],
                &args_in[*d as usize * 5..*d as usize * 5 + 5],
                "run {r} slot {slot}"
            );
        }
    }
}

/// Three distinct materials have independent visibility. Turning the camera around
/// must bring the rear cube back immediately. Compare actual GPU pixels with CpuDirect.
#[test]
fn offscreen_sources_skip_gpu_jobs_and_reenter_after_a_turn() {
    use crate::{Camera3d, Mesh3d};
    use space3d_core::{MeshData, Transform};
    let Some(mut app) = headless_app(128, 96) else { return };
    let best = app.resources.expect::<Renderer>().capabilities().best_draw_path;
    if best == DrawPath::CpuDirect {
        return;
    }
    let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(0.8));
    for (p, color) in [
        (Vec3::new(0.0, 0.0, -4.0), Vec4::new(1.0, 0.0, 0.0, 1.0)),
        (Vec3::new(0.0, 0.0, 4.0), Vec4::new(0.0, 1.0, 0.0, 1.0)),
        (Vec3::new(100.0, 0.0, -4.0), Vec4::ONE),
    ] {
        app.world
            .spawn((Transform::from_xyz(p.x, p.y, p.z), Mesh3d(mesh), Material::unlit(color)));
    }
    let camera = app.world.spawn((Transform::default(), Camera3d::default()));
    // Turning off frustum culling must also bypass the early-out.
    set_path(&mut app, best);
    app.resources.expect_mut::<RenderSettings>().frustum_culling = false;
    let uncropped = crate::render_to_image(&mut app).expect("no culling");
    assert_eq!(app.resources.expect::<Renderer>().frame.jobs.len(), 3);
    app.resources.expect_mut::<RenderSettings>().frustum_culling = true;
    let mut previous = None;
    for angle in [0.0, std::f32::consts::PI, 0.0] {
        app.world.get::<&mut Transform>(camera).unwrap().rotation = glam::Quat::from_rotation_y(angle);
        set_path(&mut app, DrawPath::CpuDirect);
        let reference = crate::render_to_image(&mut app).expect("CPU culling");
        set_path(&mut app, best);
        let actual = crate::render_to_image(&mut app).expect("GPU culling");
        assert_eq!(differing_px(&reference, &actual), 0);
        if let Some(last) = previous {
            assert!(differing_px(&last, &actual) > 0);
        }
        if angle == 0.0 {
            assert_eq!(differing_px(&uncropped, &actual), 0);
        }
        previous = Some(actual);
        let renderer = app.resources.expect::<Renderer>();
        assert_eq!(renderer.frame.draws.len(), 1);
        assert_eq!(renderer.frame.jobs.len(), usize::from(best == DrawPath::GpuIndirect));
        assert_eq!(renderer.gpu_error_count(), 0);
    }

    // A second view looking the other way still needs the rear cube.
    app.world.get::<&mut Camera3d>(camera).unwrap().viewport = Some([0.0, 0.0, 0.5, 1.0]);
    app.world.spawn((
        Transform::default().with_rotation(glam::Quat::from_rotation_y(std::f32::consts::PI)),
        Camera3d {
            viewport: Some([0.5, 0.0, 0.5, 1.0]),
            order: 1,
            ..Camera3d::default()
        },
    ));
    set_path(&mut app, DrawPath::CpuDirect);
    let reference = crate::render_to_image(&mut app).expect("CPU split screen");
    for path in paths_up_to(best).skip(1) {
        set_path(&mut app, path);
        let actual = crate::render_to_image(&mut app).expect("GPU split screen");
        assert_eq!(differing_px(&reference, &actual), 0, "{path:?}");
        let frame = &app.resources.expect::<Renderer>().frame;
        assert_eq!(frame.draws.len(), 2, "{path:?}");
        assert_eq!(
            frame.jobs.len(),
            if path == DrawPath::GpuIndirect { 2 } else { 0 },
            "{path:?}"
        );
    }
}

/// Two different strides share the tail after a matrix. Force a second
/// view to run out of cull output space, so it must draw the same packed
/// instances directly. Move the tail and switch to a dedicated buffer
/// and back while checking both halves of the picture.
#[test]
fn stream_offsets_survive_direct_fallback_and_repacking() {
    use crate::{BufferUsage, Camera3d, InstanceBuffer, InstanceTransformColor, InstancedMesh, Mesh3d};
    use space3d_core::{MeshData, Transform};
    let Some(mut app) = headless_app(192, 96) else { return };
    let best = app.resources.expect::<Renderer>().capabilities().best_draw_path;
    if !best.gpu_culling() {
        return;
    }
    let mesh = app
        .resources
        .expect_mut::<RenderAssets>()
        .add_mesh(MeshData::cube(0.55));
    let material = Material::unlit(Vec4::ONE);
    app.world
        .spawn((Transform::from_xyz(0.0, 1.0, 0.0), Mesh3d(mesh), material.clone()));
    let compact = |x| InstanceCompact::new(Vec3::new(x, 0.0, 0.0), glam::Quat::IDENTITY, 1.0);
    let color = |x| {
        InstanceTransformColor::new(
            Mat4::from_translation(Vec3::new(x, -1.0, 0.0)),
            Vec4::new(0.0, 1.0, 0.0, 1.0),
        )
    };
    let a = app
        .resources
        .expect_mut::<InstanceBuffers>()
        .insert(InstanceBuffer::from_vec(vec![compact(-1.0); 30], BufferUsage::Stream));
    let b = app
        .resources
        .expect_mut::<InstanceBuffers>()
        .insert(InstanceBuffer::from_vec(vec![color(1.0); 32], BufferUsage::Stream));
    for instances in [a, b] {
        app.world.spawn((InstancedMesh {
            mesh,
            material: material.clone(),
            instances,
        },));
    }
    for (x, order) in [(0.0, 0), (0.5, 1)] {
        app.world.spawn((
            Transform::from_xyz(0.0, 0.0, 4.0),
            Camera3d {
                viewport: Some([x, 0.0, 0.5, 1.0]),
                order,
                ..Camera3d::default()
            },
        ));
    }
    for n in [30, 600, 18, 0, 20] {
        let buffers = app.resources.expect_mut::<InstanceBuffers>();
        buffers
            .get_mut::<InstanceCompact>(a)
            .unwrap()
            .replace(vec![compact(n as f32 * 0.001 - 1.0); n]);
        buffers
            .get_mut::<InstanceTransformColor>(b)
            .unwrap()
            .replace(vec![color(1.0 - n as f32 * 0.002); 32]);
        set_path(&mut app, DrawPath::CpuDirect);
        let reference = crate::render_to_image(&mut app).expect("direct");
        app.resources.expect_mut::<Renderer>().frame.scene.max_storage_binding = 4096;
        for path in paths_up_to(best).skip(1) {
            set_path(&mut app, path);
            let image = crate::render_to_image(&mut app).expect("GPU");
            assert_eq!(differing_px(&reference, &image), 0, "{path:?}, {n} instances");
            let r = app.resources.expect::<Renderer>();
            assert_eq!(r.gpu_error_count(), 0);
            let f = &r.frame;
            let offset =
                |h: crate::InstanceBufferHandle| f.scene.explicit[h.index() as usize].as_ref().unwrap().stream_offset;
            assert_eq!(offset(a).is_some(), n > 0 && n <= 30);
            assert!(offset(b).is_some());
            assert!(f.draws.iter().any(|d| d.vb == VertexSource::Ecs
                && d.vb_offset == u64::from(offset(b).unwrap())
                && matches!(
                    d.kind,
                    DrawKind::Direct {
                        instances: 32,
                        first: 0
                    }
                )));
        }
    }
}
