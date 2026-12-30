//! Asset upload budgets, texture reuse, LOD residency and prewarming.

use super::*;

/// The texture pool hands out free textures of an equal description, creates only what it
/// lacks and evicts textures unused for 3 frames.
#[test]
fn texture_pool_reuses_and_evicts() {
    let Some(app) = headless_app(4, 4) else { return };
    let r = app.resources.expect::<Renderer>();
    let mut pool = TexturePool::default();
    let desc = PoolDesc {
        size: (32, 16),
        format: wgpu::TextureFormat::Rgba8Unorm,
        mips: 3,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
    };
    pool.begin_frame(1);
    let a = pool.acquire(&r.device, desc);
    let b = pool.acquire(&r.device, desc);
    assert_ne!(a, b, "in use: a second texture");
    assert_eq!(pool.get(a).mips.len(), 3);
    assert_eq!(pool.take_created(), 2);
    pool.release_all();
    pool.begin_frame(2);
    let again = pool.acquire(&r.device, desc);
    assert_eq!((again, pool.get(again).generation), (a, 1), "request order, reused");
    assert_eq!(pool.take_created(), 0, "steady state creates nothing");
    pool.release_all();
    pool.begin_frame(5);
    pool.evict();
    let fresh = pool.acquire(&r.device, desc);
    assert_eq!(pool.get(fresh).generation, 3, "evicted after 3 unused frames");
    assert_eq!(r.gpu_error_count(), 0);
}

/// The scene of the upload-budget tests: a cube that is drawn already, textured red, and five
/// more cubes with three blue textures between them, queued after it. Returns the first cube's
/// mesh and texture with its pixels, and the queued meshes and textures in their order.
#[allow(clippy::type_complexity)]
fn upload_queue_scene(
    app: &mut space3d_core::App,
) -> (
    (MeshHandle, crate::TextureHandle, usize),
    Vec<MeshHandle>,
    Vec<crate::TextureHandle>,
) {
    use crate::{Camera3d, Mesh3d};
    use space3d_core::{ImageData, MeshData, Transform};
    app.world.spawn((
        Transform::from_xyz(0.0, 0.0, 8.0),
        Camera3d::default().with_clear_color(Vec4::new(0.0, 0.0, 0.0, 1.0)),
    ));
    let assets = app.resources.expect_mut::<RenderAssets>();
    let first = assets.add_mesh(MeshData::cube(0.6));
    let red = assets.add_image(ImageData::filled(16, 16, [255, 0, 0, 255]));
    app.world.spawn((
        Transform::from_xyz(-4.0, 0.0, 0.0),
        Mesh3d(first),
        Material::unlit(Vec4::ONE).with_texture(red),
    ));
    let img = crate::render_to_image(app).expect("capture");
    let drawn = count_px(&img, [255, 0, 0]);
    assert!(drawn > 20, "the first cube is drawn: {drawn} px");
    let assets = app.resources.expect_mut::<RenderAssets>();
    let meshes: Vec<_> = (0..5).map(|_| assets.add_mesh(MeshData::cube(0.6))).collect();
    let textures: Vec<_> = (0..3)
        .map(|_| assets.add_image(ImageData::filled(16, 16, [0, 0, 255, 255])))
        .collect();
    for (i, mesh) in meshes.iter().enumerate() {
        app.world.spawn((
            Transform::from_xyz(-2.0 + i as f32, 0.0, 0.0),
            Mesh3d(*mesh),
            Material::unlit(Vec4::ONE).with_texture(textures[i % 3]),
        ));
    }
    ((first, red, drawn), meshes, textures)
}

/// Under a budget the queued textures and then the queued meshes upload over several frames,
/// the first queued first, and the picture is whole in every one of them: what was drawn stays
/// drawn (a texture being replaced with its previous contents), a cube appears once its mesh is
/// there, with its texture from its first frame (no mesh is uploaded while a texture waits), and
/// no pixel shows anything else.
#[test]
fn a_budgeted_queue_drains_in_order_and_what_is_drawn_stays_drawn() {
    use crate::{RenderStats, UploadBudget};
    use space3d_core::ImageData;
    let Some(mut app) = headless_app(192, 64) else { return };
    let ((_, red, drawn), meshes, textures) = upload_queue_scene(&mut app);
    // The red texture is replaced last of all: it waits behind the new ones.
    let assets = app.resources.expect_mut::<RenderAssets>();
    assert!(assets.update_image(red, ImageData::filled(16, 16, [0, 255, 0, 255])));
    // A cube is 24 vertices of 36 bytes and 36 indices: 1008 bytes; a texture 1024. Two cubes
    // fit a frame; a texture and a cube do not, and neither do two textures.
    let (cube, texture) = (1008u64, 1024u64);
    let mesh_queue = assets.pending_meshes.as_ptr();
    let texture_queue = assets.pending_textures.as_ptr();
    app.insert_resource(UploadBudget {
        bytes: Some(2 * cube),
        headless: true,
    });
    // Meshes and textures (the replaced one included) uploaded after each frame.
    let frames: [(u32, u32); 7] = [(0, 1), (0, 2), (0, 3), (0, 4), (2, 4), (4, 4), (5, 4)];
    let mut before = (0, 0);
    for (frame, (done_meshes, done_textures)) in frames.into_iter().enumerate() {
        let img = crate::render_to_image(&mut app).expect("capture");
        let stats = app.resources.expect::<RenderStats>().clone();
        let assets = app.resources.expect::<RenderAssets>();
        let left = (5 - done_meshes) as u64 * cube + (4 - done_textures) as u64 * texture;
        assert_eq!(assets.pending_meshes.as_ptr(), mesh_queue, "frame {frame}");
        assert_eq!(assets.pending_textures.as_ptr(), texture_queue, "frame {frame}");
        assert_eq!(
            (stats.pending_meshes, stats.pending_textures, stats.pending_upload_bytes),
            (5 - done_meshes, 4 - done_textures, left),
            "frame {frame}"
        );
        assert_eq!(assets.pending_upload_bytes(), left, "frame {frame}");
        assert_eq!(
            (stats.meshes_uploaded, stats.textures_uploaded),
            (done_meshes - before.0, done_textures - before.1),
            "frame {frame}"
        );
        before = (done_meshes, done_textures);
        // In the order they were queued: the first ones are there, the rest are not.
        for (i, m) in meshes.iter().enumerate() {
            assert_eq!(
                assets.is_mesh_uploaded(*m),
                i < done_meshes as usize,
                "frame {frame}, mesh {i}"
            );
        }
        for (i, t) in textures.iter().chain([&red]).enumerate() {
            assert_eq!(
                assets.is_texture_uploaded(*t),
                i < done_textures as usize,
                "frame {frame}, texture {i}"
            );
        }
        // The first cube is drawn in every frame: red until its new texture is there, green
        // from then on, and never anything between.
        let (reds, greens) = (count_px(&img, [255, 0, 0]), count_px(&img, [0, 255, 0]));
        let expected = if done_textures == 4 { (0, drawn) } else { (drawn, 0) };
        assert_eq!((reds, greens), expected, "frame {frame}");
        // A cube whose mesh is uploaded is drawn from that frame on.
        assert_eq!(stats.instances, 1 + done_meshes as u64, "frame {frame}");
        // Each of them is blue from its first frame, never white (the colour without the
        // texture): the textures were all there before the first of the meshes, and no texel
        // of a texture that is not wholly uploaded is ever sampled.
        let (whites, blues) = (count_px(&img, [255, 255, 255]), count_px(&img, [0, 0, 255]));
        assert_eq!(
            (whites, blues > 0),
            (0, done_meshes > 0),
            "frame {frame}: {whites} white, {blues} blue"
        );
        let black = count_px(&img, [0, 0, 0]);
        assert_eq!(
            black + reds + greens + whites + blues,
            192 * 64,
            "frame {frame}: a pixel of another colour"
        );
    }
    assert!(!app.resources.expect::<RenderAssets>().has_pending());
    assert_eq!(app.resources.expect::<Renderer>().gpu_error_count(), 0);
}

/// Without a budget everything queued uploads in the next frame, as it always did; and a
/// budget that does not ask for headless renderers leaves a headless one alone, so a capture
/// shows the whole scene.
#[test]
fn without_a_budget_everything_uploads_in_one_frame() {
    use crate::{RenderStats, UploadBudget};
    for budget in [None, Some(UploadBudget::per_frame(1))] {
        let Some(mut app) = headless_app(192, 64) else { return };
        assert_eq!(*app.resources.expect::<UploadBudget>(), UploadBudget::default());
        if let Some(budget) = budget {
            app.insert_resource(budget);
        }
        let ((_, _, drawn), meshes, textures) = upload_queue_scene(&mut app);
        let img = crate::render_to_image(&mut app).expect("capture");
        let stats = app.resources.expect::<RenderStats>();
        assert_eq!((stats.meshes_uploaded, stats.textures_uploaded), (5, 3), "{budget:?}");
        assert_eq!(
            (stats.pending_meshes, stats.pending_textures, stats.pending_upload_bytes),
            (0, 0, 0),
            "{budget:?}"
        );
        let assets = app.resources.expect::<RenderAssets>();
        assert!(meshes.iter().all(|m| assets.is_mesh_uploaded(*m)));
        assert!(textures.iter().all(|t| assets.is_texture_uploaded(*t)));
        assert_eq!(assets.pending_upload_bytes(), 0);
        assert_eq!(count_px(&img, [255, 0, 0]), drawn);
        assert!(count_px(&img, [0, 0, 255]) > 3 * drawn && count_px(&img, [255, 255, 255]) == 0);
    }
}

/// What must not wait does not: an update of a mesh that is being drawn shows in the next
/// frame, and a render target is created in the next frame, however much is queued before them.
/// An explicit flush then uploads all the rest at once.
#[test]
fn mesh_updates_and_render_targets_do_not_wait_behind_the_queue() {
    use crate::{RenderStats, UploadBudget};
    use space3d_core::{ImageData, MeshData};
    let Some(mut app) = headless_app(192, 64) else { return };
    let ((first, _, drawn), meshes, textures) = upload_queue_scene(&mut app);
    app.insert_resource(UploadBudget {
        bytes: Some(1),
        headless: true,
    });
    let assets = app.resources.expect_mut::<RenderAssets>();
    // Queued last of all: twice the cube, and a render target.
    assert!(assets.update_mesh(first, MeshData::cube(1.2)));
    let target = assets.add_render_target(32, 32);
    assert!(!assets.is_mesh_uploaded(first) && !assets.is_texture_uploaded(target));
    let img = crate::render_to_image(&mut app).expect("capture");
    let stats = app.resources.expect::<RenderStats>().clone();
    let assets = app.resources.expect_mut::<RenderAssets>();
    // One new item a frame at this budget, the textures first: the first texture, and no new
    // mesh yet. The replaced mesh and the render target come on top of it.
    assert_eq!((stats.pending_meshes, stats.pending_textures), (5, 2));
    assert_eq!((stats.meshes_uploaded, stats.textures_uploaded), (1, 2));
    assert!(assets.is_mesh_uploaded(first) && assets.is_texture_uploaded(textures[0]));
    assert!(!assets.is_mesh_uploaded(meshes[0]) && !assets.is_texture_uploaded(textures[1]));
    assert!(assets.is_texture_uploaded(target));
    let grown = count_px(&img, [255, 0, 0]);
    assert!(
        grown > 3 * drawn,
        "the larger cube is drawn at once: {grown} px, {drawn} before"
    );
    // Resized, the target is created again in the next frame; replaced while it waits, a
    // texture keeps its place in the queue.
    assert!(assets.resize_render_target(target, 48, 48) && !assets.is_texture_uploaded(target));
    assert!(assets.update_image(textures[2], ImageData::filled(16, 16, [0, 0, 255, 255])));
    assert_eq!(assets.pending_textures, [textures[1], textures[2], target]);
    crate::render_to_image(&mut app).expect("capture");
    let stats = app.resources.expect::<RenderStats>().clone();
    assert_eq!((stats.pending_meshes, stats.pending_textures), (5, 1));
    let mut assets = std::mem::take(app.resources.expect_mut::<RenderAssets>());
    assert!(assets.is_texture_uploaded(target) && assets.is_texture_uploaded(textures[1]));
    assert_eq!(assets.pending_textures, [textures[2]]);
    // The explicit flush is not budgeted.
    app.resources.expect_mut::<Renderer>().upload_assets(&mut assets);
    assert_eq!(assets.pending_uploads(), (0, 0, 0));
    assert!(meshes.iter().all(|m| assets.is_mesh_uploaded(*m)));
    assert!(textures.iter().all(|t| assets.is_texture_uploaded(*t)));
    *app.resources.expect_mut::<RenderAssets>() = assets;
    assert_eq!(app.resources.expect::<Renderer>().gpu_error_count(), 0);
}

/// A level of detail that is no mesh draws nothing, on every draw path and in the shadow maps:
/// near, the part is drawn and casts, and its sibling with the merged mesh does neither; far,
/// it is the other way round. Exactly one of the two is ever in a view.
#[test]
fn a_level_without_a_mesh_draws_nothing_in_any_view() {
    use crate::{Camera3d, LodSettings, Mesh3d, MeshLod, RenderStats, ShadowMode};
    use space3d_core::{MeshData, Transform};
    let Some(probe) = headless_app(8, 8) else { return };
    let best = probe.resources.expect::<Renderer>().capabilities().best_draw_path;
    drop(probe);
    // A light 10 units above the origin looking down, covering 8 × 8 units around it.
    let light = glam::camera::rh::proj::directx::orthographic(-4.0, 4.0, -4.0, 4.0, 0.0, 20.0)
        * glam::camera::rh::view::look_at_mat4(Vec3::new(0.0, 10.0, 0.0), Vec3::ZERO, Vec3::NEG_Z);
    for path in paths_up_to(best) {
        let mut app = headless_app(64, 64).expect("adapter");
        set_path(&mut app, path);
        crate::testing::add_depth_view(app.resources.expect_mut::<Renderer>(), light, 64, Default::default());
        app.world.spawn((
            Transform::from_xyz(0.0, 0.0, 6.0),
            Camera3d::default().with_clear_color(Vec4::new(0.0, 0.0, 0.0, 1.0)),
        ));
        let assets = app.resources.expect_mut::<RenderAssets>();
        let (full, merged) = (
            assets.add_mesh(MeshData::cube(1.0)),
            assets.add_mesh(MeshData::cube(1.0)),
        );
        let casting =
            |rgb: [f32; 3]| Material::unlit(Vec4::new(rgb[0], rgb[1], rgb[2], 1.0)).with_shadows(ShadowMode::CastOnly);
        app.world.spawn((
            Transform::default(),
            Mesh3d(full),
            casting([1.0, 1.0, 1.0]),
            MeshLod::from_levels(1.0, &[Some(full), None]),
        ));
        app.world.spawn((
            Transform::default(),
            Mesh3d(MeshHandle::NONE),
            casting([1.0, 0.0, 0.0]),
            MeshLod::from_levels(1.0, &[None, Some(merged)]),
        ));
        // An entity whose mesh is no mesh is not drawn without a `MeshLod` either.
        app.world
            .spawn((Transform::default(), Mesh3d(MeshHandle::NONE), casting([0.0, 1.0, 0.0])));
        // The first frame uploads the meshes; the levels are picked from the second on.
        crate::render_to_image(&mut app).expect("capture");
        let frame = |app: &mut space3d_core::App, far: bool| {
            // Every size is under the first threshold, or none is.
            app.insert_resource(LodSettings {
                pixels: [if far { 1e9 } else { 0.0 }, 0.0, 0.0],
                ..LodSettings::default()
            });
            crate::lod::select_lods(&mut app.world, &app.resources);
            let img = crate::render_to_image(app).expect("capture");
            let ctx = format!("{path:?}, far {far}");
            let (white, red) = (count_px(&img, [255, 255, 255]), count_px(&img, [255, 0, 0]));
            assert_eq!((white > 50, red > 50), (!far, far), "{ctx}: {white} white, {red} red");
            assert_eq!((white == 0, red == 0), (far, !far), "{ctx}: {white} white, {red} red");
            assert_eq!(count_px(&img, [0, 255, 0]), 0, "{ctx}");
            let stats = app.resources.expect::<RenderStats>();
            assert_eq!((stats.depth_views, stats.shadow_casters), (1, 1), "{ctx}");
            let renderer = app.resources.expect::<Renderer>();
            assert_eq!(crate::testing::depth_view_instances(renderer, 0), 1, "{ctx}");
            assert_eq!(renderer.gpu_error_count(), 0, "{ctx}");
        };
        for far in [false, true, false, true] {
            frame(&mut app, far);
        }
    }
}

/// `Renderer::prewarm` builds the pipelines a requested material draws with after one
/// frame of the scene: the class bits on each layout, its maps' texture kinds (a texture
/// array here), the frame-wide globals (Standard shading, the shadow filter) and the caster
/// depth pipeline; spawning entities with the materials afterwards builds nothing.
#[test]
fn prewarm_builds_what_materials_draw_with() {
    use crate::assets::{RenderAssets, TextureSource};
    use crate::components::{Camera3d, DirectionalLight, Mesh3d};
    use crate::lighting::api::{DirectionalShadow, LightingSettings, ShadingModel};
    use crate::material::BlendMode;
    use space3d_core::{App, ImageData, MeshData, Transform};
    let mut app = App::new();
    app.add_plugin(crate::RenderPlugin::default());
    let Ok(r) = pollster::block_on(crate::Renderer::new_headless(32, 32)) else {
        eprintln!("skipping GPU test: no adapter available");
        return;
    };
    app.insert_resource(r);
    app.resources.expect_mut::<LightingSettings>().shading = ShadingModel::Standard;
    let a = app.resources.expect_mut::<RenderAssets>();
    let cube = a.add_mesh(MeshData::cube(1.0));
    let layers = [
        ImageData::filled(4, 4, [255; 4]),
        ImageData::filled(4, 4, [200, 90, 40, 255]),
    ];
    let skin = a.add_texture(TextureSource::from_layers(&layers).unwrap());
    let normal = a.add_image_linear(ImageData::filled(4, 4, [128, 128, 255, 255]));
    let orm = a.add_image_linear(ImageData::filled(4, 4, [255, 200, 30, 255]));
    let hull = Material::srgb(0.8, 0.8, 0.8)
        .with_texture(skin)
        .with_normal_map(normal, 1.0)
        .with_orm_map(orm);
    app.world.spawn((Transform::IDENTITY, Mesh3d(cube), hull.clone()));
    app.world.spawn((
        Transform::from_xyz(0.0, 3.0, 6.0).looking_at(glam::Vec3::ZERO, glam::Vec3::Y),
        Camera3d::default(),
    ));
    app.world.spawn((
        Transform::IDENTITY.looking_at(glam::Vec3::new(-0.3, -1.0, -0.4), glam::Vec3::Y),
        DirectionalLight::default(),
        DirectionalShadow::new(),
    ));
    crate::render_to_image(&mut app).unwrap();
    let variants = [
        Material {
            double_sided: true,
            ..hull.clone().with_alpha_mask(0.5)
        },
        hull.clone().with_blend(BlendMode::AlphaBlend),
        Material::additive(Vec4::new(1.0, 0.5, 0.1, 1.0)),
    ];
    let request = crate::renderer::PrewarmRequest {
        materials: variants.to_vec(),
        ..Default::default()
    };
    app.resources.expect_mut::<crate::Renderer>().prewarm(&request);
    let counts = app.resources.expect::<crate::Renderer>().pipelines.pipeline_counts();
    for (i, m) in variants.into_iter().enumerate() {
        app.world
            .spawn((Transform::from_xyz(i as f32 * 1.5 - 1.5, 0.0, 1.0), Mesh3d(cube), m));
    }
    crate::render_to_image(&mut app).unwrap();
    let r = app.resources.expect::<crate::Renderer>();
    assert_eq!(r.pipelines.pipeline_counts(), counts, "the frame built no pipeline");
    // Within the pipeline budget of spec §3.5 (forward ≤ 30, depth/shadow ≤ 6) with four
    // blend classes, maps, a texture array and a shadow.
    assert!(counts.0 <= 30 && counts.1 <= 6, "{counts:?}");
    assert_eq!(r.gpu_error_count(), 0);
}

/// With `PipelineBuilds::background` a frame goes on without what it has no pipeline for, and
/// says so; once the pipelines are there the picture is the one of a renderer that waited. When
/// frame-wide options change that are compiled into every pipeline, the scene stays as it was
/// until the new ones are there.
#[test]
fn frames_go_on_while_their_pipelines_compile() {
    use crate::{Camera3d, DirectionalLight, Mesh3d, PipelineBuilds, RenderStats};
    use crate::{DirectionalShadow, LightingSettings, ShadingModel};
    use space3d_core::{MeshData, Transform};
    let scene = |builds: PipelineBuilds| {
        let mut app = headless_app(64, 64)?;
        app.insert_resource(builds);
        app.insert_resource(LightingSettings {
            shading: ShadingModel::Standard,
            ..Default::default()
        });
        let cube = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(1.0));
        let camera = Camera3d::default().with_clear_color(Vec4::new(0.0, 0.0, 1.0, 1.0));
        app.world.spawn((Transform::from_xyz(0.0, 0.5, 4.0), camera));
        let sun = Transform::IDENTITY.looking_at(Vec3::new(-0.3, -1.0, -0.4), Vec3::Y);
        app.world
            .spawn((sun, DirectionalLight::default(), DirectionalShadow::new()));
        for (x, color) in [(-0.7, [0.9, 0.2, 0.1]), (0.7, [0.1, 0.8, 0.2])] {
            let material = Material {
                metallic: 0.8,
                roughness: 0.3,
                ..Material::srgb(color[0], color[1], color[2])
            };
            app.world
                .spawn((Transform::from_xyz(x, 0.0, 0.0), Mesh3d(cube), material));
        }
        Some(app)
    };
    let picture = |app: &mut space3d_core::App| crate::render_to_image(app).expect("capture");
    let stats = |app: &space3d_core::App| {
        let s = app.resources.expect::<RenderStats>();
        (s.pending_pipelines, s.draw_calls)
    };
    let shade = |app: &mut space3d_core::App, shading| {
        app.resources.expect_mut::<LightingSettings>().shading = shading;
    };

    // A headless renderer waits all the same, unless it is told not to.
    let background = PipelineBuilds::background();
    let Some(mut waits) = scene(background) else { return };
    waits.resources.expect_mut::<Renderer>().pipelines.hold_builds();
    let whole = picture(&mut waits);
    let (pending, draws) = stats(&waits);
    assert!(pending == 0 && draws > 0, "{pending} pending, {draws} draws");
    shade(&mut waits, ShadingModel::default());
    let other = picture(&mut waits);
    assert!(differing_px(&whole, &other) > 0, "the shading models differ");

    let Some(mut app) = scene(PipelineBuilds {
        headless: true,
        ..background
    }) else {
        return;
    };
    app.resources.expect_mut::<Renderer>().pipelines.hold_builds();
    let empty = picture(&mut app);
    assert_eq!(stats(&app), (2, 0), "one for the color pass, one for the shadow map");
    assert!(
        empty.pixels.chunks(4).all(|p| p == [0, 0, 255, 255]),
        "only the background"
    );
    let finish = |app: &mut space3d_core::App| {
        let r = app.resources.expect_mut::<Renderer>();
        let device = r.device.clone();
        r.pipelines.finish(&device);
    };
    finish(&mut app);
    assert_eq!(differing_px(&whole, &picture(&mut app)), 0, "now it is complete");
    assert_eq!(stats(&app).0, 0);

    app.resources.expect_mut::<Renderer>().pipelines.hold_builds();
    shade(&mut app, ShadingModel::default());
    assert_eq!(differing_px(&whole, &picture(&mut app)), 0, "drawn as before meanwhile");
    assert_eq!(stats(&app).0, 1);
    finish(&mut app);
    assert_eq!(differing_px(&other, &picture(&mut app)), 0, "and then with the new one");
    assert_eq!(app.resources.expect::<Renderer>().gpu_error_count(), 0);
}

/// What the pipelines of one renderer took to compile, the next one finds in the folder that an
/// app names, and it draws the same with it.
#[test]
fn compiled_pipelines_are_kept_between_renderers() {
    use crate::{Camera3d, Mesh3d, PipelineCacheFolder, RenderPlugin};
    use space3d_core::{MeshData, Transform};
    let folder = tempfile::tempdir().unwrap();
    let run = || {
        let mut app = space3d_core::App::new();
        app.add_plugin(RenderPlugin::headless(32, 32));
        app.insert_resource(PipelineCacheFolder(folder.path().to_owned()));
        let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(1.0));
        app.world
            .spawn((Transform::default(), Mesh3d(mesh), Material::srgb(0.2, 0.9, 0.1)));
        app.world
            .spawn((Transform::from_xyz(0.0, 0.0, 3.0), Camera3d::default()));
        let picture = crate::render_to_image(&mut app)?;
        let r = app.resources.expect::<Renderer>();
        let loaded = r.pipeline_cache.as_ref().map(|c| c.loaded());
        assert_eq!(
            loaded.is_some(),
            r.device.features().contains(wgpu::Features::PIPELINE_CACHE)
        );
        let saved = r.save_pipeline_cache().unwrap();
        assert!(saved || loaded != Some(0), "the first one has something to write");
        Some((picture, loaded, r.gpu_error_count()))
    };
    let Some((first, loaded, 0)) = run() else {
        eprintln!("skipping GPU test: no adapter available");
        return;
    };
    let Some(loaded) = loaded else {
        eprintln!("skipping GPU test: the adapter has no pipeline caches");
        return;
    };
    assert_eq!(loaded, 0, "the folder was empty");
    let (second, loaded, errors) = run().unwrap();
    assert!(loaded.unwrap() > 0 && errors == 0);
    assert_eq!(differing_px(&first, &second), 0);
}

#[test]
fn prewarm_background_keeps_first_draw_visible_and_reuses_builtins() {
    use crate::{Camera3d, Mesh3d, PrewarmRequest};
    use space3d_core::{MeshData, Transform};

    let Some(mut app) = headless_app(32, 32) else { return };
    app.world
        .spawn((Transform::from_xyz(0.0, 0.0, 4.0), Camera3d::default()));
    crate::render_to_image(&mut app).unwrap();
    let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(1.0));
    let green = Material::unlit(Vec4::new(0.0, 1.0, 0.0, 1.0));
    let request = PrewarmRequest {
        materials: vec![green.clone(), Material::additive(Vec4::ONE)],
        ..Default::default()
    };
    let renderer = app.resources.expect_mut::<Renderer>();
    let before = renderer.pipelines.pipeline_counts().0;
    renderer.prewarm_background(&request, None);
    let queued = renderer.pending_forward_pipelines();
    renderer.prewarm_background(&request, None);
    assert_eq!(renderer.pipelines.warming_count(), queued);
    if renderer.capabilities().adapter.backend != wgpu::Backend::Gl && cfg!(not(target_arch = "wasm32")) {
        assert!(queued >= 2);
        assert_eq!(renderer.pipelines.pipeline_counts().0, before);
    }
    app.world.spawn((Transform::IDENTITY, Mesh3d(mesh), green));
    let first = crate::render_to_image(&mut app).unwrap();
    assert_eq!(first.get(16, 16), [0, 255, 0, 255]);
    let renderer = app.resources.expect_mut::<Renderer>();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while renderer.pipelines.warming_count() > 0 {
        renderer.pipelines.poll_pending(&renderer.device);
        assert!(std::time::Instant::now() < until);
        std::thread::yield_now();
    }
    let counts = renderer.pipelines.pipeline_counts();
    renderer.prewarm(&request);
    assert_eq!(
        renderer.pipelines.pipeline_counts(),
        counts,
        "all requested variants already cached"
    );
    let later = crate::render_to_image(&mut app).unwrap();
    assert_eq!(first, later);
    assert_eq!(app.resources.expect::<Renderer>().gpu_error_count(), 0);
}

#[test]
fn prewarm_custom_instances_before_first_visible_batch() {
    use crate::{Camera3d, CustomShader, InstanceBuffer, InstanceTransformColor, InstancedMesh, PrewarmRequest};
    use space3d_core::{MeshData, Transform};

    let Some(mut app) = headless_app(32, 32) else { return };
    app.world
        .spawn((Transform::from_xyz(0.0, 0.0, 4.0), Camera3d::default()));
    crate::render_to_image(&mut app).unwrap();
    let assets = app.resources.expect_mut::<RenderAssets>();
    let mesh = assets.add_mesh(MeshData::cube(1.0));
    let shader = assets.add_shader(CustomShader::new(
        "green",
        "fn fragment_hook(in: VsOut, c: vec4<f32>) -> vec4<f32> { return vec4<f32>(0.0, 1.0, 0.0, 1.0); }",
    ));
    let material = Material::unlit(Vec4::ONE).with_shader(shader);
    let request = PrewarmRequest {
        materials: vec![material.clone()],
        layouts: vec![InstanceTransformColor::LAYOUT],
        ..Default::default()
    };
    let counts = app.resources.scope::<Renderer, _>(|resources, renderer| {
        let before = renderer.pipelines.pipeline_counts();
        renderer.prewarm_instances(&request, resources.expect::<RenderAssets>());
        renderer.prewarm_instances(&request, resources.expect::<RenderAssets>());
        if renderer.capabilities().adapter.backend != wgpu::Backend::Gl && cfg!(not(target_arch = "wasm32")) {
            assert_eq!(renderer.pipelines.pipeline_counts(), before);
            assert_eq!(renderer.pipelines.warming_count(), 1);
            while renderer.pipelines.warming_count() > 0 {
                renderer.pipelines.poll_pending(&renderer.device);
                std::thread::yield_now();
            }
        }
        let counts = renderer.pipelines.pipeline_counts();
        assert_eq!(counts.0, before.0 + 1, "only the requested layout");
        counts
    });
    let instances = app
        .resources
        .expect_mut::<InstanceBuffers>()
        .insert(InstanceBuffer::from_vec(
            vec![InstanceTransformColor::new(Mat4::IDENTITY, Vec4::ONE)],
            crate::BufferUsage::Static,
        ));
    app.world.spawn((InstancedMesh {
        mesh,
        material,
        instances,
    },));
    let image = crate::render_to_image(&mut app).unwrap();
    assert_eq!(image.get(16, 16), [0, 255, 0, 255]);
    let renderer = app.resources.expect::<Renderer>();
    assert_eq!(renderer.pipelines.pipeline_counts(), counts, "no compile on approach");
    assert_eq!(renderer.gpu_error_count(), 0);
    // Replace a shader twice without polling the first build. Even if the
    // earlier worker finishes later, it must never overwrite the new source.
    for color in ["0.0, 0.0, 1.0", "1.0, 0.0, 0.0"] {
        let source =
            format!("fn fragment_hook(in: VsOut, c: vec4<f32>) -> vec4<f32> {{ return vec4<f32>({color}, 1.0); }}");
        assert!(
            app.resources
                .expect_mut::<RenderAssets>()
                .update_shader(shader, CustomShader::new("edited", source))
        );
        app.resources.scope::<Renderer, _>(|resources, renderer| {
            renderer.prewarm_instances(&request, resources.expect::<RenderAssets>());
            assert!(renderer.pipelines.warming_count() <= 1);
        });
    }
    // A visible batch can arrive immediately. No missing or placeholder frame.
    assert_eq!(crate::render_to_image(&mut app).unwrap().get(16, 16), [255, 0, 0, 255]);
    assert_eq!(app.resources.expect::<Renderer>().gpu_error_count(), 0);
}
