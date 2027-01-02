//! Arena growth, custom instance layouts, shader lifetimes and ECS reuse.

use super::*;

/// Instances with an snorm16 translation: not decodable by the GPU culler
/// (`CullSource::None`), so GPU paths draw them with direct draws too.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct SnormInstance {
    translation: [i16; 4],
}
impl InstanceData for SnormInstance {
    const LAYOUT: &'static crate::InstanceLayout = &crate::InstanceLayout {
        name: "SnormInstance",
        stride: 8,
        attributes: &[crate::InstanceAttribute::new(
            crate::InstanceSemantic::Translation,
            wgpu::VertexFormat::Snorm16x4,
            0,
        )],
    };
}

fn snorm(v: f32) -> i16 {
    (v * i16::MAX as f32).round() as i16
}

/// Several meshes (so most draws have `base_vertex > 0`) through every source kind: ECS
/// batches, a cullable explicit buffer and an uncullable one (direct even on GPU paths).
fn many_mesh_scene(app: &mut space3d_core::App) {
    use crate::{Camera3d, InstanceBuffer, InstanceTransform, InstancedMesh, Mesh3d};
    use space3d_core::{MeshData, Transform};
    let (cube, sphere, plane, small) = {
        let a = app.resources.expect_mut::<RenderAssets>();
        (
            a.add_mesh(MeshData::cube(0.8)),
            a.add_mesh(MeshData::sphere(0.5, 16, 8)),
            a.add_mesh(MeshData::plane(1.0)),
            a.add_mesh(MeshData::cube(0.3)),
        )
    };
    let colors = [
        Vec4::new(1.0, 0.0, 0.0, 1.0),
        Vec4::new(0.0, 1.0, 0.0, 1.0),
        Vec4::new(1.0, 1.0, 0.0, 1.0),
        Vec4::new(1.0, 0.0, 1.0, 1.0),
    ];
    for (i, (mesh, color)) in [cube, sphere, plane, small].into_iter().zip(colors).enumerate() {
        app.world.spawn((
            Transform::from_xyz(i as f32 * 1.2 - 1.8, 1.0, 0.0).with_rotation(glam::Quat::from_rotation_x(0.6)),
            Mesh3d(mesh),
            Material::unlit(color),
        ));
    }
    let data = (0..4)
        .map(|i| {
            InstanceTransform::from_trs(
                Vec3::new(i as f32 - 1.5, -0.2, 0.0),
                glam::Quat::IDENTITY,
                Vec3::splat(0.6),
            )
        })
        .collect();
    let instances = app
        .resources
        .expect_mut::<InstanceBuffers>()
        .insert(InstanceBuffer::from_vec(data, crate::BufferUsage::Static));
    app.world.spawn((InstancedMesh {
        mesh: sphere,
        material: Material::unlit(Vec4::new(0.0, 1.0, 1.0, 1.0)),
        instances,
    },));
    let data = (0..4)
        .map(|i| SnormInstance {
            translation: [snorm(i as f32 * 0.5 - 0.75), snorm(-0.9), 0, 0],
        })
        .collect();
    let instances = app
        .resources
        .expect_mut::<InstanceBuffers>()
        .insert(InstanceBuffer::from_vec(data, crate::BufferUsage::Static));
    app.world.spawn((InstancedMesh {
        mesh: small,
        material: Material::unlit(Vec4::new(1.0, 1.0, 1.0, 1.0)),
        instances,
    },));
    app.world.spawn((
        Transform::from_xyz(0.0, 0.0, 5.0),
        Camera3d::default().with_clear_color(Vec4::new(0.0, 0.0, 1.0, 1.0)),
    ));
}

/// Regression: direct draws passed each mesh's arena offset as `base_vertex`. WebGL2 and
/// GLES < 3.2 lack `DownlevelFlags::BASE_VERTEX`; wgpu does not reject it there and its GL
/// backend calls a missing entry point (a panic on the web; on ANGLE ES 3.0 every mesh but
/// the first vanished). Without the flag, direct draws now bind the arena from the mesh's
/// first vertex and pass 0, and the image is unchanged. Also run on the best GPU path,
/// whose uncullable sources are drawn directly between indirect draws. (On a device
/// without the flag — e.g. `WGPU_BACKEND=gl` on ANGLE — only the emulated path runs.)
#[test]
fn direct_draws_without_base_vertex_bind_the_arena_at_the_mesh() {
    let Some(mut app) = headless_app(96, 64) else { return };
    many_mesh_scene(&mut app);
    let caps = app.resources.expect::<Renderer>().capabilities().clone();
    let mut reference = None;
    for path in [DrawPath::CpuDirect, caps.best_draw_path] {
        set_path(&mut app, path);
        let native = caps.base_vertex.then(|| {
            let image = crate::render_to_image(&mut app).expect("capture");
            let used = app.resources.expect::<Renderer>().frame.max_direct_base_vertex;
            assert!(used > 0, "{path:?}: the scene draws meshes at base_vertex > 0");
            image
        });

        app.resources.expect_mut::<Renderer>().caps.base_vertex = false;
        let emulated = crate::render_to_image(&mut app).expect("capture");
        let r = app.resources.expect_mut::<Renderer>();
        r.caps.base_vertex = caps.base_vertex;
        assert_eq!(r.frame.max_direct_base_vertex, 0, "{path:?}: direct draws use base 0");
        assert_eq!(r.gpu_error_count(), 0);
        if let Some(native) = &native {
            let d = differing_px(native, &emulated);
            assert_eq!(d, 0, "{path:?}: emulated base_vertex differs in {d} px");
        }
        let reference = reference.get_or_insert(emulated.clone());
        let d = differing_px(reference, &emulated);
        assert_eq!(d, 0, "{path:?} differs from CpuDirect in {d} px");
    }
    // Every mesh is visible: red cube, green sphere, yellow plane, magenta small cube,
    // cyan explicit spheres, white snorm-placed cubes.
    let img = reference.expect("rendered");
    for color in [
        [255, 0, 0],
        [0, 255, 0],
        [255, 255, 0],
        [255, 0, 255],
        [0, 255, 255],
        [255, 255, 255],
    ] {
        let n = img.pixels.chunks(4).filter(|p| p[..3] == color).count();
        assert!(n > 10, "color {color:?} covers {n} px");
    }
}

#[test]
fn direct_vertex_base_rebinds_only_without_base_vertex() {
    assert_eq!(direct_vertex_base(24, true, true), (0, 24));
    assert_eq!(direct_vertex_base(24, true, false), (24, 0));
    assert_eq!(direct_vertex_base(0, true, false), (0, 0));
    // Indirect args carry their own base; slot 0 must start at vertex 0 for them.
    assert_eq!(direct_vertex_base(24, false, false), (0, 24));
}

/// Meshes uploaded before an arena growth, meshes whose placement straddles the old
/// capacity (written through the staging ring after the GPU copy), and in-place /
/// resizing `update_mesh` all render exactly like a fresh single-upload app — with and
/// without `BASE_VERTEX`, on CpuDirect and the best GPU path.
#[test]
fn arena_growth_and_mesh_updates_render_like_fresh_uploads() {
    use crate::{Camera3d, Mesh3d, RenderStats};
    use space3d_core::{MeshData, Transform};
    let Some(probe) = headless_app(8, 8) else { return };
    let caps = probe.resources.expect::<Renderer>().capabilities().clone();
    drop(probe);
    let setup = |path: DrawPath, base_vertex: bool| {
        let mut app = headless_app(128, 64).expect("adapter");
        set_path(&mut app, path);
        app.resources.expect_mut::<Renderer>().caps.base_vertex = base_vertex;
        app.world.spawn((
            Transform::from_xyz(0.0, 0.0, 6.0),
            Camera3d::default().with_clear_color(Vec4::new(0.0, 0.0, 1.0, 1.0)),
        ));
        app
    };
    let white = Material::unlit(Vec4::ONE);
    let red = Material::unlit(Vec4::new(1.0, 0.0, 0.0, 1.0));
    // Five coincident instances keep each batch above the direct-draw
    // cutoff so the arena growth test still exercises indirect arguments.
    const COPIES: usize = 5;
    let fresh = |path, base_vertex, a: Option<MeshData>, b: Option<MeshData>| {
        let mut app = setup(path, base_vertex);
        for (mesh, x, m) in [(a, -2.0, &white), (b, 2.0, &red)] {
            if let Some(mesh) = mesh {
                let h = app.resources.expect_mut::<RenderAssets>().add_mesh(mesh);
                for _ in 0..COPIES {
                    app.world
                        .spawn((Transform::from_xyz(x, 0.0, 0.0), Mesh3d(h), m.clone()));
                }
            }
        }
        crate::render_to_image(&mut app).expect("capture")
    };
    let native = caps.base_vertex;
    let runs = [
        (DrawPath::CpuDirect, false),
        (DrawPath::CpuDirect, true),
        (caps.best_draw_path, true),
    ];
    // Native base_vertex only where the device has it.
    for (path, base_vertex) in runs.into_iter().filter(|(_, b)| native || !b) {
        let ctx = format!("{path:?}, base_vertex {base_vertex}");
        let mut app = setup(path, base_vertex);
        let a = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(1.0));
        for _ in 0..COPIES {
            app.world
                .spawn((Transform::from_xyz(-2.0, 0.0, 0.0), Mesh3d(a), white.clone()));
        }
        let img = crate::render_to_image(&mut app).expect("capture");
        assert_eq!(
            differing_px(&img, &fresh(path, base_vertex, Some(MeshData::cube(1.0)), None)),
            0,
            "{ctx}"
        );

        // 8385 vertices: the arena grows and B is placed at base 24, straddling the old
        // 4096-vertex capacity.
        let big = || MeshData::sphere(1.0, 128, 64);
        let b = app.resources.expect_mut::<RenderAssets>().add_mesh(big());
        for _ in 0..COPIES {
            app.world
                .spawn((Transform::from_xyz(2.0, 0.0, 0.0), Mesh3d(b), red.clone()));
        }
        let img = crate::render_to_image(&mut app).expect("capture");
        let stats = app.resources.expect::<RenderStats>();
        assert!(stats.buffer_reallocations > 0, "{ctx}: arena grew");
        assert!(
            !path.gpu_culling() || stats.indirect_draw_calls > 0,
            "{ctx}: drawn from culling args"
        );
        let reference = fresh(path, base_vertex, Some(MeshData::cube(1.0)), Some(big()));
        assert_eq!(differing_px(&img, &reference), 0, "{ctx}: after growth");

        // Many more meshes: another growth, placed entirely in the fresh region.
        for i in 0..300 {
            app.resources
                .expect_mut::<RenderAssets>()
                .add_mesh(MeshData::sphere(0.3, 8 + i % 20, 6 + i % 10));
        }
        let img = crate::render_to_image(&mut app).expect("capture");
        assert_eq!(differing_px(&img, &reference), 0, "{ctx}: unrelated growth");

        // Same vertex/index counts: updated in place.
        assert!(
            app.resources
                .expect_mut::<RenderAssets>()
                .update_mesh(a, MeshData::cube(1.6))
        );
        let img = crate::render_to_image(&mut app).expect("capture");
        let reference = fresh(path, base_vertex, Some(MeshData::cube(1.6)), Some(big()));
        assert_eq!(differing_px(&img, &reference), 0, "{ctx}: in-place update");

        // Different size: freed and placed again; then large enough to grow the arena.
        for mesh in [MeshData::sphere(0.5, 16, 8), MeshData::sphere(0.5, 256, 128)] {
            assert!(app.resources.expect_mut::<RenderAssets>().update_mesh(a, mesh.clone()));
            let img = crate::render_to_image(&mut app).expect("capture");
            let reference = fresh(path, base_vertex, Some(mesh), Some(big()));
            assert_eq!(differing_px(&img, &reference), 0, "{ctx}: resizing update");
        }
        assert_eq!(app.resources.expect::<Renderer>().gpu_error_count(), 0);
    }
}

/// Regression: every frame re-sorted all ECS items (96-byte elements, O(n log n)) even when
/// nothing changed — ~55 ms per frame for a static 1M-entity scene with interleaved
/// meshes/materials. The order now depends only on the key sequence and is reused while
/// that is unchanged; moving entities never reorders.
/// Updating a custom shader drops the pipelines of its old version; removing it drops all
/// of its cached state (checked every 256 frames), so an editor that creates and removes
/// shaders does not accumulate pipelines.
#[test]
fn removed_custom_shaders_release_their_pipelines() {
    use crate::{Camera3d, CustomShader, Mesh3d};
    use space3d_core::{MeshData, Transform};
    let Some(mut app) = headless_app(16, 16) else { return };
    let shader = "fn fragment_hook(in: VsOut, c: vec4<f32>) -> vec4<f32> { return c.bgra; }";
    let (mesh, h) = {
        let a = app.resources.expect_mut::<RenderAssets>();
        (
            a.add_mesh(MeshData::cube(1.0)),
            a.add_shader(CustomShader::new("a", shader)),
        )
    };
    app.world
        .spawn((Transform::default(), Mesh3d(mesh), Material::default().with_shader(h)));
    app.world
        .spawn((Transform::from_xyz(0.0, 0.0, 3.0), Camera3d::default()));
    let counts = |app: &space3d_core::App| app.resources.expect::<Renderer>().pipelines.custom_counts();
    app.step_ticks(1);
    assert_eq!(counts(&app), (1, 1));
    let v2 = format!("{shader}\nfn my_unused() {{}}");
    app.resources
        .expect_mut::<RenderAssets>()
        .update_shader(h, CustomShader::new("a", v2));
    app.step_ticks(1);
    assert_eq!(counts(&app), (1, 1), "the old version's pipeline is dropped");
    app.resources.expect_mut::<RenderAssets>().remove_shader(h);
    app.step_ticks(256);
    assert_eq!(counts(&app), (0, 0));
}

/// Regression: on browser WebGPU the error scope around a custom-shader pipeline answers
/// asynchronously and the answer was dropped, so an invalid pipeline stayed cached and
/// every frame drawing with it was lost. Pending answers are now polled each frame and an
/// invalid pipeline is replaced by the built-in one (reported through `shader_error`).
/// Native backends answer at once, so the pending answer is injected here.
#[test]
fn custom_pipelines_rejected_asynchronously_fall_back() {
    use crate::{Camera3d, CustomShader, Mesh3d};
    use space3d_core::{MeshData, Transform};
    let Some(mut app) = headless_app(16, 16) else { return };
    let green = "fn fragment_hook(in: VsOut, c: vec4<f32>) -> vec4<f32> { return vec4<f32>(0.0, 1.0, 0.0, 1.0); }";
    let (mesh, h) = {
        let a = app.resources.expect_mut::<RenderAssets>();
        (
            a.add_mesh(MeshData::cube(1.0)),
            a.add_shader(CustomShader::new("green", green)),
        )
    };
    app.world.spawn((
        Transform::default(),
        Mesh3d(mesh),
        Material::unlit(Vec4::new(1.0, 0.0, 0.0, 1.0)).with_shader(h),
    ));
    app.world
        .spawn((Transform::from_xyz(0.0, 0.0, 3.0), Camera3d::default()));
    let center = |app: &mut space3d_core::App| crate::render_to_image(app).expect("capture").get(8, 8);
    assert_eq!(center(&mut app), [0, 255, 0, 255], "custom shader");

    // Every frame until the (injected) answer arrives draws with the custom pipeline; the
    // first frame after it draws with the built-in one.
    let answer = |app: &mut space3d_core::App, error: Option<&str>| {
        let p = &mut app.resources.expect_mut::<Renderer>().pipelines;
        for key in p.custom_keys() {
            p.defer_validation(key, error.map(str::to_owned));
        }
        for _ in 0..1000 {
            let img = crate::render_to_image(app).expect("capture");
            if app.resources.expect::<Renderer>().pipelines.pending_count() == 0 {
                return img.get(8, 8);
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("the injected answer never resolved");
    };
    assert_eq!(answer(&mut app, None), [0, 255, 0, 255], "valid: kept");
    assert_eq!(app.resources.expect::<Renderer>().shader_error(h), None);
    assert_eq!(answer(&mut app, Some("injected: invalid pipeline")), [255, 0, 0, 255]);
    let r = app.resources.expect::<Renderer>();
    assert_eq!(r.shader_error(h), Some("injected: invalid pipeline"));
    assert_eq!(r.pipelines.custom_keys().len(), 1, "the key maps to the fallback");
    assert_eq!(center(&mut app), [255, 0, 0, 255], "stays on the built-in shader");

    // Answers for a version replaced meanwhile are dropped with it.
    let p = &mut app.resources.expect_mut::<Renderer>().pipelines;
    for key in p.custom_keys() {
        p.defer_validation(key, Some("stale".into()));
    }
    app.resources
        .expect_mut::<RenderAssets>()
        .update_shader(h, CustomShader::new("green", format!("{green}\nfn v2() {{}}")));
    assert_eq!(center(&mut app), [0, 255, 0, 255], "new version");
    let r = app.resources.expect::<Renderer>();
    assert_eq!((r.pipelines.pending_count(), r.shader_error(h)), (0, None));
}

#[test]
fn static_ecs_scenes_reuse_the_batch_order() {
    use crate::{Camera3d, Mesh3d};
    use space3d_core::{MeshData, Transform};
    let Some(mut app) = headless_app(64, 64) else { return };
    let meshes: Vec<_> = (0..3)
        .map(|k| {
            app.resources
                .expect_mut::<RenderAssets>()
                .add_mesh(MeshData::cube(0.1 + 0.05 * k as f32))
        })
        .collect();
    let materials: Vec<_> = (0..4).map(|k| Material::srgb(0.2 * k as f32, 0.6, 0.3)).collect();
    let mut entities = Vec::new();
    for i in 0..600 {
        let p = Vec3::new((i % 30) as f32 * 0.3 - 4.5, (i / 30) as f32 * 0.3 - 3.0, 0.0);
        entities.push(app.world.spawn((
            Transform::from_xyz(p.x, p.y, p.z),
            Mesh3d(meshes[i % 3]),
            materials[(i / 3) % 4].clone(),
        )));
    }
    app.world
        .spawn((Transform::from_xyz(0.0, 0.0, 10.0), Camera3d::default()));
    let reorders = |app: &space3d_core::App| app.resources.expect::<Renderer>().frame.scene.ecs_reorders;
    app.step_ticks(1);
    assert_eq!(reorders(&app), 1);
    assert_eq!(app.resources.expect::<crate::RenderStats>().batches, 12);
    let misses = app.resources.expect::<Renderer>().frame.scene.materials.misses;
    for frame in 0..4 {
        for (k, &e) in entities.iter().enumerate().step_by(7) {
            app.world.get::<&mut Transform>(e).unwrap().translation.z = (frame + k) as f32 * 0.01;
        }
        app.step_ticks(1);
    }
    assert_eq!(reorders(&app), 1, "moving entities keeps the batch order");
    assert_eq!(
        app.resources.expect::<Renderer>().frame.scene.materials.misses,
        misses,
        "4 materials interleaved: every intern hits the cache"
    );
    // Changing one entity's material reorders once, and the result renders like a
    // freshly built scene.
    *app.world.get::<&mut Material>(entities[5]).unwrap() = materials[0].clone();
    let img = crate::render_to_image(&mut app).expect("capture");
    assert_eq!(reorders(&app), 2);
    crate::render_to_image(&mut app).expect("capture");
    assert_eq!(reorders(&app), 2);

    let Some(mut fresh) = headless_app(64, 64) else { return };
    let fresh_meshes: Vec<_> = (0..3)
        .map(|k| {
            fresh
                .resources
                .expect_mut::<RenderAssets>()
                .add_mesh(MeshData::cube(0.1 + 0.05 * k as f32))
        })
        .collect();
    for &e in &entities {
        let t = *app.world.get::<&Transform>(e).unwrap();
        let m = app.world.get::<&Mesh3d>(e).unwrap().0;
        let k = meshes.iter().position(|&x| x == m).unwrap();
        let mat = Material::clone(&app.world.get::<&Material>(e).unwrap());
        fresh.world.spawn((t, Mesh3d(fresh_meshes[k]), mat));
    }
    fresh
        .world
        .spawn((Transform::from_xyz(0.0, 0.0, 10.0), Camera3d::default()));
    let expected = crate::render_to_image(&mut fresh).expect("capture");
    assert_eq!(differing_px(&img, &expected), 0);
}

/// Regression: explicit-buffer bounds were recomputed every frame after a single
/// `swap_remove` — a full scan through a per-instance layout search — on every path,
/// although only CPU culling reads them. GPU paths now never compute them; the CPU path
/// recomputes only the edited block.
#[test]
fn explicit_bounds_are_computed_only_for_cpu_culling() {
    use crate::{BufferUsage, Camera3d, InstanceBuffer, InstanceCompact, InstancedMesh};
    use space3d_core::{MeshData, Transform};
    let Some(mut app) = headless_app(32, 32) else { return };
    let best = app.resources.expect::<Renderer>().capabilities().best_draw_path;
    let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(0.1));
    let n = 50_000;
    let data = (0..n)
        .map(|i| InstanceCompact::new(Vec3::new(i as f32 * 0.01, 0.0, 0.0), glam::Quat::IDENTITY, 1.0))
        .collect();
    let h = app
        .resources
        .expect_mut::<InstanceBuffers>()
        .insert(InstanceBuffer::from_vec(data, BufferUsage::Dynamic));
    app.world.spawn((InstancedMesh {
        mesh,
        material: Material::default(),
        instances: h,
    },));
    app.world
        .spawn((Transform::from_xyz(0.0, 0.0, 20.0), Camera3d::default()));
    let step = |app: &mut space3d_core::App, frame: usize| {
        let buffers = app.resources.expect_mut::<InstanceBuffers>();
        let b = buffers.get_mut::<InstanceCompact>(h).unwrap();
        let v = b.swap_remove(frame * 997 % b.len());
        b.push(v);
        app.step_ticks(1);
        assert_eq!(app.resources.expect::<crate::RenderStats>().views, 1);
        let buffers = app.resources.expect::<InstanceBuffers>();
        crate::instance::bounds_scanned(buffers, h).unwrap()
    };
    if best != DrawPath::CpuDirect {
        set_path(&mut app, best);
        for frame in 0..5 {
            assert_eq!(step(&mut app, frame), 0, "{best:?} frame {frame}");
        }
    }
    set_path(&mut app, DrawPath::CpuDirect);
    assert_eq!(step(&mut app, 5), n, "first CPU-culled frame computes every block");
    for frame in 6..10 {
        assert!(
            step(&mut app, frame) <= 2 * crate::instance::CULL_BLOCK,
            "frame {frame}"
        );
    }
}

#[test]
fn instance_sphere_kinds() {
    let mesh = Sphere {
        center: Vec3::ZERO,
        radius: 1.0,
    };
    let c = InstanceCompact::new(Vec3::new(1.0, 2.0, 3.0), glam::Quat::IDENTITY, 2.0);
    let s = instance_sphere(&mesh, InstanceCompact::LAYOUT.cull_source(), bytemuck::bytes_of(&c)).unwrap();
    assert_eq!(s.center, Vec3::new(1.0, 2.0, 3.0));
    assert_eq!(s.radius, 2.0);
}
