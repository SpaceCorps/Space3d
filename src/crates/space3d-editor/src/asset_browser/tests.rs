use super::*;
use crate::components::{TextureSource, register_editor_components};
use crate::scene_ops::{load_scene, save_scene};
use space3d_assets::FileSource;
use space3d_core::{ImageData, MeshData};
use space3d_render::{Material, Mesh3d};
use space3d_scene::Scene;

const OBJ: &str = "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nf 1 2 3\nf 1 3 4\n";

fn png(w: u32, h: u32) -> Vec<u8> {
    space3d_assets::edit::texture::encode_png(&ImageData::filled(w, h, [200, 40, 40, 255])).unwrap()
}

/// An editor whose assets folder is `dir`.
fn app(dir: &Path) -> App {
    let mut app = App::new();
    app.insert_resource(AssetServer::new(FileSource::new(dir)));
    app.init_resource::<RenderAssets>();
    let mut r = ComponentRegistry::default();
    register_editor_components(&mut r);
    app.insert_resource(r);
    app.init_resource::<EditorHistory>();
    app.add_plugin(EditorAssetsPlugin);
    app
}

fn with_ctx<R>(app: &mut App, f: impl FnOnce(&mut SystemCtx, &mut EditorHistory) -> R) -> R {
    let mut h = app.resources.remove::<EditorHistory>().unwrap();
    let r = f(
        &mut SystemCtx {
            world: &mut app.world,
            resources: &mut app.resources,
        },
        &mut h,
    );
    app.resources.insert(h);
    r
}

#[test]
fn mesh_file_spawns_resolves_async_and_round_trips_scenes() {
    let dir = tempfile::tempdir().unwrap();
    let obj = dir.path().join("rock.obj");
    std::fs::write(&obj, OBJ).unwrap();
    let mut app = app(dir.path());
    let drag = AssetDrag::from_path(&obj);
    let spawned = with_ctx(&mut app, |sys, h| {
        spawn_asset(sys, h, &drag, Transform::from_xyz(1.0, 2.0, 3.0), None)
    })
    .unwrap();
    let e = spawned[0];
    assert_eq!(app.world.get::<&Name>(e).unwrap().0, "rock");
    assert!(!app.world.satisfies::<&Mesh3d>(e), "not loaded on the frame");
    poll_until(&mut app, "mesh", |app| app.world.satisfies::<&Mesh3d>(e));
    let h = app.world.get::<&Mesh3d>(e).unwrap().0;
    assert!(app.resources.expect::<RenderAssets>().mesh_aabb(h).is_some());

    // Save / load: the file path is stored; the loaded entity resolves again (cache).
    let reg = app.resources.remove::<ComponentRegistry>().unwrap();
    let ron = save_scene(&mut app.world, &reg).unwrap().to_ron().unwrap();
    assert!(ron.contains("File") && ron.contains("assets/rock.obj"), "{ron}");
    assert!(!ron.contains("Material"), "in the colours of the file: {ron}");
    let scene = Scene::from_ron(&ron).unwrap();
    let mut assets = app.resources.remove::<RenderAssets>().unwrap();
    let loaded = load_scene(&mut app.world, &reg, Some(&mut assets), &scene).unwrap();
    app.resources.insert(assets);
    app.resources.insert(reg);
    assert_eq!(loaded.len(), 1, "not what draws it");
    let l = loaded[0];
    assert!(matches!(
        &*app.world.get::<&MeshSource>(l).unwrap(),
        MeshSource::File { .. }
    ));
    poll_until(&mut app, "reloaded mesh", |app| app.world.satisfies::<&Mesh3d>(l));

    // A fresh app (new session) loads the file from disk.
    let mut fresh = self::app(dir.path());
    let reg = fresh.resources.remove::<ComponentRegistry>().unwrap();
    let mut assets = fresh.resources.remove::<RenderAssets>().unwrap();
    let loaded = load_scene(&mut fresh.world, &reg, Some(&mut assets), &scene).unwrap();
    fresh.resources.insert(assets);
    fresh.resources.insert(reg);
    poll_until(&mut fresh, "mesh in a new session", |app| {
        app.world.satisfies::<&Mesh3d>(loaded[0])
    });

    // A missing file fails cleanly; undo of the drop despawns the entity.
    let missing = dir.path().join("missing.obj");
    let e2 = with_ctx(&mut app, |sys, h| {
        spawn_asset(sys, h, &AssetDrag::from_path(&missing), Transform::IDENTITY, None)
    })
    .unwrap()[0];
    let mut told = Vec::new();
    poll_until(&mut app, "failure", |app| {
        told = app.resources.expect_mut::<AssetJobs>().take_messages();
        !told.is_empty()
    });
    assert_eq!(told, ["assets/missing.obj: there is no such file"]);
    app.update(std::time::Duration::from_secs_f64(1.0 / 60.0));
    assert!(
        app.resources.expect_mut::<AssetJobs>().take_messages().is_empty(),
        "said once"
    );
    assert!(!app.world.satisfies::<&Mesh3d>(e2), "missing file: no mesh, no panic");
    let reg = app.resources.remove::<ComponentRegistry>().unwrap();
    let mut h = app.resources.remove::<EditorHistory>().unwrap();
    h.undo(&mut app.world, &reg);
    assert!(!app.world.contains(e2));
    app.resources.insert(reg);
}

/// A file that becomes a built-in shape and back does not change what else shows the file.
#[test]
fn models_share_their_file() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("rock.obj"), OBJ).unwrap();
    let mut app = app(dir.path());
    app.add_plugin(crate::EditorPlugin::default());
    let rock = || MeshSource::File {
        path: "assets/rock.obj".into(),
    };
    let [one, other] = [0, 1].map(|_| app.world.spawn((Transform::IDENTITY, rock())));
    poll_until(&mut app, "both", |app| {
        [one, other].iter().all(|&e| app.world.satisfies::<&Mesh3d>(e))
    });
    let bounds = |app: &App, e: Entity| {
        let mesh = app.world.get::<&Mesh3d>(e).unwrap().0;
        let aabb = app.resources.expect::<RenderAssets>().mesh_aabb(mesh).unwrap();
        (aabb.min, aabb.max)
    };
    let of_rock = bounds(&app, other);
    app.world.insert_one(one, MeshSource::Cube { size: 6.0 }).unwrap();
    app.step_ticks(3);
    let cube = MeshData::cube(6.0).aabb();
    assert_eq!(bounds(&app, one), cube);
    assert_eq!(bounds(&app, other), of_rock);
    app.world.insert_one(one, rock()).unwrap();
    app.step_ticks(3);
    assert_eq!(bounds(&app, one), of_rock);
    assert_eq!(bounds(&app, other), of_rock);
}

#[test]
fn texture_drop_sets_material_texture_and_undo_clears_it() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("brick.png");
    std::fs::write(&file, png(4, 4)).unwrap();
    let mut app = app(dir.path());
    let target = app
        .world
        .spawn((Name("Box".into()), Transform::IDENTITY, Material::default()));
    let drag = AssetDrag::from_path(&file);
    assert!(with_ctx(&mut app, |sys, h| spawn_asset(sys, h, &drag, Transform::IDENTITY, None)).is_err());
    with_ctx(&mut app, |sys, h| {
        spawn_asset(sys, h, &drag, Transform::IDENTITY, Some(target))
    })
    .unwrap();
    poll_until(&mut app, "texture", |app| {
        app.world.get::<&Material>(target).unwrap().base_color_texture.is_some()
    });
    let reg = app.resources.remove::<ComponentRegistry>().unwrap();
    let ron = save_scene(&mut app.world, &reg).unwrap().to_ron().unwrap();
    assert!(ron.contains("TextureSource") && ron.contains("brick.png"));
    let mut h = app.resources.remove::<EditorHistory>().unwrap();
    h.undo(&mut app.world, &reg);
    app.resources.insert(h);
    app.resources.insert(reg);
    assert!(!app.world.satisfies::<&TextureSource>(target));
    app.update(std::time::Duration::from_secs_f64(1.0 / 60.0));
    assert!(
        app.world.get::<&Material>(target).unwrap().base_color_texture.is_none(),
        "undo clears the texture"
    );
}
