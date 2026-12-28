//! Models and pictures that the scene names by path, in a folder of files.

use crate::{Editor, id};
use serde_json::{Value, json};
use space3d_assets::{AssetServer, FileSource};
use space3d_core::glam::Vec3;
use space3d_core::hecs::Entity;
use space3d_core::{ImageData, SystemCtx, Transform};
use space3d_editor::viewport::pick;
use space3d_editor::{AssetDrag, EditorCamera, EditorHistory, MeshSource, TextureSource, spawn_asset};
use space3d_level_assets::ModelPart;
use space3d_render::{Material, Mesh3d, RenderAssets};
use std::path::{Path, PathBuf};
use tempfile::TempDir;

/// A model far from the middle.
const LEVEL: &str = r#"(entities: [
    (id: "00000000-0000-0000-0000-000000000001", components: {
        "Name": "tower",
        "Transform": {"translation": [50.0, 0.0, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]},
        "MeshSource": {"File": {"path": "assets/tower.obj"}},
    }),
])"#;

/// A roof from the ground at x = 0 up to a height of 8 at x = 4, two deep.
const ROOF: &str = "v 0 0 -1\nv 0 0 1\nv 4 8 1\nv 4 8 -1\nf 1 2 3 4\n";
/// Ten high and two wide, standing on the ground.
const TOWER: &str = "v -1 0 -1\nv 1 0 -1\nv 1 10 1\nv -1 10 1\nf 1 2 3 4\n";

fn files() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("roof.obj"), ROOF).unwrap();
    std::fs::write(dir.path().join("tower.obj"), TOWER).unwrap();
    let picture = ImageData::filled(4, 4, [200, 40, 40, 255]);
    let png = space3d_assets::edit::texture::encode_png(&picture).unwrap();
    std::fs::write(dir.path().join("brick.png"), png).unwrap();
    dir
}

fn editor(files: &TempDir, level: &str) -> Editor {
    let mut editor = Editor::new();
    let source = std::sync::Arc::new(FileSource::new(files.path()));
    editor
        .app
        .resources
        .expect_mut::<AssetServer>()
        .set_default_source_arc(source);
    editor.load(level);
    editor.quiet();
    editor
}

fn shows(editor: &Editor, name: &str) -> bool {
    editor.has::<Mesh3d>(name)
}

fn from_above(editor: &mut Editor, target: Vec3) {
    editor.done(json!({"command": "view", "axis": "top"}));
    let camera = editor.app.resources.expect_mut::<EditorCamera>();
    camera.target = target;
    camera.distance = 30.0;
}

fn parts(editor: &Editor) -> Vec<Entity> {
    let mut parts = editor.app.world.query::<Entity>().with::<&ModelPart>();
    parts.iter().collect()
}

#[test]
fn a_model_is_added_from_its_file() {
    let files = files();
    let mut editor = editor(&files, "(entities: [])");
    let messages = editor.done(json!({"command": "add", "kind": "model", "path": "assets/roof.obj"}));
    assert_eq!(Editor::last(&messages, "selection")["name"], "roof");
    editor.until("roof", |editor| shows(editor, "roof"));
    assert!(!editor.has::<Material>("roof"), "it has the colours of the file");
    assert_eq!(parts(&editor).len(), 1);

    // The page knows of the model, not of what draws it.
    editor.quiet();
    let messages = editor.everything();
    let told = Editor::last(&messages, "entities")["entities"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(told.len(), 1, "{told:#?}");
    assert_eq!((&told[0]["name"], &told[0]["kind"]), (&json!("roof"), &json!("model")));
    let inspect = Editor::last(&messages, "inspect");
    assert!(inspect["addable"].as_array().unwrap().contains(&json!("Material")));
    let text = editor.save();
    assert!(text.contains("assets/roof.obj") && !text.contains("Material"), "{text}");

    // Its own colour, and the file's again.
    editor.done(json!({"command": "add-component", "ids": [told[0]["id"]], "component": "Material"}));
    assert!(editor.has::<Material>("roof"));
    editor.done(json!({"command": "remove-component", "ids": [told[0]["id"]], "component": "Material"}));
    assert_eq!(editor.save(), text);
}

#[test]
fn a_large_model_that_is_added_is_in_view_once_it_is_there() {
    let files = files();
    let mut editor = editor(&files, "(entities: [])");
    editor.app.resources.expect_mut::<EditorCamera>().distance = 3.0;
    editor.frames(1);
    editor.done(json!({"command": "add", "kind": "model", "path": "assets/tower.obj"}));
    editor.until("tower", |editor| shows(editor, "tower"));
    editor.frames(2);
    assert!(editor.camera().distance > 10.0, "{}", editor.camera().distance);

    // Not when the person looked elsewhere in the meantime.
    editor.done(json!({"command": "undo"}));
    editor.app.resources.expect_mut::<EditorCamera>().distance = 3.0;
    editor.post_command(json!({"command": "add", "kind": "model", "path": "assets/tower.obj"}));
    editor.frames(1);
    editor.app.resources.expect_mut::<EditorCamera>().distance = 4.0;
    editor.until("tower", |editor| shows(editor, "tower"));
    editor.frames(2);
    assert_eq!(editor.camera().distance, 4.0);
}

#[test]
fn a_loaded_model_is_in_view_and_in_focus() {
    let files = files();
    let mut editor = editor(&files, LEVEL);
    editor.until("tower", |editor| shows(editor, "tower"));
    editor.frames(5);
    // Once its size was known all of it was put in view.
    let middle = Vec3::new(50.0, 5.0, 0.0);
    assert!(
        editor.camera().target.distance(middle) < 1.5,
        "{}",
        editor.camera().target
    );
    editor.done(json!({"command": "select", "ids": [id(1)]}));
    editor.app.resources.expect_mut::<EditorCamera>().target = Vec3::ZERO;
    editor.done(json!({"command": "focus"}));
    assert!(
        editor.camera().target.abs_diff_eq(middle, 1e-3),
        "{}",
        editor.camera().target
    );
}

#[test]
fn a_model_is_clicked_as_a_whole() {
    let files = files();
    let mut editor = editor(&files, LEVEL);
    editor.until("tower", |editor| shows(editor, "tower"));
    editor.frames(1);
    let assets = editor.app.resources.get::<RenderAssets>();
    let found = pick(&editor.app.world, assets, Vec3::new(50.0, 5.0, 20.0), Vec3::NEG_Z);
    assert_eq!(found.map(|(e, _)| e), Some(editor.entity("tower")));
}

#[test]
fn things_go_onto_the_surface_of_a_model() {
    let files = files();
    let level = LEVEL.replace("tower", "roof").replace("50.0", "0.0");
    let mut editor = editor(&files, &level);
    editor.until("roof", |editor| shows(editor, "roof"));
    from_above(&mut editor, Vec3::new(1.0, 0.0, 0.0));
    editor.done(json!({"command": "add", "kind": "empty", "at": [0.5, 0.5]}));
    // On the slope, not on top of the box around it.
    let at = editor.component::<Transform>("Empty").translation;
    assert!(at.abs_diff_eq(Vec3::new(1.0, 2.0, 0.0), 0.02), "{at}");
}

#[test]
fn copies_undo_and_play_leave_one_of_each() {
    let files = files();
    let mut editor = editor(&files, LEVEL);
    editor.until("tower", |editor| shows(editor, "tower"));
    let original = editor.save();
    editor.done(json!({"command": "select", "ids": [id(1)]}));
    editor.done(json!({"command": "duplicate"}));
    assert_eq!(parts(&editor).len(), 2);
    let count = |editor: &mut Editor| -> usize {
        let messages = editor.everything();
        Editor::last(&messages, "entities")["entities"]
            .as_array()
            .unwrap()
            .len()
    };
    assert_eq!(count(&mut editor), 2);
    for (command, left) in [
        ("undo", 1),
        ("redo", 2),
        ("delete", 1),
        ("undo", 2),
        ("play", 2),
        ("stop", 2),
        ("undo", 1),
    ] {
        if command == "delete" {
            // (What redo brings back is not selected.)
            editor.done(json!({"command": "select", "ids": [id(1)]}));
        }
        editor.done(json!({"command": command}));
        assert_eq!(count(&mut editor), left, "{command}");
        assert_eq!(parts(&editor).len(), left, "{command}");
    }
    assert_eq!(editor.save(), original);
    // Loaded again it still shows, with the file that was there before.
    editor.load(&original);
    editor.frames(3);
    let mesh = editor.component::<Mesh3d>("tower").0;
    assert!(editor.app.resources.expect::<RenderAssets>().mesh_aabb(mesh).is_some());
}

#[test]
fn a_shape_becomes_a_model_and_back() {
    let files = files();
    let mut editor = editor(
        &files,
        &LEVEL.replace(
            r#"{"File": {"path": "assets/tower.obj"}}"#,
            r#"{"Cube": {"size": 1.0}}"#,
        ),
    );
    let set = |value: Value| json!({"command": "set", "ids": [id(1)], "component": "MeshSource", "path": [], "value": value, "final": true});
    let height = |editor: &Editor| {
        let mesh = editor.component::<Mesh3d>("tower").0;
        let aabb = editor.app.resources.expect::<RenderAssets>().mesh_aabb(mesh).unwrap();
        aabb.max.y - aabb.min.y
    };
    assert_eq!(height(&editor), 1.0);
    editor.done(set(json!({"File": {"path": "assets/tower.obj"}})));
    editor.until("tower", |editor| shows(editor, "tower") && height(editor) == 10.0);
    editor.done(set(json!({"Sphere": {"radius": 2.0, "sectors": 16, "stacks": 8}})));
    assert_eq!(height(&editor), 4.0);
    editor.done(json!({"command": "undo"}));
    assert_eq!(height(&editor), 10.0);
    editor.done(json!({"command": "undo"}));
    assert_eq!(height(&editor), 1.0);
    assert!(parts(&editor).is_empty());
}

/// What the desktop editor does with a file that is dropped into the view.
#[test]
fn only_files_of_the_assets_folder_go_into_a_scene() {
    let (files, elsewhere) = (files(), files());
    let mut editor = editor(&files, "(entities: [])");
    let box_ = editor.app.world.spawn((Transform::IDENTITY, Material::default()));
    let mut history = EditorHistory::default();
    let mut drop = |editor: &mut Editor, path: PathBuf| {
        let mut sys = SystemCtx {
            world: &mut editor.app.world,
            resources: &mut editor.app.resources,
        };
        let drag = AssetDrag::from_path(path);
        spawn_asset(&mut sys, &mut history, &drag, Transform::IDENTITY, Some(box_))
    };
    let count = |editor: &Editor| editor.app.world.len();

    // (`.` as a person may write it in the settings.)
    let model = drop(&mut editor, files.path().join(".").join("roof.obj")).unwrap()[0];
    drop(&mut editor, files.path().join("brick.png")).unwrap();
    let source = editor
        .app
        .world
        .get::<&MeshSource>(model)
        .unwrap()
        .file_path()
        .unwrap()
        .to_owned();
    assert_eq!(source, "assets/roof.obj");
    assert_eq!(
        editor.app.world.get::<&TextureSource>(box_).unwrap().path,
        "assets/brick.png"
    );
    editor.until("roof", |editor| shows(editor, "roof"));

    let before = count(&editor);
    for name in ["tower.obj", "brick.png"] {
        let file = elsewhere.path().join(name);
        let slashes = |path: &Path| path.to_str().unwrap().replace('\\', "/");
        let error = drop(&mut editor, file.clone()).unwrap_err();
        let (file, folder) = (slashes(&file), slashes(files.path()));
        assert_eq!(
            error,
            format!("{file}: a scene can only use files in the assets folder ({folder}): copy it there first")
        );
    }
    assert_eq!(count(&editor), before);
    assert_eq!(
        editor.app.world.get::<&TextureSource>(box_).unwrap().path,
        "assets/brick.png"
    );
}

#[test]
fn a_file_that_was_missing_shows_when_it_is_there() {
    let files = files();
    let mut editor = editor(&files, "(entities: [])");
    editor.post_command(json!({"command": "add", "kind": "model", "path": "assets/late.obj"}));
    let error = editor.error_in_time();
    assert_eq!(error, "assets/late.obj: there is no such file");
    std::fs::write(files.path().join("late.obj"), TOWER).unwrap();
    editor.done(json!({"command": "add", "kind": "model", "path": "assets/late.obj"}));
    editor.until("late.obj", |editor| shows(editor, "late") && shows(editor, "late 2"));

    // The same for a picture, which is set twice.
    let set = json!({"command": "set", "ids": [id(1)], "component": "TextureSource", "path": [],
                     "value": {"path": "assets/late.png"}, "final": true});
    editor.load(&LEVEL.replace(
        r#"{"File": {"path": "assets/tower.obj"}}"#,
        r#"{"Cube": {"size": 1.0}}"#,
    ));
    editor.take();
    editor.post_command(set.clone());
    assert_eq!(editor.error_in_time(), "assets/late.png: there is no such file");
    std::fs::copy(files.path().join("brick.png"), files.path().join("late.png")).unwrap();
    editor.done(json!({"command": "undo"}));
    editor.done(set);
    editor.until("picture", |editor| {
        editor.component::<Material>("tower").base_color_texture.is_some()
    });
}
