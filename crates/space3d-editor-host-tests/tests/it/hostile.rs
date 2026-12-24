//! What a page should never send does no harm.

use crate::{Editor, LEVEL, id};
use serde_json::{Value, json};
use space3d_core::hecs::Entity;
use space3d_core::{GlobalTransform, Parent};

#[test]
fn messages_of_the_wrong_types_are_answered_or_ignored() {
    let mut editor = Editor::loaded();
    let before = editor.save();
    for text in [
        "",
        "null",
        "[]",
        "7",
        "{",
        "{\"type\":7}",
        "{\"type\":\"studio:command\",\"command\":\"set\",\"value\":1e999}",
    ] {
        editor.page.inbox.lock().unwrap().push(text.to_owned());
    }
    editor.quiet();
    for wrong in [
        json!({"command": null}),
        json!({"command": 3}),
        json!({"command": "select"}),
        json!({"command": "select", "ids": "all"}),
        json!({"command": "select", "ids": [1, 2]}),
        json!({"command": "snap-step"}),
        json!({"command": "snap-step", "step": "wide"}),
        json!({"command": "snap-step", "step": 0}),
        json!({"command": "snap-step", "step": -1}),
        json!({"command": "snap-step", "step": 1e300}),
        json!({"command": "rename", "id": id(1)}),
        json!({"command": "rename", "id": id(1), "name": null}),
        json!({"command": "rename", "id": "../..", "name": "x"}),
        json!({"command": "parent", "ids": [id(1)]}),
        json!({"command": "hide", "ids": [id(1)], "hidden": "yes"}),
        json!({"command": "set", "ids": [id(1)], "component": "Transform", "path": [-1], "value": 0}),
        json!({"command": "set", "ids": [id(1)], "component": "Transform", "path": [null], "value": 0}),
        json!({"command": "set", "ids": [id(1)], "component": "Transform", "path": "translation", "value": 0}),
        json!({"command": "set", "ids": [id(1)], "component": ["Transform"], "path": [], "value": 0}),
        json!({"command": "set", "ids": [id(1)], "component": "Transform", "path": ["translation", 18446744073709551615u64], "value": 0}),
        json!({"command": "add-component", "ids": [id(1)]}),
    ] {
        editor.refused(wrong);
    }
    for wrong in [
        json!({"type": "studio:load"}),
        json!({"type": "studio:look", "panels": 1}),
    ] {
        editor.send(wrong);
        Editor::last(&editor.take(), "error");
    }
    assert_eq!(editor.save(), before);
}

#[test]
fn huge_places_and_sizes_do_no_harm() {
    let mut editor = Editor::loaded();
    editor.done(json!({"command": "select", "ids": [id(1)]}));
    let set = |path: Value, value: Value| json!({"command": "set", "ids": [id(1)], "component": "Transform", "path": path, "value": value});
    editor.done(set(json!(["scale"]), json!([1e38, 1e38, 1e38])));
    editor.done(set(json!(["translation"]), json!([1e38, -1e38, 1e38])));
    for command in ["focus", "frame-all"] {
        editor.done(json!({"command": command}));
        let camera = editor.camera();
        assert!(camera.eye().is_finite() && camera.distance.is_finite(), "{command}");
    }
    editor.done(json!({"command": "add", "kind": "cube", "at": [0.3, 0.3]}));
    editor.done(set(json!(["scale"]), json!([0, 0, 0])));
    editor.done(json!({"command": "frame-all"}));
    // Under something without a size nothing keeps its place.
    let cube = editor.listed("Cube")["id"].clone();
    editor.refused(json!({"command": "parent", "ids": [cube], "parent": id(1)}));
    editor.refused(json!({"command": "add", "kind": "cube", "parent": id(1)}));
    assert!(editor.camera().eye().is_finite());
    let text = editor.save();
    editor.load(&text);
    assert_eq!(editor.save(), text);
}

#[test]
fn a_ball_of_a_billion_triangles_stays_small() {
    let mut editor = Editor::loaded();
    let ball = json!({"Sphere": {"radius": 1.0, "sectors": 4000000000u32, "stacks": 2}});
    editor.done(json!({"command": "set", "ids": [id(1)], "component": "MeshSource", "path": [], "value": ball}));
    editor.done(json!({"command": "undo"}));
}

#[test]
fn a_very_long_name_is_refused_and_a_long_one_cut_in_words() {
    let mut editor = Editor::loaded();
    let error = editor.refused(json!({"command": "rename", "id": id(1), "name": "x".repeat(1_000_000)}));
    assert!(error.chars().count() < 400, "{}", error.len());
    editor
        .refused(json!({"command": "set", "ids": [id(1)], "component": "Name", "path": [], "value": "y".repeat(5000)}));
    editor.refused(json!({"command": "select", "ids": ["z".repeat(1_000_000)]}));
    let messages = editor.done(json!({"command": "rename", "id": id(1), "name": "ä".repeat(200)}));
    let undo = Editor::last(&messages, "state")["undo"].as_str().unwrap().to_owned();
    assert!(undo.chars().count() < 60, "{undo}");
    assert_eq!(editor.listed(&"ä".repeat(200))["id"], json!(id(1)));
}

/// Two that are inside each other, one that is inside itself, and one below them.
const RINGS: &str = r#"(entities: [
    (id: "00000000-0000-0000-0000-000000000001", components: {"Name": "a", "Parent": "00000000-0000-0000-0000-000000000002",
        "Transform": {"translation": [1.0, 0.0, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]}}),
    (id: "00000000-0000-0000-0000-000000000002", components: {"Name": "b", "Parent": "00000000-0000-0000-0000-000000000001",
        "Transform": {"translation": [1.0, 0.0, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]}}),
    (id: "00000000-0000-0000-0000-000000000003", components: {"Name": "c", "Parent": "00000000-0000-0000-0000-000000000003",
        "Transform": {"translation": [1.0, 0.0, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]}}),
    (id: "00000000-0000-0000-0000-000000000004", components: {"Name": "d", "Parent": "00000000-0000-0000-0000-000000000002",
        "Transform": {"translation": [1.0, 0.0, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]}}),
])"#;

#[test]
fn a_file_with_parents_in_a_ring_loads_without_the_ring() {
    let mut editor = Editor::new();
    editor.take();
    editor.load(RINGS);
    editor.frames(20);
    let messages = editor.take();
    assert_eq!(Editor::last(&messages, "loaded")["entities"], 4);
    let errors = Editor::all(&messages, "error");
    assert_eq!(errors.len(), 2, "{errors:#?}");
    let place = |kind: &str| messages.iter().position(|m| m["type"] == kind).unwrap();
    assert!(place("space3d:loaded") < place("space3d:error"), "the file did load");
    let parents: Vec<Value> = ["a", "b", "c", "d"]
        .map(|name| editor.listed(name)["parent"].clone())
        .into();
    assert_eq!(parents, [json!(null), json!(id(1)), json!(null), json!(id(2))]);
    editor.done(json!({"command": "select", "ids": [id(1), id(4)]}));
    editor.done(json!({"command": "duplicate"}));
    editor.done(json!({"command": "delete"}));
    editor.done(json!({"command": "frame-all"}));
    let text = editor.save();
    editor.load(&text);
    assert!(Editor::all(&editor.take(), "error").is_empty());
}

#[test]
fn a_file_with_a_parent_that_is_not_there_loads_and_says_who_was_in_it() {
    let nobody = id(77);
    // (`a` was in `b`.)
    let text = RINGS.replacen(&id(2), &nobody, 1);
    let text = text.replace(&format!("\"c\", \"Parent\": \"{}\"", id(3)), "\"c\"");
    let mut editor = Editor::new();
    editor.take();
    editor.load(&text);
    let messages = editor.take();
    assert_eq!(Editor::last(&messages, "loaded")["entities"], 4);
    let errors = Editor::all(&messages, "error");
    let says: Vec<&str> = errors.iter().map(|e| e["message"].as_str().unwrap()).collect();
    assert_eq!(
        says,
        [format!(
            "assets/scene.ron: a was in something that is not in the file ({nobody}), and is at the top level now"
        )]
    );
    let place = |kind: &str| messages.iter().position(|m| m["type"] == kind).unwrap();
    assert!(place("space3d:loaded") < place("space3d:error"), "the file did load");
    assert_eq!(editor.listed("a")["parent"], json!(null));
    assert_eq!(editor.listed("b")["parent"], json!(id(1)));

    // The save is as the page was told, and there is nothing to say about it.
    let text = editor.save();
    assert!(!text.contains(&nobody), "{text}");
    editor.load(&text);
    assert!(Editor::all(&editor.take(), "error").is_empty());
}

/// A game's code can do that too, while the editor looks on.
#[test]
fn a_ring_that_code_made_hangs_nothing() {
    let mut editor = Editor::loaded();
    let (a, b): (Entity, Entity) = (editor.entity("player"), editor.entity("sun"));
    editor.app.world.insert_one(a, Parent(b)).unwrap();
    editor.app.world.insert_one(b, Parent(a)).unwrap();
    editor.frames(20);
    editor.ask(json!({"command": "select", "ids": [id(1), id(2)]}));
    editor.ask(json!({"command": "parent", "ids": [id(1)], "parent": id(3)}));
    editor.ask(json!({"command": "duplicate"}));
    editor.ask(json!({"command": "delete"}));
    editor.ask(json!({"command": "frame-all"}));
}

#[test]
fn thousands_of_messages_in_one_frame_are_all_done() {
    let mut editor = Editor::loaded();
    for n in 0..5000 {
        editor.post_command(json!({"command": "rename", "id": id(1), "name": format!("player {n}")}));
    }
    editor.frames(1);
    let after_one = editor.component::<space3d_core::Name>("player 255").0;
    assert_eq!(after_one, "player 255", "the frame is not blocked");
    editor.frames(20);
    editor.entity("player 4999");

    // A slider that is faster than the view: one step, and done in a frame.
    editor.quiet();
    for n in 0..5000 {
        editor.post_command(json!({"command": "set", "ids": [id(1)], "component": "Transform",
            "path": ["translation", 0], "value": n, "final": n == 4999}));
    }
    editor.frames(1);
    assert_eq!(editor.x_of("player 4999"), 4999.0);
    editor.done(json!({"command": "undo"}));
    assert_eq!(editor.x_of("player 4999"), 0.0);
}

#[test]
fn a_flood_of_errors_is_not_answered_by_one() {
    let mut editor = Editor::loaded();
    for n in 0..3000 {
        editor.post_command(json!({"command": "select", "ids": [format!("nobody {n}")]}));
        editor.post_command(json!({"command": "fly"}));
    }
    editor.frames(30);
    let messages = editor.take();
    let errors = Editor::all(&messages, "error");
    assert!(errors.len() <= 24 * 18, "{}", errors.len());
    let last = errors[errors.len() - 1]["message"].as_str().unwrap();
    assert!(last.contains("more errors"), "{last}");
}

#[test]
fn numbers_that_are_none_stay_out_of_the_messages() {
    let mut editor = Editor::loaded();
    editor.done(json!({"command": "select", "ids": [id(1)]}));
    let player = editor.entity("player");
    let nowhere = f32::NAN;
    editor
        .app
        .world
        .get::<&mut space3d_core::Transform>(player)
        .unwrap()
        .translation
        .x = nowhere;
    editor.frames(30);
    let everything = editor.everything();
    let position = Editor::last(&everything, "selection")["position"].as_array().unwrap();
    assert!(position.iter().all(Value::is_number), "{position:?}");
    for command in ["focus", "frame-all"] {
        editor.ask(json!({"command": command}));
        assert!(editor.camera().eye().is_finite(), "{command}");
    }
    editor.ask(json!({"command": "add", "kind": "cube", "at": [0.5, 0.5]}));
    let cube = editor.entity("Cube");
    assert!(editor.app.world.get::<&GlobalTransform>(cube).unwrap().0.is_finite());
}

#[test]
fn a_scene_that_is_loaded_a_hundred_times_is_there_once() {
    let mut editor = Editor::new();
    for _ in 0..100 {
        editor.post(json!({"type": "studio:load", "path": "assets/scene.ron", "text": LEVEL}));
    }
    editor.frames(130);
    let messages = editor.take();
    assert_eq!(Editor::all(&messages, "loaded").len(), 100);
    let everything = editor.everything();
    assert_eq!(Editor::last(&everything, "loaded")["entities"], 3);
}
