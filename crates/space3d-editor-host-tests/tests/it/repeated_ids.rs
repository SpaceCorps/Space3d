//! A file in which entities have the same id: someone copied one and left its id as it was.

use crate::{Editor, id};
use serde_json::{Value, json};
use space3d_core::Name;
use space3d_scene::{Scene, StableId};
use std::collections::HashSet;

/// Two trees with one id, and a nest that is in the tree with that id.
pub(crate) const TREES: &str = r#"(entities: [
    (id: "00000000-0000-0000-0000-000000000001", components: {"Name": "oak",
        "Transform": {"translation": [1.0, 0.0, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]}}),
    (id: "00000000-0000-0000-0000-000000000001", components: {"Name": "elm",
        "Transform": {"translation": [5.0, 0.0, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]}}),
    (id: "00000000-0000-0000-0000-000000000002", components: {"Name": "nest", "Parent": "00000000-0000-0000-0000-000000000001",
        "Transform": {"translation": [0.0, 2.0, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]}}),
])"#;

pub(crate) const SAYS: &str =
    "oak and elm had the same id (00000000-0000-0000-0000-000000000001), and the first has a new one now";

fn names(editor: &Editor) -> Vec<String> {
    let mut names: Vec<String> = editor.app.world.query::<&Name>().iter().map(|n| n.0.clone()).collect();
    names.retain(|name| ["oak", "elm", "nest"].contains(&name.as_str()));
    names.sort();
    names
}

fn select(editor: &mut Editor, names: &[&str]) {
    let ids: Vec<Value> = names.iter().map(|name| editor.listed(name)["id"].clone()).collect();
    editor.done(json!({"command": "select", "ids": ids}));
}

#[test]
fn it_loads_with_ids_of_their_own_and_says_so() {
    let mut editor = Editor::new();
    editor.take();
    editor.load(TREES);
    let messages = editor.take();
    assert_eq!(Editor::last(&messages, "loaded")["entities"], 3);
    let errors = Editor::all(&messages, "error");
    assert_eq!(errors.len(), 1, "{errors:#?}");
    assert_eq!(errors[0]["message"], format!("assets/scene.ron: {SAYS}"));
    let place = |kind: &str| messages.iter().position(|m| m["type"] == kind).unwrap();
    assert!(place("space3d:loaded") < place("space3d:error"), "the file did load");

    assert_ne!(editor.listed("oak")["id"], json!(id(1)));
    assert_eq!(editor.listed("elm")["id"], json!(id(1)));
    assert_eq!(
        editor.listed("nest")["parent"],
        json!(id(1)),
        "in the one it is in in the game"
    );

    // What is saved is in order, and in the order of the file.
    let text = editor.save();
    let scene = Scene::from_ron(&text).unwrap();
    let named: Vec<&Value> = scene.entities.iter().map(|e| &e.components["Name"]).collect();
    assert_eq!(named, ["oak", "elm", "nest"]);
    assert_eq!(
        scene.entities.iter().map(|e| e.id).collect::<HashSet<StableId>>().len(),
        3
    );
    editor.load(&text);
    assert!(Editor::all(&editor.take(), "error").is_empty());
    assert_eq!(editor.save(), text);
}

#[test]
fn delete_takes_the_one_that_is_selected_and_undo_brings_it_back() {
    for (which, left) in [
        (vec!["oak"], vec!["elm", "nest"]),
        (vec!["elm"], vec!["oak"]),
        (vec!["oak", "elm"], vec![]),
    ] {
        let mut editor = Editor::with(TREES);
        select(&mut editor, &which);
        editor.done(json!({"command": "delete"}));
        assert_eq!(names(&editor), left, "without {which:?}");
        editor.done(json!({"command": "undo"}));
        assert_eq!(names(&editor), ["elm", "nest", "oak"], "{which:?} back");
        assert_eq!((editor.x_of("oak"), editor.x_of("elm")), (1.0, 5.0));
    }
}

#[test]
fn a_change_is_made_to_the_one_that_is_selected() {
    for (which, other) in [("oak", "elm"), ("elm", "oak")] {
        let mut editor = Editor::with(TREES);
        let before = (editor.x_of(which), editor.x_of(other));
        let one = editor.listed(which)["id"].clone();
        editor.done(json!({"command": "set", "ids": [one], "component": "Transform",
            "path": ["translation", 0], "value": 9.0, "final": true}));
        assert_eq!((editor.x_of(which), editor.x_of(other)), (9.0, before.1));
        editor.done(json!({"command": "undo"}));
        assert_eq!((editor.x_of(which), editor.x_of(other)), before);
        editor.done(json!({"command": "rename", "id": one, "name": "pine"}));
        editor.entity("pine");
        editor.entity(other);
    }
}
