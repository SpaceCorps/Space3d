//! The keys pressed in the frame.

use crate::{COMMAND_KEY, Editor, id, kinds};
use serde_json::{Value, json};
use space3d_editor::{EditorState, GizmoMode, GizmoSpace};
use space3d_platform::{Input, KeyCode};
use space3d_render::Visibility;

fn select_player(editor: &mut Editor) {
    editor.done(json!({"command": "select", "ids": [id(1)]}));
}

fn shortcuts(messages: &[Value]) -> Vec<&Value> {
    Editor::all(messages, "shortcut").iter().map(|m| &m["key"]).collect()
}

#[test]
fn studios_own_shortcuts_go_to_studio() {
    let mut editor = Editor::loaded();
    let keys = [
        KeyCode::KeyK,
        KeyCode::KeyB,
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
    ];
    for key in keys {
        editor.tap(&[COMMAND_KEY], key);
    }
    editor.app.resources.expect_mut::<Input>().inject_text("?");
    editor.frames(1);
    let messages = editor.take();
    assert_eq!(shortcuts(&messages), ["k", "b", "1", "2", "3", "4", "?"]);
    assert!(kinds(&messages).iter().all(|k| *k == "shortcut"), "{messages:#?}");

    // Those without Ctrl are nothing, and neither are the others with it.
    for key in keys {
        editor.tap(&[], key);
    }
    editor.tap(&[COMMAND_KEY], KeyCode::Digit5);
    editor.tap(&[COMMAND_KEY, KeyCode::AltLeft], KeyCode::KeyK);
    assert!(editor.take().is_empty());

    // While the game runs, only those with Ctrl: it may have a use for the question mark.
    editor.command("play");
    editor.quiet();
    editor.app.resources.expect_mut::<Input>().inject_text("?");
    editor.tap(&[COMMAND_KEY], KeyCode::Digit1);
    assert_eq!(shortcuts(&editor.take()), ["1"]);
}

#[test]
fn undo_redo_and_duplicate() {
    let mut editor = Editor::loaded();
    select_player(&mut editor);
    editor.tap(&[COMMAND_KEY], KeyCode::KeyD);
    editor.entity("player copy");
    editor.tap(&[COMMAND_KEY], KeyCode::KeyZ);
    assert_eq!(editor.state()["redo"], "Duplicate player");
    editor.tap(&[COMMAND_KEY, KeyCode::ShiftLeft], KeyCode::KeyZ);
    assert_eq!(editor.state()["undo"], "Duplicate player");
    editor.tap(&[COMMAND_KEY], KeyCode::KeyZ);
    editor.tap(&[COMMAND_KEY], KeyCode::KeyY);
    assert_eq!(editor.state()["undo"], "Duplicate player");
}

#[test]
fn plain_keys_choose_tools_and_change_what_is_selected() {
    let mut editor = Editor::loaded();
    select_player(&mut editor);
    for (key, mode) in [
        (KeyCode::KeyE, GizmoMode::Rotate),
        (KeyCode::KeyR, GizmoMode::Scale),
        (KeyCode::KeyW, GizmoMode::Translate),
    ] {
        editor.tap(&[], key);
        assert_eq!(editor.app.resources.expect::<EditorState>().gizmo_settings.mode, mode);
    }
    editor.tap(&[], KeyCode::KeyX);
    assert_eq!(
        editor.app.resources.expect::<EditorState>().gizmo_settings.space,
        GizmoSpace::Local
    );
    let before = editor.camera().distance;
    editor.tap(&[], KeyCode::KeyF);
    assert_ne!(editor.camera().distance, before);

    editor.tap(&[], KeyCode::KeyH);
    assert_eq!(editor.component::<Visibility>("player"), Visibility::Hidden);
    assert_eq!(editor.state()["undo"], "Hide player");
    editor.tap(&[], KeyCode::KeyH);
    assert_eq!(editor.component::<Visibility>("player"), Visibility::Visible);
    editor.tap(&[COMMAND_KEY], KeyCode::KeyZ);
    editor.tap(&[COMMAND_KEY], KeyCode::KeyZ);
    assert!(!editor.has::<Visibility>("player"));

    // The arrows do nothing.
    editor.quiet();
    for key in [
        KeyCode::ArrowLeft,
        KeyCode::ArrowUp,
        KeyCode::Tab,
        KeyCode::Enter,
        KeyCode::Period,
    ] {
        editor.tap(&[], key);
    }
    editor.frames(20);
    assert!(editor.take().is_empty());

    editor.tap(&[], KeyCode::Backspace);
    editor.frames(20);
    let everything = editor.everything();
    assert_eq!(
        Editor::last(&everything, "entities")["entities"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(Editor::last(&everything, "state")["undo"], "Delete player");
}

#[test]
fn f2_is_the_pages_while_nothing_plays() {
    let mut editor = Editor::loaded();
    select_player(&mut editor);
    editor.quiet();
    editor.tap(&[], KeyCode::F2);
    assert_eq!(shortcuts(&editor.take()), ["F2"]);
    editor.tap(&[COMMAND_KEY], KeyCode::F2);
    editor.command("play");
    editor.tap(&[], KeyCode::F2);
    editor.command("pause");
    editor.tap(&[], KeyCode::F2);
    assert!(shortcuts(&editor.take()).is_empty());
}

#[test]
fn h_hides_a_group_with_everything_in_it() {
    let mut editor = Editor::loaded();
    editor.done(json!({"command": "parent", "ids": [id(1)], "parent": id(2)}));
    editor.done(json!({"command": "add", "kind": "sphere", "parent": id(1)}));
    let shown = |editor: &Editor| {
        ["sun", "player", "Sphere", "camera"]
            .map(|name| !editor.has::<Visibility>(name) || editor.component::<Visibility>(name) == Visibility::Visible)
    };
    let before = editor.save();
    // One of them is hidden already, which changes nothing: the first one that is selected counts.
    editor.done(json!({"command": "hide", "ids": [id(1)], "hidden": true}));
    editor.done(json!({"command": "select", "ids": [id(2)]}));
    editor.tap(&[], KeyCode::KeyH);
    assert_eq!(shown(&editor), [false, false, false, true]);
    assert_eq!(editor.state()["undo"], "Hide sun");
    editor.tap(&[], KeyCode::KeyH);
    assert_eq!(shown(&editor), [true; 4]);
    assert_eq!(editor.state()["undo"], "Show sun");
    for left in [[false, false, false, true], [true, false, true, true], [true; 4]] {
        editor.tap(&[COMMAND_KEY], KeyCode::KeyZ);
        assert_eq!(shown(&editor), left);
    }
    assert_eq!(editor.save(), before);
}

#[test]
fn what_was_changed_is_handed_over_before_a_key_starts_the_game() {
    let mut editor = Editor::loaded();
    editor.quiet();
    editor.tap(&[], KeyCode::Space);
    assert!(Editor::all(&editor.take(), "saved").is_empty(), "nothing was changed");
    editor.command("stop");
    editor.done(json!({"command": "rename", "id": id(1), "name": "hero"}));
    editor.quiet();
    editor.tap(&[], KeyCode::Space);
    assert!(editor.running());
    let messages = editor.take();
    let saved = Editor::all(&messages, "saved");
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0]["asked"], false);
    assert!(saved[0]["text"].as_str().unwrap().contains("hero"));
    assert_eq!(Editor::last(&messages, "state")["dirty"], false);
    // Not again when it only goes on.
    editor.command("pause");
    editor.tap(&[], KeyCode::Space);
    assert!(Editor::all(&editor.take(), "saved").is_empty());
    // One that was asked for says nothing of it, and the page's own play sends none.
    editor.command("stop");
    editor.command("save");
    let messages = editor.take();
    assert!(Editor::last(&messages, "saved").get("asked").is_none());
    editor.done(json!({"command": "rename", "id": id(1), "name": "player"}));
    editor.command("play");
    assert!(Editor::all(&editor.take(), "saved").is_empty());
}

#[test]
fn a_paused_game_goes_on_steps_and_stops() {
    let mut editor = Editor::loaded();
    editor.tap(&[], KeyCode::Space);
    assert!(editor.running());
    editor.command("pause");
    let x = editor.x_of("player");
    editor.tap(&[], KeyCode::Period);
    assert!((editor.x_of("player") - x - 0.1).abs() < 1e-4, "one tick");
    editor.tap(&[], KeyCode::KeyH);
    assert!(!editor.has::<Visibility>("player"));
    editor.tap(&[], KeyCode::Space);
    assert!(editor.running());
    editor.command("pause");
    editor.tap(&[KeyCode::ShiftLeft], KeyCode::Space);
    assert_eq!(editor.state()["playing"], false);
    assert_eq!(editor.x_of("player"), 0.0);
}
