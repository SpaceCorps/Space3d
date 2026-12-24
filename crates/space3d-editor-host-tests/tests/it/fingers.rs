//! What fingers do in the view.

use crate::{Editor, id};
use serde_json::json;
use space3d_core::Transform;
use space3d_core::glam::{Vec2, Vec3};
use space3d_editor::EditorCamera;
use space3d_platform::touch_pointer::TouchMouse;
use space3d_platform::{Input, TouchPhase};

const SCREEN: Vec2 = Vec2::new(1280.0, 720.0);

fn touch(editor: &mut Editor, fingers: &[(u64, Vec2)], phase: TouchPhase) {
    let input = editor.app.resources.expect_mut::<Input>();
    for &(finger, at) in fingers {
        TouchMouse::default().touch(input, finger, phase, at);
    }
    editor.frames(1);
}

/// One finger goes down at `from`, moves to `to` and is lifted.
fn swipe(editor: &mut Editor, from: Vec2, to: Vec2) {
    touch(editor, &[(1, from)], TouchPhase::Started);
    for i in 1..=5 {
        let at = from.lerp(to, i as f32 / 5.0);
        touch(editor, &[(1, at)], TouchPhase::Moved);
    }
    touch(editor, &[(1, to)], TouchPhase::Ended);
    editor.frames(2);
}

fn stand(editor: &Editor) -> (Vec3, f32, f32, f32) {
    let camera = editor.camera();
    (camera.target, camera.yaw, camera.pitch, camera.distance)
}

fn on_screen(editor: &Editor, point: Vec3) -> Vec2 {
    let shown = editor.camera().view_camera(SCREEN.x / SCREEN.y);
    shown.project(point, SCREEN).expect("in view")
}

/// The level from the front, with the player selected.
fn before_the_player() -> Editor {
    let mut editor = Editor::loaded();
    editor.done(json!({"command": "view", "axis": "front"}));
    editor.done(json!({"command": "select", "ids": [id(1)]}));
    editor.frames(2);
    editor.quiet();
    editor
}

/// Where the arrow along x is, and how far on screen a unit along x is.
fn arrow(editor: &Editor) -> (Vec2, Vec2) {
    let origin = editor.component::<Transform>("player").translation;
    let eye = editor.camera().view_camera(SCREEN.x / SCREEN.y).eye;
    let length = (origin - eye).length() * 0.15;
    let at = on_screen(editor, origin + Vec3::X * length * 0.8);
    (at, on_screen(editor, origin + Vec3::X) - on_screen(editor, origin))
}

const EMPTY: Vec2 = Vec2::new(200.0, 150.0);

#[test]
fn one_finger_turns_the_camera_around_its_middle() {
    let mut editor = before_the_player();
    let before = stand(&editor);
    swipe(&mut editor, EMPTY, EMPTY + Vec2::new(100.0, 40.0));
    let after = stand(&editor);
    assert_eq!((after.0, after.3), (before.0, before.3), "around the middle");
    assert!(
        (after.1 - before.1).abs() > 0.1 && (after.2 - before.2).abs() > 0.05,
        "{after:?}"
    );
    let everything = editor.everything();
    assert_eq!(Editor::last(&everything, "selection")["ids"], json!([id(1)]), "no box");
    assert_eq!(Editor::last(&everything, "state")["canUndo"], false);
}

#[test]
fn a_finger_turns_also_after_the_mouse_was_used() {
    let mut editor = before_the_player();
    let input = editor.app.resources.expect_mut::<Input>();
    input.inject_mouse_move(SCREEN * 0.6);
    editor.frames(2);
    let before = stand(&editor);
    swipe(&mut editor, EMPTY, EMPTY + Vec2::new(100.0, 0.0));
    assert!((stand(&editor).1 - before.1).abs() > 0.1);
}

#[test]
fn a_tap_selects_and_does_not_turn() {
    let mut editor = before_the_player();
    let before = stand(&editor);
    let player = on_screen(&editor, editor.component::<Transform>("player").translation);
    editor.done(json!({"command": "select", "ids": []}));
    // A finger is never quite still.
    swipe(&mut editor, player, player + Vec2::new(3.0, 2.0));
    let everything = editor.everything();
    assert_eq!(Editor::last(&everything, "selection")["ids"], json!([id(1)]));
    assert_eq!(stand(&editor), before);
}

#[test]
fn a_finger_on_an_arrow_moves_the_thing_and_not_the_camera() {
    let mut editor = before_the_player();
    let before = stand(&editor);
    let (at, unit) = arrow(&editor);
    swipe(&mut editor, at, at + unit * 2.0);
    let x = editor.x_of("player");
    assert!((x - 2.0).abs() < 0.1, "{x}");
    assert_eq!(stand(&editor), before);
    assert_eq!(editor.state()["undo"], "Move player");
}

#[test]
fn two_fingers_slide_and_zoom() {
    let mut editor = before_the_player();
    let before = stand(&editor);
    let pair = |middle: Vec2, half: f32| [(1, middle - Vec2::X * half), (2, middle + Vec2::X * half)];
    let middle = SCREEN * 0.5;
    touch(&mut editor, &pair(middle, 50.0), TouchPhase::Started);
    editor.frames(1);
    for i in 1..=5 {
        touch(
            &mut editor,
            &pair(middle + Vec2::X * 20.0 * i as f32, 50.0),
            TouchPhase::Moved,
        );
    }
    let slid = stand(&editor);
    assert!(slid.0.x < before.0.x - 0.1, "what is there follows: {slid:?}");
    assert_eq!((slid.1, slid.2), (before.1, before.2), "nothing turns");
    assert!((slid.3 - before.3).abs() < 1e-3);
    for i in 1..=5 {
        let half = 50.0 + 10.0 * i as f32;
        touch(&mut editor, &pair(middle + Vec2::X * 100.0, half), TouchPhase::Moved);
    }
    let near = stand(&editor);
    assert!(
        (near.3 - before.3 / 2.0).abs() < before.3 * 0.05,
        "twice as near: {near:?}"
    );
    // The finger that is left does nothing, and nothing was selected or moved.
    touch(&mut editor, &[(1, middle)], TouchPhase::Ended);
    touch(&mut editor, &[(2, middle + Vec2::new(300.0, 90.0))], TouchPhase::Moved);
    touch(&mut editor, &[(2, middle)], TouchPhase::Ended);
    editor.frames(2);
    assert_eq!(stand(&editor), near);
    let everything = editor.everything();
    assert_eq!(Editor::last(&everything, "selection")["ids"], json!([id(1)]));
    assert_eq!(Editor::last(&everything, "state")["canUndo"], false);
    // The next one turns again.
    swipe(&mut editor, EMPTY, EMPTY + Vec2::new(100.0, 0.0));
    assert_ne!(stand(&editor).1, near.1);
}

#[test]
fn a_second_finger_gives_up_what_the_first_one_moved() {
    let mut editor = before_the_player();
    let (at, unit) = arrow(&editor);
    touch(&mut editor, &[(1, at)], TouchPhase::Started);
    touch(&mut editor, &[(1, at + unit)], TouchPhase::Moved);
    assert!(editor.x_of("player") > 0.5);
    touch(&mut editor, &[(2, at + unit + Vec2::Y * 150.0)], TouchPhase::Started);
    editor.frames(1);
    assert_eq!(editor.x_of("player"), 0.0);
    touch(&mut editor, &[(1, at + unit * 2.0)], TouchPhase::Moved);
    touch(&mut editor, &[(1, at), (2, at)], TouchPhase::Ended);
    editor.frames(2);
    assert_eq!(editor.x_of("player"), 0.0);
    let state = editor.state();
    assert_eq!((&state["dirty"], &state["canUndo"]), (&json!(false), &json!(false)));
}

#[test]
fn fingers_leave_the_camera_alone_while_it_is_off() {
    let mut editor = before_the_player();
    editor.app.resources.expect_mut::<EditorCamera>().enabled = false;
    let before = stand(&editor);
    swipe(&mut editor, EMPTY, EMPTY + Vec2::new(100.0, 40.0));
    assert_eq!(stand(&editor), before);
}
