//! Adding things where the page says.

use crate::{Editor, id};
use serde_json::{Value, json};
use space3d_core::glam::Vec3;
use space3d_core::{Name, Transform};
use space3d_level::MeshSource;
use space3d_placement::Place;
use space3d_render::Material;

/// A wide floor whose top is at a height of 1.
const TABLE: &str = r#"(entities: [
    (id: "00000000-0000-0000-0000-000000000001", components: {
        "Name": "table",
        "Transform": {"translation": [0.0, 0.0, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [8.0, 2.0, 8.0]},
        "MeshSource": {"Cube": {"size": 1.0}},
    }),
])"#;

/// Look down at the middle of the world from a height of 10.
fn from_above(editor: &mut Editor) {
    let camera = editor.app.resources.expect_mut::<space3d_editor::EditorCamera>();
    camera.target = Vec3::ZERO;
    camera.distance = 10.0;
    editor.done(json!({"command": "view", "axis": "top"}));
}

fn position(editor: &Editor, name: &str) -> Vec3 {
    editor.component::<Transform>(name).translation
}

#[test]
fn it_goes_onto_what_is_under_the_point() {
    let mut editor = Editor::with(TABLE);
    from_above(&mut editor);
    let messages = editor.done(json!({"command": "add", "kind": "cube", "at": [0.5, 0.5]}));
    assert!(
        position(&editor, "Cube").abs_diff_eq(Vec3::new(0.0, 1.5, 0.0), 2e-3),
        "{}",
        position(&editor, "Cube")
    );
    assert_eq!(Editor::last(&messages, "selection")["name"], "Cube");
    assert_eq!(Editor::last(&messages, "state")["undo"], "Add Cube");

    // Right of and below the middle: +x and +z when seen from above.
    editor.done(json!({"command": "add", "kind": "sphere", "at": [0.6, 0.7]}));
    let at = position(&editor, "Sphere");
    assert!(at.x > 0.5 && at.z > 0.5 && (at.y - 1.5).abs() < 2e-3, "{at}");

    // Beside the table it goes on the ground.
    editor.done(json!({"command": "add", "kind": "cube", "at": [0.99, 0.5]}));
    let at = position(&editor, "Cube 2");
    assert!(at.x > 5.0 && (at.y - 0.5).abs() < 2e-3, "{at}");
}

#[test]
fn it_goes_in_front_of_the_camera_when_nothing_is_there() {
    let mut editor = Editor::with(TABLE);
    let camera = editor.app.resources.expect_mut::<space3d_editor::EditorCamera>();
    (camera.yaw, camera.pitch, camera.distance) = (0.0, 0.5, 6.0);
    camera.target = Vec3::new(0.0, 30.0, 0.0);
    editor.done(json!({"command": "add", "kind": "sphere"}));
    assert!(position(&editor, "Sphere").abs_diff_eq(Vec3::new(0.0, 30.0, 0.0), 2e-3));
}

/// A small ball on a floor.
const BALL: &str = r#"(entities: [
    (id: "00000000-0000-0000-0000-000000000001", components: {
        "Name": "floor",
        "Transform": {"translation": [0.0, -0.5, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [16.0, 1.0, 16.0]},
        "MeshSource": {"Cube": {"size": 1.0}},
    }),
    (id: "00000000-0000-0000-0000-000000000002", components: {
        "Name": "ball",
        "Transform": {"translation": [2.0, 0.3, 1.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]},
        "MeshSource": {"Sphere": {"radius": 0.3, "sectors": 32, "stacks": 20}},
    }),
])"#;

fn at_the_ball() -> Editor {
    let mut editor = Editor::with(BALL);
    editor.done(json!({"command": "select", "ids": [id(2)]}));
    editor.done(json!({"command": "focus"}));
    editor
}

fn stand(editor: &Editor) -> (Vec3, f32, f32, f32) {
    let camera = editor.camera();
    (camera.target, camera.yaw, camera.pitch, camera.distance)
}

/// How far from the middle of the view the outermost corner of a cube of size 1 is: at the edge of the
/// view it is 1. Endless when one of them is behind the camera.
fn reach(editor: &Editor, name: &str) -> f32 {
    let view = editor.camera().view_camera(16.0 / 9.0);
    let middle = position(editor, name);
    let corner = |i: u32| {
        let side = |bit: u32| if i & bit == 0 { -0.5 } else { 0.5 };
        let clip = view.view_proj() * (middle + Vec3::new(side(1), side(2), side(4))).extend(1.0);
        match clip.w > 0.0 {
            true => (clip.x / clip.w).abs().max((clip.y / clip.w).abs()),
            false => f32::INFINITY,
        }
    };
    (0..8).map(corner).fold(0.0, f32::max)
}

#[test]
fn beside_something_small_all_of_the_new_one_can_be_seen() {
    let mut editor = at_the_ball();
    let ball = position(&editor, "ball");
    let mut before: Vec<Vec3> = Vec::new();
    for name in ["Cube", "Cube 2", "Cube 3"] {
        editor.done(json!({"command": "add", "kind": "cube"}));
        let at = position(&editor, name);
        assert!((at.y - 0.5).abs() < 2e-3, "{name} stands on the floor: {at}");
        assert!(at.distance(ball) < 6.0 && at.distance(ball) > 0.7, "{name}: {at}");
        assert!(before.iter().all(|other| other.distance(at) > 0.9), "{name}: {at}");
        before.push(at);
        let reach = reach(&editor, name);
        assert!((0.2..0.95).contains(&reach), "{name} reaches {reach}");
    }
    // Undo takes the thing away, and the camera stays where it can be seen from.
    let there = stand(&editor);
    editor.done(json!({"command": "undo"}));
    assert_eq!(stand(&editor), there);
}

#[test]
fn from_above_it_goes_on_top() {
    let mut editor = at_the_ball();
    editor.done(json!({"command": "view", "axis": "top"}));
    editor.done(json!({"command": "add", "kind": "cube"}));
    let at = position(&editor, "Cube");
    assert!(at.abs_diff_eq(Vec3::new(2.0, 1.1, 1.0), 0.01), "{at}");
    assert!(reach(&editor, "Cube") < 0.95);
}

#[test]
fn the_camera_stays_when_the_new_one_is_well_in_view() {
    let mut editor = Editor::with(BALL);
    let before = stand(&editor);
    editor.done(json!({"command": "add", "kind": "cube"}));
    assert!(reach(&editor, "Cube") < 0.95);
    assert_eq!(stand(&editor), before);
    // Dropped at the edge it is cut off, which the person sees.
    editor.done(json!({"command": "add", "kind": "cube", "at": [0.02, 0.6]}));
    assert!(reach(&editor, "Cube 2") > 0.95);
    assert_eq!(stand(&editor), before);
}

#[test]
fn dropped_right_before_the_camera_it_can_be_seen_too() {
    let mut editor = at_the_ball();
    editor.done(json!({"command": "add", "kind": "cube", "at": [0.5, 0.45]}));
    let reach = reach(&editor, "Cube");
    assert!((0.2..0.95).contains(&reach), "{reach}");
}

#[test]
fn a_new_light_can_be_seen() {
    let mut editor = at_the_ball();
    editor.done(json!({"command": "add", "kind": "point-light"}));
    assert!(reach(&editor, "Point light") < 0.95);
}

#[test]
fn a_new_one_is_gray_and_not_white() {
    let mut editor = Editor::with(BALL);
    editor.done(json!({"command": "add", "kind": "cube"}));
    let color = editor.component::<Material>("Cube").base_color;
    assert!((0.15..0.3).contains(&color.x), "{color}");
}

#[test]
fn lights_and_cameras_stand_above_it() {
    let mut editor = Editor::with(TABLE);
    from_above(&mut editor);
    for (kind, name) in [
        ("point-light", "Point light"),
        ("directional-light", "Directional light"),
        ("camera", "Camera"),
    ] {
        editor.done(json!({"command": "add", "kind": kind, "at": [0.5, 0.5]}));
        assert!(position(&editor, name).y > 2.0, "{name}");
    }
}

#[test]
fn under_a_parent_it_keeps_its_place_and_size() {
    let mut editor = Editor::with(TABLE);
    from_above(&mut editor);
    editor.done(json!({"command": "add", "kind": "cube", "at": [0.5, 0.5], "parent": id(1)}));
    let place = Place::of(&editor.app.world, editor.entity("Cube"));
    assert!(place.transform.translation.abs_diff_eq(Vec3::new(0.0, 1.5, 0.0), 2e-3));
    assert!(place.transform.scale.abs_diff_eq(Vec3::ONE, 1e-4));
    assert_eq!(editor.listed("Cube")["parent"], json!(id(1)));
}

#[test]
fn a_model_has_its_files_name() {
    let mut editor = Editor::with(TABLE);
    // (There is no such file here, which is said once it was looked for.)
    let messages = editor.ask(json!({"command": "add", "kind": "model", "path": "assets/props/barrel.old.glb"}));
    assert_eq!(Editor::last(&messages, "selection")["name"], "barrel.old");
    assert_eq!(editor.listed("barrel.old")["kind"], "model");
    assert_eq!(
        editor.component::<MeshSource>("barrel.old"),
        MeshSource::File {
            path: "assets/props/barrel.old.glb".into()
        }
    );
    assert!(editor.save().contains("assets/props/barrel.old.glb"));
}

#[test]
fn what_makes_no_sense_adds_nothing() {
    let mut editor = Editor::with(TABLE);
    let before = editor.save();
    for wrong in [
        json!({"kind": "model"}),
        json!({"kind": "model", "path": "assets/readme.txt"}),
        json!({"kind": "model", "path": "../../secret.glb"}),
        json!({"kind": "model", "path": "https://example.com/a.glb"}),
        json!({"kind": "model", "path": "/etc/a.glb"}),
        json!({"kind": "cube", "at": [1.5, 0.5]}),
        json!({"kind": "cube", "at": [0.5, -1e300]}),
        json!({"kind": "cube", "at": [0.5]}),
        json!({"kind": "cube", "at": "here"}),
        json!({"kind": "cube", "parent": id(5)}),
        json!({"kind": "teapot"}),
        json!({}),
    ] {
        let mut command = wrong.clone();
        command["command"] = json!("add");
        editor.refused(command);
    }
    assert_eq!(editor.save(), before);
    assert_eq!(editor.state()["canUndo"], false);
}

#[test]
fn many_at_once_have_names_of_their_own_and_stay_in_order() {
    let mut editor = Editor::with(TABLE);
    for _ in 0..5 {
        editor.post_command(json!({"command": "add", "kind": "empty"}));
    }
    editor.frames(20);
    let messages = editor.everything();
    let names: Vec<Value> = Editor::last(&messages, "entities")["entities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].clone())
        .collect();
    assert_eq!(names, ["table", "Empty", "Empty 2", "Empty 3", "Empty 4", "Empty 5"]);
    assert_eq!(editor.app.world.query::<&Name>().iter().count(), 6);
}
