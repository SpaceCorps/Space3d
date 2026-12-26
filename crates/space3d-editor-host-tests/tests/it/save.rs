//! Saving, and what waits for the end of a drag.

use crate::{Editor, LEVEL, id};
use serde_json::{Value, json};
use space3d_core::Transform;
use space3d_core::glam::{Vec2, Vec3};
use space3d_core::hecs::Entity;
use space3d_platform::{Input, KeyCode, MouseButton};
use space3d_scene::{ComponentRegistry, StableId};

const SIZE: Vec2 = Vec2::new(1280.0, 720.0);

/// Select the player, and press on the arrow of its gizmo that points along x. Returns where that is,
/// and how far on screen a unit along x is.
fn grab(editor: &mut Editor) -> (Vec2, Vec2) {
    editor.done(json!({"command": "view", "axis": "front"}));
    editor.done(json!({"command": "select", "ids": [id(1)]}));
    let origin = editor.component::<Transform>("player").translation;
    let camera = editor.camera().view_camera(SIZE.x / SIZE.y);
    let on_screen = |p: Vec3| camera.project(p, SIZE).unwrap();
    let length = (origin - camera.eye).length() * 0.15;
    let at = on_screen(origin + Vec3::X * length * 0.8);
    let unit = on_screen(origin + Vec3::X) - on_screen(origin);
    let input = editor.app.resources.expect_mut::<Input>();
    input.inject_mouse_move(at);
    editor.frames(2);
    let input = editor.app.resources.expect_mut::<Input>();
    input.inject_mouse_button_down(MouseButton::Left);
    editor.frames(1);
    (at, unit)
}

fn drag_to(editor: &mut Editor, at: Vec2) {
    editor.app.resources.expect_mut::<Input>().inject_mouse_move(at);
    editor.frames(1);
}

fn release(editor: &mut Editor) {
    let input = editor.app.resources.expect_mut::<Input>();
    input.inject_mouse_button_up(MouseButton::Left);
    editor.frames(1);
}

#[test]
fn a_save_waits_for_the_end_of_a_drag_in_the_view() {
    let mut editor = Editor::loaded();
    let (at, unit) = grab(&mut editor);
    drag_to(&mut editor, at + unit);
    editor.take();
    editor.command("save");
    drag_to(&mut editor, at + unit * 2.0);
    editor.frames(300);
    let messages = editor.take();
    assert!(Editor::all(&messages, "saved").is_empty(), "not in the middle");
    release(&mut editor);
    let messages = editor.take();
    assert_eq!(Editor::all(&messages, "saved").len(), 1);
    let x = editor.x_of("player");
    assert!((x - 2.0).abs() < 0.1, "{x}");
    let text = Editor::last(&messages, "saved")["text"].as_str().unwrap();
    assert!(text.contains(&format!("{x}")), "{x} in {text}");
    let state = editor.state();
    assert_eq!(
        (&state["dirty"], &state["undo"]),
        (&json!(false), &json!("Move player"))
    );
}

#[test]
fn what_is_being_dragged_is_not_saved_yet() {
    let mut editor = Editor::loaded();
    let (at, unit) = grab(&mut editor);
    assert_eq!(editor.state()["dirty"], false, "held, and not moved");
    editor.take();
    drag_to(&mut editor, at + unit);
    assert_eq!(Editor::last(&editor.take(), "state")["dirty"], true);
    editor.tap(&[], KeyCode::Escape);
    assert_eq!(Editor::last(&editor.take(), "state")["dirty"], false);
    assert_eq!(editor.x_of("player"), 0.0);
    // Whoever still holds the button moves nothing any more, and nothing else is selected.
    drag_to(&mut editor, at + unit * 3.0);
    release(&mut editor);
    assert_eq!(editor.x_of("player"), 0.0);
    let everything = editor.everything();
    assert_eq!(Editor::last(&everything, "selection")["ids"], json!([id(1)]));
    let state = Editor::last(&everything, "state");
    assert_eq!((&state["dirty"], &state["canUndo"]), (&json!(false), &json!(false)));
}

#[test]
fn a_command_ends_a_drag_in_the_view() {
    let mut editor = Editor::loaded();
    let (at, unit) = grab(&mut editor);
    drag_to(&mut editor, at + unit);
    editor.done(json!({"command": "rename", "id": id(2), "name": "moon"}));
    // Whoever still holds the button moves nothing any more.
    drag_to(&mut editor, at + unit * 3.0);
    release(&mut editor);
    let x = editor.x_of("player");
    assert!((x - 1.0).abs() < 0.1, "{x}");
    editor.done(json!({"command": "undo"}));
    assert_eq!(editor.state()["undo"], "Move player");
    editor.done(json!({"command": "undo"}));
    assert_eq!(editor.x_of("player"), 0.0);
}

#[test]
fn playing_in_the_middle_of_a_drag_keeps_what_was_moved() {
    let mut editor = Editor::loaded();
    let (at, unit) = grab(&mut editor);
    drag_to(&mut editor, at + unit);
    editor.command("save");
    editor.take();
    editor.command("play");
    let messages = editor.take();
    assert_eq!(Editor::all(&messages, "saved").len(), 1, "before the game moves things");
    editor.frames(30);
    release(&mut editor);
    editor.command("stop");
    let x = editor.x_of("player");
    assert!((x - 1.0).abs() < 0.1, "{x}");
    assert_eq!(editor.state()["undo"], "Move player");
}

fn set(x: f64, last: bool) -> Value {
    json!({"command": "set", "ids": [id(1)], "component": "Transform", "path": ["translation", 0],
           "value": x, "final": last})
}

#[test]
fn a_save_waits_for_the_last_value() {
    let mut editor = Editor::loaded();
    editor.done(set(1.0, false));
    editor.command("save");
    editor.post_command(set(2.0, false));
    editor.frames(60);
    assert!(Editor::all(&editor.take(), "saved").is_empty());
    let messages = editor.done(set(3.5, true));
    let saved = Editor::all(&messages, "saved");
    assert_eq!(saved.len(), 1);
    assert!(saved[0]["text"].as_str().unwrap().contains("3.5"));

    // One that never comes is waited for only so long.
    editor.done(set(4.5, false));
    editor.command("save");
    editor.frames(240);
    assert!(
        Editor::last(&editor.take(), "saved")["text"]
            .as_str()
            .unwrap()
            .contains("4.5")
    );
}

#[test]
fn a_broken_file_is_told_again_and_never_overwritten() {
    let mut editor = Editor::loaded();
    editor.load("(entities: [");
    let error = Editor::last(&editor.take(), "error")["message"].clone();
    assert!(error.as_str().unwrap().starts_with("assets/scene.ron: "), "{error}");
    let everything = editor.everything();
    assert_eq!(Editor::last(&everything, "error")["message"], error);
    assert!(Editor::all(&everything, "loaded").is_empty());
    editor.command("save");
    let refused = Editor::last(&editor.take(), "error")["message"].clone();
    assert!(refused.as_str().unwrap().starts_with("not saved: "), "{refused}");

    editor.load(LEVEL);
    assert!(Editor::all(&editor.take(), "error").is_empty());
    editor.save();
}

/// Built before the game's code changed, it would write the file without what it does not know.
#[test]
fn a_file_with_something_unknown_is_left_alone() {
    let mut editor = Editor::loaded();
    for (newer, says) in [
        (
            LEVEL.replace(r#"{"size": 1.0}"#, r#"{"size": 1.0, "bevel": 0.1}"#),
            "assets/scene.ron: MeshSource.Cube: this editor does not know `bevel`",
        ),
        (
            LEVEL.replace(r#""intensity": 2.0"#, r#""intensity": 2.0, "angle": 0"#),
            "assets/scene.ron: DirectionalLight: this editor does not know `angle`",
        ),
        (
            LEVEL.replace("(entities:", "(sky: \"blue\", entities:"),
            "assets/scene.ron: this editor does not know `sky`",
        ),
    ] {
        editor.load(&newer);
        let messages = editor.take();
        assert_eq!(Editor::last(&messages, "error")["message"], says);
        assert!(Editor::all(&messages, "loaded").is_empty());
        editor.entity("player");
        editor.command("save");
        assert!(Editor::all(&editor.take(), "saved").is_empty());
    }
    editor.load(LEVEL);
    editor.take();
    editor.save();
}

/// A component of the game's own that refers to another entity.
#[derive(Clone)]
struct Follow(Entity);

#[test]
fn a_component_that_refers_to_nothing_is_told() {
    let mut editor = Editor::new();
    editor
        .app
        .resources
        .expect_mut::<ComponentRegistry>()
        .register_mapped::<Follow, StableId>(
            "Follow",
            |follow, ctx| ctx.stable_id(follow.0),
            |id, ctx| ctx.entity(id).map(Follow),
        );
    let level = |n: u32| {
        LEVEL.replace(
            r#""Name": "camera","#,
            &format!(r#""Name": "camera", "Follow": "{}","#, id(n)),
        )
    };
    editor.quiet();
    editor.load(&level(1));
    assert!(Editor::all(&editor.take(), "error").is_empty());
    assert!(editor.has::<Follow>("camera"));

    editor.load(&level(9));
    let messages = editor.take();
    assert_eq!(Editor::last(&messages, "loaded")["entities"], 3);
    assert_eq!(
        Editor::last(&messages, "error")["message"],
        "assets/scene.ron: camera has no Follow any more: it refers to something that is not in the file"
    );
}

#[test]
fn a_page_that_says_nothing_about_looks_gets_the_panels() {
    let mut editor = Editor::loaded();
    let bare = |editor: &Editor| {
        !editor
            .app
            .resources
            .expect::<space3d_editor::EditorState>()
            .shows_panels()
    };
    assert!(bare(&editor));
    editor.send(json!({"type": "studio:look", "panels": true}));
    assert!(!bare(&editor));
    editor.frames(3);
    editor.send(json!({"type": "studio:look", "panels": false}));
    assert!(bare(&editor));
}
