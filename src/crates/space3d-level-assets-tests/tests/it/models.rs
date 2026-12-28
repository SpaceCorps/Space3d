//! Models: what an entity looks like before, during and after loading.

use crate::files::{GREEN, RED, WITH_PICTURE, glb, obj};
use crate::game::{Folder, Gate, all_parts, bounds, file, game, logged, material, model, parts, settle};
use space3d_assets::{AssetServer, AssetsPlugin};
use space3d_core::glam::{Vec3, Vec4};
use space3d_core::{App, GlobalTransform, Parent, Stage, Transform};
use space3d_level::{MeshSource, RuntimeOnly, load_level, register_level_components};
use space3d_level_assets::{FileState, LevelAssets, LevelAssetsPlugin};
use space3d_render::{Material, Mesh3d, RenderAssets, Visibility};
use space3d_scene::{ComponentRegistry, WorldSnapshot};

const GRAY: Vec4 = Vec4::new(0.8, 0.8, 0.8, 1.0);

#[test]
fn a_model_shows_with_its_materials_once_it_is_there() {
    // The file is read once the frames below have shown that nothing is there before it is.
    let gate = Gate::default();
    let folder = Folder::default()
        .with("models/two.glb", glb(5.0))
        .held(gate.clone());
    let mut app = game(folder);
    let e = app
        .world
        .spawn((Transform::from_xyz(1.0, 2.0, 3.0), file("assets/models/two.glb")));
    app.step_ticks(1);
    for _ in 0..3 {
        // Frames go on, and nothing shows.
        app.step_ticks(1);
        assert_eq!((bounds(&app, e), all_parts(&app)), (None, 0));
        let files = app.resources.expect::<LevelAssets>();
        assert_eq!(files.state("assets/models/two.glb"), Some(FileState::Loading));
    }
    gate.open();
    settle(&mut app);
    let files = app.resources.expect::<LevelAssets>();
    assert_eq!(files.state("models/two.glb"), Some(FileState::Ready));
    assert_eq!(bounds(&app, e), Some((Vec3::ZERO, Vec3::new(11.0, 6.0, 0.0))));

    // One part per material, the nodes at their places.
    let assets = app.resources.expect::<RenderAssets>();
    let mut looks: Vec<(f32, Vec3, Vec3, bool)> = parts(&app, e)
        .iter()
        .map(|&part| {
            let look = material(&app, part);
            let aabb = assets.mesh_aabb(app.world.get::<&Mesh3d>(part).unwrap().0).unwrap();
            (look.base_color.x, aabb.min, aabb.max, look.base_color_texture.is_some())
        })
        .collect();
    looks.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(
        looks,
        [
            (
                WITH_PICTURE[0],
                Vec3::new(10.0, 0.0, 0.0),
                Vec3::new(11.0, 1.0, 0.0),
                true
            ),
            (RED[0], Vec3::ZERO, Vec3::new(1.0, 6.0, 0.0), false),
        ]
    );
    for part in parts(&app, e) {
        assert!(app.world.satisfies::<&RuntimeOnly>(part), "no scene holds it");
        let place = app.world.get::<&GlobalTransform>(part).unwrap().0;
        assert_eq!(
            place.w_axis.truncate(),
            Vec3::new(1.0, 2.0, 3.0),
            "in the first picture"
        );
    }
    assert!(!app.world.satisfies::<&Material>(e), "nor does the entity change");
}

#[test]
fn a_level_on_disk_shows_its_files() {
    let dir = tempfile::tempdir().unwrap();
    let assets = dir.path().join("assets");
    std::fs::create_dir_all(assets.join("models")).unwrap();
    std::fs::write(assets.join("models/house.obj"), obj(Some("house.mtl"))).unwrap();
    std::fs::write(assets.join("models/house.mtl"), GREEN).unwrap();
    std::fs::write(assets.join("wood.png"), crate::files::png(4)).unwrap();
    let mut app = App::new();
    app.insert_resource(RenderAssets::default());
    app.add_plugin(LevelAssetsPlugin::default());
    // (The order of the plugins does not matter.)
    app.add_plugin(AssetsPlugin {
        root: assets.to_string_lossy().into_owned(),
        hot_reload: false,
    });
    app.add_system(Stage::Startup, |ctx| {
        let level = r#"(entities: [
            (id: "00000000-0000-0000-0000-000000000001", components: {
                "Name": "house",
                "Transform": {"translation": [0.0, 0.0, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]},
                "MeshSource": {"File": {"path": "assets/models/house.obj"}},
            }),
            (id: "00000000-0000-0000-0000-000000000002", components: {
                "Name": "crate",
                "MeshSource": {"Cube": {"size": 1.0}},
                "TextureSource": {"path": "assets/wood.png"},
            }),
        ])"#;
        let spawned = load_level(ctx, level).unwrap();
        ctx.resources.insert(spawned);
    });
    settle(&mut app);
    let spawned = app.resources.expect::<Vec<space3d_core::hecs::Entity>>().clone();
    assert_eq!(bounds(&app, spawned[0]), Some((Vec3::ZERO, Vec3::new(2.0, 3.0, 0.0))));
    let part = parts(&app, spawned[0])[0];
    assert_eq!(material(&app, part).base_color, Vec4::new(0.0, 1.0, 0.0, 1.0));
    assert!(material(&app, spawned[1]).base_color_texture.is_some());
    assert!(
        logged("2 entities name a model").is_empty(),
        "the level has what it needs"
    );
}

#[test]
fn an_obj_without_materials_is_gray_and_takes_a_picture() {
    let folder = Folder::default()
        .with("plain.obj", obj(None))
        .with("wood.png", crate::files::png(4));
    let mut app = game(folder);
    let plain = model(&mut app, "assets/plain.obj");
    let wooden = model(&mut app, "assets/plain.obj");
    let _ = app.world.insert_one(wooden, crate::game::picture("assets/wood.png"));
    settle(&mut app);
    let look = |e| material(&app, parts(&app, e)[0]);
    assert_eq!((look(plain).base_color, look(plain).base_color_texture), (GRAY, None));
    assert!(look(wooden).base_color_texture.is_some());
}

#[test]
fn entities_that_name_the_same_file_share_it() {
    let folder = Folder::default().with("tree.glb", glb(1.0));
    let mut app = game(folder.clone());
    let a = model(&mut app, "assets/tree.glb");
    let b = model(&mut app, "tree.glb");
    settle(&mut app);
    // Also one that comes later, in its first frame.
    let c = model(&mut app, "assets/./tree.glb");
    app.step_ticks(1);
    assert_eq!(folder.reads(), ["tree.glb"]);
    let mesh = |e| *app.world.get::<&Mesh3d>(e).unwrap();
    assert!(mesh(a) == mesh(b) && mesh(b) == mesh(c));
    assert_eq!(parts(&app, c).len(), 2);
    let assets = app.resources.expect::<RenderAssets>();
    assert_eq!(assets.mesh_count(), 3, "two parts and the bounds");
    assert_eq!(all_parts(&app), 6);
}

#[test]
fn a_changed_component_shows_the_new_file() {
    let folder = Folder::default().with("low.glb", glb(1.0)).with("high.glb", glb(8.0));
    let mut app = game(folder);
    let e = app
        .world
        .spawn((Transform::IDENTITY, MeshSource::Cube { size: 1.0 }, Material::default()));
    space3d_level::resolve_mesh_sources(&mut app.world, app.resources.get_mut::<RenderAssets>());
    app.step_ticks(1);
    let cube = bounds(&app, e);
    assert_eq!(cube, Some((Vec3::splat(-0.5), Vec3::splat(0.5))));

    let _ = app.world.insert_one(e, file("assets/low.glb"));
    app.step_ticks(1);
    settle(&mut app);
    assert_eq!(bounds(&app, e).unwrap().1.y, 2.0);

    *app.world.get::<&mut MeshSource>(e).unwrap() = file("assets/high.glb");
    app.step_ticks(1);
    settle(&mut app);
    assert_eq!(bounds(&app, e).unwrap().1.y, 9.0);
    assert_eq!(all_parts(&app), 2, "those of before are gone");

    *app.world.get::<&mut MeshSource>(e).unwrap() = MeshSource::Cube { size: 1.0 };
    app.step_ticks(1);
    assert_eq!((bounds(&app, e), all_parts(&app)), (cube, 0));

    let _ = app.world.insert_one(e, file("assets/low.glb"));
    app.step_ticks(1);
    let _ = app.world.remove_one::<MeshSource>(e);
    app.step_ticks(1);
    assert_eq!((bounds(&app, e), all_parts(&app)), (None, 0));
}

#[test]
fn a_model_looks_like_its_entity_and_goes_with_it() {
    let mut app = game(Folder::default().with("tree.glb", glb(1.0)));
    let e = model(&mut app, "assets/tree.glb");
    settle(&mut app);
    let own = Material::srgb(0.1, 0.2, 0.9);
    let _ = app.world.insert(e, (own.clone(), Visibility::Hidden));
    app.step_ticks(1);
    for part in parts(&app, e) {
        assert_eq!(material(&app, part), own);
        assert_eq!(*app.world.get::<&Visibility>(part).unwrap(), Visibility::Hidden);
    }
    let _ = app.world.remove::<(Material, Visibility)>(e);
    app.step_ticks(1);
    let mut reds: Vec<f32> = parts(&app, e)
        .iter()
        .map(|&part| material(&app, part).base_color.x)
        .collect();
    reds.sort_by(f32::total_cmp);
    assert_eq!(reds, [WITH_PICTURE[0], RED[0]], "the file's again");
    assert_eq!(
        *app.world.get::<&Visibility>(parts(&app, e)[0]).unwrap(),
        Visibility::Visible
    );

    app.world.despawn(e).unwrap();
    app.step_ticks(1);
    assert_eq!((all_parts(&app), app.world.len()), (0, 0));
}

/// What the editor does: Stop puts back what was deleted, and duplicate copies the parts too.
#[test]
fn a_restored_or_copied_entity_has_its_parts_once() {
    let mut app = game(Folder::default().with("tree.glb", glb(1.0)));
    let mut registry = ComponentRegistry::default();
    register_level_components(&mut registry);
    let e = model(&mut app, "assets/tree.glb");
    settle(&mut app);
    let snapshot = WorldSnapshot::capture(&app.world, &registry);
    let before = bounds(&app, e);
    app.world.despawn(e).unwrap();
    app.step_ticks(1);
    snapshot.restore(&mut app.world, &registry);
    app.step_ticks(1);
    assert_eq!((bounds(&app, e), app.world.len()), (before, 3));
    assert_eq!(parts(&app, e).len(), 2);

    let copy = model(&mut app, "assets/tree.glb");
    for part in parts(&app, e) {
        let mesh = *app.world.get::<&Mesh3d>(part).unwrap();
        let look = material(&app, part);
        app.world.spawn((Transform::IDENTITY, mesh, look, Parent(copy)));
    }
    app.step_ticks(1);
    assert_eq!((parts(&app, copy).len(), app.world.len()), (2, 6));
}

#[test]
fn a_file_that_changed_is_loaded_again() {
    let folder = Folder::default()
        .with("tree.glb", glb(1.0))
        .with("wood.png", crate::files::png(4));
    let mut app = game(folder.clone());
    let e = model(&mut app, "assets/tree.glb");
    let _ = app.world.insert_one(e, crate::game::picture("assets/wood.png"));
    settle(&mut app);
    let texture = material(&app, e).base_color_texture;
    folder.put("tree.glb", glb(7.0));
    folder.put("wood.png", crate::files::png(9));
    let files = app.resources.expect_mut::<LevelAssets>();
    files.reload("assets/tree.glb");
    files.reload("assets/wood.png");
    app.step_ticks(1);
    assert_eq!(bounds(&app, e).unwrap().1.y, 2.0, "what was there stays until then");
    settle(&mut app);
    assert_eq!(bounds(&app, e).unwrap().1.y, 8.0);
    assert_eq!(material(&app, e).base_color_texture, texture);
    app.step_ticks(1);
    let assets = app.resources.expect::<RenderAssets>();
    assert_eq!((assets.mesh_count(), all_parts(&app)), (3, 2), "the old model is freed");
    assert_eq!(assets.texture_size(texture.unwrap()), Some((9, 1)));
}

#[test]
fn without_a_renderer_nothing_is_read() {
    let folder = Folder::default().with("tree.glb", glb(1.0));
    let mut app = App::new();
    app.insert_resource(AssetServer::new(folder.clone()));
    app.add_plugin(LevelAssetsPlugin::default());
    let e = model(&mut app, "assets/tree.glb");
    app.step_ticks(3);
    assert!(folder.reads().is_empty());
    assert!(app.world.satisfies::<&MeshSource>(e) && !app.world.satisfies::<&Mesh3d>(e));
}

#[test]
fn an_editor_can_ask_for_the_triangles_of_a_model() {
    let shape_of = |keep: bool| {
        let mut app = game(Folder::default().with("models/two.glb", glb(5.0)));
        if keep {
            app.resources.expect_mut::<LevelAssets>().keep_shapes();
        }
        let e = app.world.spawn((Transform::IDENTITY, file("assets/models/two.glb")));
        settle(&mut app);
        assert!(bounds(&app, e).is_some());
        let files = app.resources.expect::<LevelAssets>();
        assert!(files.shape("assets/models/none.glb").is_none());
        files.shape("models/two.glb").cloned()
    };
    assert!(shape_of(false).is_none(), "a game does not keep them");

    let shape = shape_of(true).expect("kept");
    // All nodes at their places, whatever their material: the box is that of the whole model.
    let corner = |pick: fn(Vec3, Vec3) -> Vec3, from: Vec3| {
        shape
            .indices
            .iter()
            .fold(from, |at, &i| pick(at, Vec3::from(shape.positions[i as usize])))
    };
    assert_eq!(corner(Vec3::min, Vec3::INFINITY), Vec3::ZERO);
    assert_eq!(corner(Vec3::max, Vec3::NEG_INFINITY), Vec3::new(11.0, 6.0, 0.0));
    assert_eq!(shape.indices.len() % 3, 0);
}
