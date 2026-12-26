//! Files that cannot be shown: one warning each, and the game goes on.

use crate::files::{glb, gltf, obj, png};
use crate::game::{
    Folder, all_parts, bounds, game, game_with, logged, material, model, parts, picture, settle, the_warning,
};
use serde_json::json;
use space3d_assets::FileSource;
use space3d_core::{App, Resources, SystemCtx, Transform};
use space3d_level::load_level;
use space3d_level_assets::{FileState, LevelAssets, LevelAssetsPlugin};
use space3d_render::Material;

fn failure(app: &App, path: &str) -> String {
    match app.resources.expect::<LevelAssets>().state(path) {
        Some(FileState::Failed(reason)) => reason.to_owned(),
        other => panic!("{path}: {other:?}"),
    }
}

#[test]
fn a_missing_file_warns_once_and_may_come_later() {
    let folder = Folder::default().with("good.glb", glb(1.0));
    let mut app = game(folder.clone());
    let e = model(&mut app, "assets/missing_model.glb");
    let twin = model(&mut app, "assets/missing_model.glb");
    let good = model(&mut app, "assets/good.glb");
    let look = Material::srgb(0.3, 0.3, 0.3);
    let plain = app
        .world
        .spawn((Transform::IDENTITY, look.clone(), picture("assets/missing_picture.png")));
    settle(&mut app);
    app.step_ticks(10);
    assert_eq!((bounds(&app, e), bounds(&app, twin)), (None, None));
    assert!(bounds(&app, good).is_some());
    assert_eq!(material(&app, plain), look);
    assert!(the_warning("missing_model.glb").contains("there is no such file"));
    assert!(the_warning("missing_picture.png").contains("there is no such file"));
    let failed: Vec<&str> = app
        .resources
        .expect::<LevelAssets>()
        .failures()
        .map(|(path, _)| path)
        .collect();
    assert_eq!(failed, ["missing_model.glb", "missing_picture.png"]);

    folder.put("missing_model.glb", glb(1.0));
    app.resources
        .expect_mut::<LevelAssets>()
        .reload("assets/missing_model.glb");
    settle(&mut app);
    assert!(bounds(&app, e).is_some() && bounds(&app, twin).is_some());
}

#[test]
fn a_broken_file_warns_once() {
    let whole = glb(1.0);
    let half = whole[..whole.len() / 2].to_vec();
    let mut no_header = whole.clone();
    no_header[..4].copy_from_slice(b"oops");
    let folder = Folder::default()
        .with("broken_half.glb", half)
        .with("broken_header.glb", no_header)
        .with("broken_empty.gltf", Vec::new())
        .with("broken_text.obj", b"f 1 2 3\n".to_vec())
        .with("broken_nothing.obj", b"# only words\n".to_vec())
        .with("broken_points.obj", b"v 0 0 0\nv NaN 0 0\nv 0 1 0\nf 1 2 3\n".to_vec())
        .with("broken_picture.png", png(5)[..30].to_vec())
        .with("broken_kind.fbx", b"Kaydara".to_vec());
    let names = [
        "broken_half.glb",
        "broken_header.glb",
        "broken_empty.gltf",
        "broken_text.obj",
        "broken_nothing.obj",
        "broken_points.obj",
        "broken_kind.fbx",
    ];
    let mut app = game(folder);
    for name in names {
        model(&mut app, &format!("assets/{name}"));
    }
    app.world
        .spawn((Transform::IDENTITY, picture("assets/broken_picture.png")));
    settle(&mut app);
    app.step_ticks(5);
    assert_eq!(all_parts(&app), 0);
    for name in names.into_iter().chain(["broken_picture.png"]) {
        the_warning(name);
        assert!(!failure(&app, name).is_empty());
    }
}

/// Load `files` and return those a loader panicked on. (On the web that would end the game.)
fn panics(files: Vec<(String, Vec<u8>)>) -> (App, Vec<String>) {
    let names: Vec<String> = files.iter().map(|(name, _)| name.clone()).collect();
    let folder = files
        .into_iter()
        .fold(Folder::default(), |folder, (name, bytes)| folder.with(&name, bytes));
    let mut app = game(folder);
    for name in &names {
        model(&mut app, name);
    }
    settle(&mut app);
    let panicked = app
        .resources
        .expect::<LevelAssets>()
        .failures()
        .filter(|(_, why)| *why == "it cannot be read")
        .map(|(name, _)| name.to_owned())
        .collect();
    (app, panicked)
}

/// Every way a model can be cut off or have a byte changed is an answer, not a crash.
#[test]
fn damaged_models_never_stop_the_game() {
    for (kind, whole) in [("glb", glb(1.0)), ("obj", obj(None))] {
        let mut files = Vec::new();
        for at in 0..whole.len() {
            for with in [0x01, 0x15, 0x80] {
                let mut changed = whole.clone();
                changed[at] ^= with;
                files.push((format!("changed_{at}_{with}.{kind}"), changed));
            }
            files.push((format!("cut_{at}.{kind}"), whole[..at].to_vec()));
        }
        let (app, panicked) = panics(files);
        assert_eq!(panicked, [""; 0]);
        for at in (0..whole.len()).filter(|_| kind == "glb") {
            failure(&app, &format!("cut_{at}.glb"));
        }
    }
}

/// Numbers in a glTF that lead nowhere.
#[test]
fn a_model_with_wrong_numbers_is_a_failure() {
    let (text, _) = gltf("points.bin");
    let whole: serde_json::Value = serde_json::from_slice(&text).unwrap();
    let huge = json!(u64::MAX - 5);
    let sparse = json!({
        "count": 1,
        "indices": {"bufferView": 0, "componentType": 5123},
        "values": {"bufferView": 0},
    });
    let wrong = [
        ("/bufferViews/0/byteLength", json!(37)),
        ("/bufferViews/0/byteLength", huge.clone()),
        ("/bufferViews/0/byteOffset", huge.clone()),
        ("/bufferViews/0/byteStride", json!(4)),
        ("/bufferViews/0/buffer", json!(1)),
        ("/buffers/0/byteLength", huge.clone()),
        ("/buffers", json!([])),
        ("/accessors", json!([])),
        ("/accessors/0/count", json!(0)),
        ("/accessors/0/count", json!(4)),
        ("/accessors/0/count", huge.clone()),
        ("/accessors/0/byteOffset", huge.clone()),
        ("/accessors/0/bufferView", json!(9)),
        ("/accessors/0/componentType", json!(5126 + 1)),
        ("/accessors/0/componentType", json!(5120)),
        ("/accessors/0/type", json!("VEC2")),
        ("/meshes/0/primitives/0/attributes/POSITION", json!(1)),
        ("/meshes/0/primitives/0/indices", json!(0)),
        ("/meshes/0/primitives/0/indices", json!(7)),
        ("/meshes/0/primitives/0/material", json!(7)),
        ("/nodes/0/mesh", json!(7)),
        ("/nodes/0/children", json!([7])),
        ("/images", json!([{}])),
        ("/images", json!([{"bufferView": 0}])),
        // Values that are not in the file at all, more than there is memory for.
        (
            "/accessors/0",
            json!({
                "componentType": 5126, "count": 1u64 << 40, "type": "VEC3", "sparse": sparse,
                "min": [0.0, 0.0, 0.0], "max": [1.0, 1.0, 0.0],
            }),
        ),
    ];
    let mut files = Vec::new();
    for (index, (at, value)) in wrong.iter().enumerate() {
        let mut changed = whole.clone();
        let (parent, key) = at.rsplit_once('/').unwrap();
        match changed.pointer_mut(parent).unwrap() {
            serde_json::Value::Array(items) => items[key.parse::<usize>().unwrap()] = value.clone(),
            object => object[key] = value.clone(),
        }
        files.push((format!("wrong_{index}.gltf"), changed.to_string().into_bytes()));
    }
    let count = files.len();
    // (Not a model, but where it reads its points.)
    files.push(("points.bin".to_owned(), gltf("").1));
    let (app, panicked) = panics(files);
    assert_eq!(panicked, [""; 0]);
    for index in 0..count {
        failure(&app, &format!("wrong_{index}.gltf"));
        the_warning(&format!("wrong_{index}.gltf"));
    }
}

/// A node that is its own child, and a model it does not harm.
#[test]
fn nodes_in_a_circle_end() {
    let (text, points) = gltf("points.bin");
    let mut circle: serde_json::Value = serde_json::from_slice(&text).unwrap();
    circle["nodes"] = json!([{"mesh": 0, "children": [1]}, {"mesh": 0, "children": [0, 1]}]);
    let folder = Folder::default()
        .with("circle.gltf", circle.to_string())
        .with("points.bin", points);
    let mut app = game(folder);
    model(&mut app, "circle.gltf");
    settle(&mut app);
    app.step_ticks(2);
}

#[test]
fn a_huge_file_is_not_read() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("huge_on_disk.glb"), vec![0; 3000]).unwrap();
    let plugin = LevelAssetsPlugin { max_file_bytes: 2000 };
    let mut app = game_with(FileSource::new(dir.path()), plugin.clone());
    model(&mut app, "assets/huge_on_disk.glb");
    settle(&mut app);
    assert!(the_warning("huge_on_disk.glb").contains("too large"));

    // Where the size is not known before (the web), it is not decoded.
    let mut app = game_with(Folder::default().with("huge_elsewhere.obj", vec![b'#'; 3000]), plugin);
    model(&mut app, "assets/huge_elsewhere.obj");
    settle(&mut app);
    assert!(the_warning("huge_elsewhere.obj").contains("too large"));
}

#[test]
fn a_path_does_not_leave_the_assets_folder() {
    let dir = tempfile::tempdir().unwrap();
    let assets = dir.path().join("assets");
    std::fs::create_dir(&assets).unwrap();
    for outside in ["outside_a.obj", "outside_b.obj", "outside_c.obj"] {
        std::fs::write(dir.path().join(outside), obj(None)).unwrap();
    }
    let absolute = dir.path().join("outside_c.obj").to_string_lossy().into_owned();
    let paths = ["../outside_a.obj", "assets/../outside_b.obj", &absolute];
    // A model may not name such a file either.
    let (climbing, points) = gltf("../outside_points.bin");
    std::fs::write(assets.join("inside_climbs.gltf"), climbing).unwrap();
    std::fs::write(dir.path().join("outside_points.bin"), &points).unwrap();
    let elsewhere = dir
        .path()
        .join("outside_points.bin")
        .to_string_lossy()
        .replace('\\', "/");
    std::fs::write(assets.join("inside_drive.gltf"), gltf(&elsewhere).0).unwrap();
    let (fine, points) = gltf("inside%20points.bin");
    std::fs::write(assets.join("inside_fine.gltf"), fine).unwrap();
    std::fs::write(assets.join("inside points.bin"), points).unwrap();

    let mut app = game(FileSource::new(&assets));
    for path in paths {
        model(&mut app, path);
    }
    model(&mut app, "assets/inside_climbs.gltf");
    model(&mut app, "assets/inside_drive.gltf");
    let fine = model(&mut app, "assets/inside_fine.gltf");
    settle(&mut app);
    for (path, name) in paths.iter().zip(["outside_a.obj", "outside_b.obj", "outside_c.obj"]) {
        assert!(the_warning(name).contains("only use files in the assets folder"));
        failure(&app, path);
    }
    assert!(the_warning("inside_climbs.gltf").contains("not in the assets folder"));
    the_warning("inside_drive.gltf");
    assert_eq!((all_parts(&app), parts(&app, fine).len()), (1, 1));
}

#[test]
fn a_model_without_its_materials_still_shows() {
    let mut app = game(Folder::default().with("bare.obj", obj(Some("bare_look.mtl"))));
    let e = model(&mut app, "assets/bare.obj");
    settle(&mut app);
    assert_eq!(parts(&app, e).len(), 1);
    assert!(the_warning("bare_look.mtl").contains("bare.obj has no materials"));
}

#[test]
fn a_component_nobody_filled_in_is_no_failure() {
    let mut app = game(Folder::default());
    let e = model(&mut app, "");
    let _ = app.world.insert_one(e, picture(""));
    app.step_ticks(3);
    let files = app.resources.expect::<LevelAssets>();
    assert!(!files.is_loading() && files.failures().next().is_none());
}

/// A game made before the plugin existed says what it lacks.
#[test]
fn a_game_without_the_plugin_is_told() {
    game(Folder::default()); // (starts the log)
    let level = r#"(entities: [(id: "00000000-0000-0000-0000-000000000001", components: {
        "MeshSource": {"File": {"path": "assets/tree.glb"}},
    })])"#;
    let (mut world, mut resources) = (space3d_core::hecs::World::new(), Resources::default());
    let mut ctx = SystemCtx {
        world: &mut world,
        resources: &mut resources,
    };
    load_level(&mut ctx, level).unwrap();
    assert_eq!(logged("1 entities name a model or picture file").len(), 1);
}
