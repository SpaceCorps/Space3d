//! The camera, the grid and the bare look.

use crate::{Editor, LEVEL, id};
use serde_json::json;
use space3d_core::Transform;
use space3d_core::glam::{Mat4, Vec3};
use space3d_core::hecs::{Entity, World};
use space3d_editor::{EditorCamera, EditorInternal, EditorState};
use space3d_platform::KeyCode;
use space3d_render::{Camera3d, Mesh3d, Projection, Visibility};
use space3d_ui::{Console, DebugOverlay, Profiler};

/// Two crates far from the middle and from each other.
const FAR: &str = r#"(entities: [
    (id: "00000000-0000-0000-0000-000000000001", components: {
        "Name": "near",
        "Transform": {"translation": [100.0, 0.0, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]},
        "MeshSource": {"Cube": {"size": 1.0}},
    }),
    (id: "00000000-0000-0000-0000-000000000002", components: {
        "Name": "far",
        "Transform": {"translation": [140.0, 5.0, -30.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [4.0, 4.0, 4.0]},
        "MeshSource": {"Cube": {"size": 1.0}},
    }),
])"#;

fn stand(editor: &Editor) -> (Vec3, f32, f32, f32) {
    let camera = editor.camera();
    (camera.target, camera.yaw, camera.pitch, camera.distance)
}

/// Where a point is in the view, from -1 to 1.
fn seen(editor: &Editor, point: Vec3) -> Vec3 {
    let shown = editor.camera().view_camera(16.0 / 9.0);
    let matrix: Mat4 = shown.proj * shown.view;
    matrix.project_point3(point)
}

fn in_view(editor: &Editor, name: &str) -> bool {
    let t = editor.component::<Transform>(name);
    let half = t.scale * 0.5;
    [t.translation - half, t.translation + half]
        .iter()
        .all(|corner| seen(editor, *corner).truncate().abs().max_element() < 1.0)
}

/// The entity that draws the grid, if it is there and shown.
fn grid(world: &World) -> Option<Entity> {
    let mut drawn = world
        .query::<(Entity, &Mesh3d, &Visibility)>()
        .with::<&EditorInternal>();
    drawn
        .iter()
        .find(|(_, _, v)| **v == Visibility::Visible)
        .map(|(e, _, _)| e)
}

#[test]
fn a_scene_is_in_view_when_it_is_opened() {
    let mut editor = Editor::with(FAR);
    assert!(in_view(&editor, "near") && in_view(&editor, "far"));
    let distance = editor.camera().distance;
    assert!(distance < 120.0, "not from the end of the world: {distance}");
    let pitch = editor.camera().pitch.to_degrees();
    assert!((-40.0..-25.0).contains(&pitch), "a little from above: {pitch}");

    // Opened again, because someone else wrote the file: the person stays where they are.
    editor.app.resources.expect_mut::<EditorCamera>().distance = 7.0;
    editor.done(json!({"command": "select", "ids": [id(2), id(1)]}));
    let before = stand(&editor);
    editor.load(&FAR.replace("140.0", "150.0"));
    assert_eq!(stand(&editor), before);
    let everything = editor.everything();
    assert_eq!(Editor::last(&everything, "selection")["ids"], json!([id(2), id(1)]));

    editor.done(json!({"command": "frame-all"}));
    assert!(in_view(&editor, "near") && in_view(&editor, "far"));
}

#[test]
fn an_empty_scene_has_a_view_too() {
    let mut editor = Editor::with("(entities: [])");
    assert!(editor.camera().distance > 1.0 && editor.camera().eye().is_finite());
    editor.done(json!({"command": "frame-all"}));
    assert_eq!(editor.camera().target, Vec3::ZERO);
}

#[test]
fn the_axes_look_from_where_they_say() {
    let mut editor = Editor::with(FAR);
    let target = editor.camera().target;
    for (axis, from) in [
        ("front", Vec3::Z),
        ("back", Vec3::NEG_Z),
        ("right", Vec3::X),
        ("left", Vec3::NEG_X),
        ("top", Vec3::Y),
        ("bottom", Vec3::NEG_Y),
    ] {
        editor.done(json!({"command": "view", "axis": axis}));
        let camera = editor.camera();
        assert_eq!(camera.target, target, "{axis}");
        let side = (camera.eye() - target).normalize();
        assert!(side.abs_diff_eq(from, 1e-4), "{axis}: {side}");
    }
    editor.refused(json!({"command": "view", "axis": "inside"}));
}

#[test]
fn focus_looks_at_what_is_selected() {
    let mut editor = Editor::with(FAR);
    let before = stand(&editor);
    editor.done(json!({"command": "focus"}));
    assert_eq!(stand(&editor), before, "nothing is selected");
    editor.done(json!({"command": "select", "ids": [id(2)]}));
    editor.done(json!({"command": "focus"}));
    assert_eq!(editor.camera().target, Vec3::new(140.0, 5.0, -30.0));
    assert!(editor.camera().distance < 20.0);
}

#[test]
fn it_sees_far_enough() {
    let mut editor = Editor::with(&FAR.replace("[4.0, 4.0, 4.0]", "[5000.0, 1.0, 5000.0]"));
    let distance = editor.camera().distance;
    editor.frames(1);
    let Projection::Perspective { near, far, .. } = editor.camera().projection else {
        panic!("another projection");
    };
    assert!(far > distance * 3.0 && near <= 0.1, "{near} {far} at {distance}");
}

#[test]
fn the_grid_is_the_editors_own() {
    let mut editor = Editor::with(LEVEL);
    let original = editor.save();
    let drawn = grid(&editor.app.world).expect("a grid");
    assert_eq!(editor.everything().len(), 6);
    let everything = editor.everything();
    assert_eq!(
        Editor::last(&everything, "entities")["entities"]
            .as_array()
            .unwrap()
            .len(),
        3
    );

    let messages = editor.done(json!({"command": "toggle-grid"}));
    assert_eq!(Editor::last(&messages, "state")["grid"], false);
    assert_eq!(grid(&editor.app.world), None);
    editor.done(json!({"command": "toggle-grid"}));
    assert_eq!(grid(&editor.app.world), Some(drawn));

    // Not in the game's own view, and there again after it.
    editor.done(json!({"command": "play"}));
    assert_eq!(grid(&editor.app.world), None);
    assert_eq!(editor.state()["grid"], true);
    editor.done(json!({"command": "stop"}));
    assert!(grid(&editor.app.world).is_some());
    assert_eq!(editor.save(), original);
}

#[test]
fn the_games_view_is_left_alone() {
    let mut editor = Editor::with(LEVEL);
    editor.done(json!({"command": "play"}));
    let before = stand(&editor);
    for command in [
        json!({"command": "focus"}),
        json!({"command": "frame-all"}),
        json!({"command": "view", "axis": "top"}),
    ] {
        let error = editor.refused(command);
        assert!(error.starts_with("Stop the game first"), "{error}");
    }
    assert_eq!(stand(&editor), before);
    assert!(!editor.camera().enabled);
    // Without a camera of its own the game is seen through the editor's.
    editor.done(json!({"command": "stop"}));
    let camera = editor.entity("camera");
    editor.app.world.remove_one::<Camera3d>(camera).unwrap();
    editor.done(json!({"command": "play"}));
    editor.done(json!({"command": "frame-all"}));
}

#[test]
fn the_background_is_that_of_the_scenes_camera() {
    let editor = Editor::with(&LEVEL.replace("\"clear_color\": ()", "\"clear_color\": [0.1, 0.2, 0.3, 1.0]"));
    let shown = editor.camera().clear_color.unwrap();
    assert!((shown.y - 0.2).abs() < 1e-6, "{shown}");
}

#[test]
fn no_key_opens_anything_over_the_view() {
    let mut editor = Editor::with(LEVEL);
    for key in [
        KeyCode::F1,
        KeyCode::F2,
        KeyCode::F3,
        KeyCode::F4,
        KeyCode::F6,
        KeyCode::Backquote,
    ] {
        editor.tap(&[], key);
    }
    let resources = &editor.app.resources;
    assert!(!resources.expect::<DebugOverlay>().visible);
    assert!(!resources.expect::<Profiler>().visible);
    assert!(resources.get::<Console>().is_none_or(|console| !console.visible));
    assert!(resources.expect::<EditorState>().visible, "F1 hides nothing for good");
    assert!(editor.take().iter().all(|m| m["type"] != "space3d:error"));
}
