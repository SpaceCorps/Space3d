//! The list of entities, the selection, and what changes the tree.

use crate::{Editor, id, kinds};
use serde_json::{Value, json};
use space3d_core::hecs::Entity;
use space3d_core::{Name, Parent, Transform};
use space3d_level::RuntimeOnly;
use space3d_placement::Place;
use space3d_render::Visibility;
use space3d_scene::StableId;

/// A house that is turned, with a door that has a handle, and a tree beside it.
const HOUSE: &str = r#"(entities: [
    (id: "00000000-0000-0000-0000-000000000009", components: {
        "Name": "tree",
        "Transform": {"translation": [4.0, 0.0, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]},
        "MeshSource": {"Sphere": {"radius": 1.0, "sectors": 16, "stacks": 8}},
    }),
    (id: "00000000-0000-0000-0000-000000000005", components: {
        "Name": "house",
        "Transform": {"translation": [0.0, 1.0, 0.0], "rotation": [0.0, 0.7071068, 0.0, 0.7071068], "scale": [2.0, 2.0, 2.0]},
    }),
    (id: "00000000-0000-0000-0000-000000000003", components: {
        "Name": "door",
        "Parent": "00000000-0000-0000-0000-000000000005",
        "Transform": {"translation": [1.0, 0.0, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]},
        "MeshSource": {"Cube": {"size": 1.0}},
        "Visibility": "Hidden",
    }),
    (id: "00000000-0000-0000-0000-000000000001", components: {
        "Name": "handle",
        "Parent": "00000000-0000-0000-0000-000000000003",
        "Transform": {"translation": [0.0, 0.5, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [0.1, 0.1, 0.1]},
    }),
])"#;

fn names(messages: &[Value]) -> Vec<String> {
    let entities = Editor::last(messages, "entities")["entities"].as_array().unwrap();
    entities
        .iter()
        .map(|e| e["name"].as_str().unwrap().to_owned())
        .collect()
}

fn place(editor: &Editor, name: &str) -> Place {
    Place::of(&editor.app.world, editor.entity(name))
}

fn same_place(a: &Place, b: &Place) -> bool {
    a.matrix.abs_diff_eq(b.matrix, 1e-4)
}

#[test]
fn a_loaded_scene_is_listed_in_the_order_of_its_file() {
    let mut editor = Editor::new();
    editor.take();
    // (There is no such file here, which it tells once it knows.)
    let ball = r#"{"Sphere": {"radius": 1.0, "sectors": 16, "stacks": 8}}"#;
    editor.load(&HOUSE.replace(ball, r#"{"File": {"path": "assets/tree.glb"}}"#));
    editor.frames(20);
    let messages = editor.page.outbox.lock().unwrap().clone();
    let entity = |id: &str, name: &str, parent: Value, kind: &str, hidden: bool| json!({"id": id, "name": name, "parent": parent, "kind": kind, "hidden": hidden});
    assert_eq!(
        Editor::all(&messages, "entities")[0]["entities"],
        json!([
            entity(&id(9), "tree", json!(null), "model", false),
            entity(&id(5), "house", json!(null), "empty", false),
            entity(&id(3), "door", json!(id(5)), "mesh", true),
            entity(&id(1), "handle", json!(id(3)), "empty", false),
        ])
    );
    let told = kinds(&messages);
    assert_eq!(kinds(&messages)[0], "loaded");
    let error = editor.error_in_time();
    assert!(error.starts_with("assets/tree.glb: "), "{error}");
}

#[test]
fn the_first_id_is_the_primary_one() {
    let mut editor = Editor::with(HOUSE);
    let messages = editor.done(json!({"command": "select", "ids": [id(3), id(9), id(5), id(9)]}));
    let selection = Editor::last(&messages, "selection");
    assert_eq!(selection["ids"], json!([id(3), id(9), id(5)]));
    assert_eq!(selection["name"], "door");
    assert_eq!(selection["position"], json!([1.0, 0.0, 0.0]));
    let state = editor.app.resources.expect::<space3d_editor::EditorState>();
    assert_eq!(state.selected, Some(editor.entity("door")));

    let messages = editor.done(json!({"command": "select", "ids": []}));
    assert_eq!(Editor::last(&messages, "selection")["ids"], json!([]));
    assert_eq!(Editor::last(&messages, "inspect")["id"], json!(null));
}

#[test]
fn those_that_are_there_are_selected_and_the_others_reported() {
    let mut editor = Editor::with(HOUSE);
    let messages = editor.ask(json!({"command": "select", "ids": ["what", id(5), id(77)]}));
    assert_eq!(Editor::last(&messages, "selection")["ids"], json!([id(5)]));
    let error = Editor::last(&messages, "error")["message"].as_str().unwrap();
    assert!(error.contains("2 of the ids"), "{error}");

    // Nothing of it: what is selected stays.
    let messages = editor.ask(json!({"command": "select", "ids": [id(77)]}));
    assert!(Editor::all(&messages, "selection").is_empty());
    assert_eq!(Editor::all(&messages, "error").len(), 1);
}

#[test]
fn a_new_name_is_one_step_with_words() {
    let mut editor = Editor::with(HOUSE);
    let messages = editor.done(json!({"command": "rename", "id": id(5), "name": "  Big\nhouse "}));
    assert!(names(&messages).contains(&"Big house".to_owned()));
    assert_eq!(Editor::last(&messages, "state")["undo"], "Rename to Big house");
    let messages = editor.done(json!({"command": "undo"}));
    assert_eq!(names(&messages), ["tree", "house", "door", "handle"]);
    let state = Editor::last(&messages, "state");
    assert_eq!(
        (&state["undo"], &state["redo"]),
        (&json!(""), &json!("Rename to Big house"))
    );

    // The same name again is no edit.
    let messages = editor.done(json!({"command": "rename", "id": id(5), "name": "house"}));
    assert!(messages.is_empty(), "{messages:#?}");
    // An empty one takes it away, and it is still called something.
    let messages = editor.done(json!({"command": "rename", "id": id(5), "name": " "}));
    assert!(!names(&messages)[1].is_empty());
    assert!(!editor.save().contains("\"house\""));
}

#[test]
fn hiding_several_is_one_step() {
    let mut editor = Editor::with(HOUSE);
    let messages = editor.done(json!({"command": "hide", "ids": [id(5), id(3), id(9)], "hidden": true}));
    assert_eq!(Editor::last(&messages, "state")["undo"], "Hide 2 entities");
    assert_eq!(editor.listed("tree")["hidden"], true);
    assert_eq!(editor.component::<Visibility>("house"), Visibility::Hidden);
    editor.done(json!({"command": "undo"}));
    assert_eq!(editor.listed("tree")["hidden"], false);
    assert_eq!(editor.listed("door")["hidden"], true);
    assert!(!editor.has::<Visibility>("tree"), "as it was");

    let messages = editor.done(json!({"command": "hide", "ids": [id(3)], "hidden": false}));
    assert_eq!(Editor::last(&messages, "state")["undo"], "Show door");
    assert_eq!(editor.component::<Visibility>("door"), Visibility::Visible);
}

#[test]
fn what_goes_under_something_stays_where_it_is() {
    let mut editor = Editor::with(HOUSE);
    let (tree, handle) = (place(&editor, "tree"), place(&editor, "handle"));
    // The handle and the door that it is under: the door takes it along.
    let messages = editor.done(json!({"command": "parent", "ids": [id(9), id(3), id(1)], "parent": id(5)}));
    assert_eq!(Editor::last(&messages, "state")["undo"], "Put tree under house");
    assert_eq!(editor.listed("tree")["parent"], json!(id(5)));
    assert_eq!(editor.listed("handle")["parent"], json!(id(3)));
    assert!(same_place(&place(&editor, "tree"), &tree));

    let messages = editor.done(json!({"command": "parent", "ids": [id(1)], "parent": null}));
    assert_eq!(Editor::last(&messages, "state")["undo"], "Move handle to the top level");
    assert_eq!(editor.listed("handle")["parent"], json!(null));
    assert!(same_place(&place(&editor, "handle"), &handle));

    editor.done(json!({"command": "undo"}));
    editor.done(json!({"command": "undo"}));
    assert_eq!(editor.listed("tree")["parent"], json!(null));
    assert_eq!(
        editor.component::<Transform>("tree"),
        Transform::from_xyz(4.0, 0.0, 0.0)
    );
    assert_eq!(editor.state()["dirty"], false);
}

#[test]
fn nothing_goes_inside_itself() {
    let mut editor = Editor::with(HOUSE);
    let before = editor.save();
    for (ids, parent) in [
        (vec![id(5)], id(5)),
        (vec![id(5)], id(3)),
        (vec![id(5)], id(1)),
        // All or nothing.
        (vec![id(9), id(5)], id(1)),
    ] {
        let error = editor.refused(json!({"command": "parent", "ids": ids, "parent": parent}));
        assert!(error.contains("inside it"), "{error}");
    }
    editor.refused(json!({"command": "parent", "ids": [id(9)], "parent": id(70)}));
    editor.refused(json!({"command": "parent", "ids": [id(9), id(70)], "parent": id(5)}));
    assert_eq!(editor.save(), before);
    assert_eq!(editor.state()["canUndo"], false);
}

#[test]
fn deleting_takes_what_is_under_it_along_in_one_step() {
    let mut editor = Editor::with(HOUSE);
    let before = editor.save();
    editor.done(json!({"command": "select", "ids": [id(5), id(1), id(9)]}));
    let messages = editor.done(json!({"command": "delete"}));
    assert_eq!(names(&messages), [""; 0]);
    assert_eq!(Editor::last(&messages, "state")["undo"], "Delete 2 entities");
    assert_eq!(Editor::last(&messages, "selection")["ids"], json!([]));
    let messages = editor.done(json!({"command": "undo"}));
    assert_eq!(names(&messages), ["tree", "house", "door", "handle"]);
    assert_eq!(Editor::last(&messages, "state")["canUndo"], false);
    assert_eq!(editor.save(), before);
}

#[test]
fn copies_come_last_and_are_selected() {
    let mut editor = Editor::with(HOUSE);
    editor.done(json!({"command": "select", "ids": [id(9), id(3)]}));
    let messages = editor.done(json!({"command": "duplicate"}));
    let listed = names(&messages);
    assert_eq!(listed[..4], ["tree", "house", "door", "handle"]);
    assert_eq!(listed.len(), 7);
    assert_eq!(Editor::last(&messages, "selection")["ids"].as_array().unwrap().len(), 2);
    assert_eq!(Editor::last(&messages, "state")["undo"], "Duplicate 2 entities");
    let copy = editor.entity("door copy");
    assert_eq!(editor.app.world.get::<&Parent>(copy).unwrap().0, editor.entity("house"));
    editor.done(json!({"command": "undo"}));
    assert_eq!(names(&editor.everything()), ["tree", "house", "door", "handle"]);
}

#[test]
fn what_only_the_running_game_has_cannot_be_named() {
    let mut editor = Editor::with(HOUSE);
    let spark: Entity = editor.app.world.spawn((
        RuntimeOnly,
        Name("spark".into()),
        Transform::IDENTITY,
        StableId::from_u128(42),
    ));
    editor.frames(20);
    assert!(!names(&editor.everything()).contains(&"spark".to_owned()));
    editor.refused(json!({"command": "select", "ids": [id(42)]}));
    editor.refused(json!({"command": "rename", "id": id(42), "name": "x"}));
    assert_eq!(editor.app.world.get::<&Name>(spark).unwrap().0, "spark");
}

#[test]
fn entities_are_told_at_most_five_times_a_second() {
    let mut editor = Editor::with(HOUSE);
    for n in 0..60 {
        editor.post_command(json!({"command": "rename", "id": id(5), "name": format!("house {n}")}));
        editor.frames(1);
    }
    let messages = editor.take();
    let lists = Editor::all(&messages, "entities").len();
    assert!((4..=6).contains(&lists), "{lists}");
    editor.frames(20);
    assert_eq!(
        editor.listed("house 59")["id"],
        json!(id(5)),
        "and the last is not lost"
    );
}
