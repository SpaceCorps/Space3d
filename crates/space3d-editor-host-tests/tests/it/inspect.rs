//! What the inspector shows, and setting values.

use crate::{Editor, LEVEL, component_of, id};
use serde_json::{Value, json};
use space3d_core::{Name, Transform};
use space3d_level::{MeshSource, Tags, TextureSource};
use space3d_render::{Material, Mesh3d, PointLight};
use space3d_scene::{Scene, SceneFormat};

fn set(ids: Value, component: &str, path: Value, value: Value, last: bool) -> Value {
    json!({"command": "set", "ids": ids, "component": component, "path": path, "value": value, "final": last})
}

/// The same file with another cube and a ball.
fn shapes() -> String {
    let more = r#"
    (id: "00000000-0000-0000-0000-000000000004", components: {
        "Name": "crate",
        "Transform": {"translation": [3.0, 0.5, 0.1], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]},
        "MeshSource": {"Cube": {"size": 2.0}},
        "Material": {"base_color": [0.8, 0.8, 0.8, 1.0], "metallic": 0.0, "roughness": 0.32, "emissive": [0.0, 0.0, 0.0], "unlit": false, "double_sided": false},
    }),
    (id: "00000000-0000-0000-0000-000000000005", components: {
        "Name": "ball",
        "Transform": {"translation": [3.0, 0.5, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]},
        "MeshSource": {"Sphere": {"radius": 0.5, "sectors": 16, "stacks": 8}},
    }),
])"#;
    format!("{}{more}", LEVEL.trim_end().strip_suffix("])").unwrap())
}

#[test]
fn the_values_are_those_of_the_file() {
    let mut editor = Editor::with(&shapes());
    let messages = editor.done(json!({"command": "select", "ids": [id(4)]}));
    let inspect = Editor::last(&messages, "inspect");
    assert_eq!((&inspect["id"], &inspect["count"]), (&json!(id(4)), &json!(1)));
    assert_eq!(inspect["mixed"], json!([]));
    assert_eq!(component_of(inspect, "Material")["value"]["roughness"], json!(0.32));
    assert_eq!(
        component_of(inspect, "Transform")["value"]["translation"],
        json!([3.0, 0.5, 0.1])
    );

    let text = editor.save();
    let scene = Scene::from_bytes(text.as_bytes(), SceneFormat::from_path("scene.ron")).unwrap();
    let saved = scene.entities.iter().find(|e| e.id.to_string() == id(4)).unwrap();
    let told = inspect["components"].as_array().unwrap();
    assert_eq!(told.len(), saved.components.len());
    for component in told {
        let name = component["name"].as_str().unwrap();
        assert_eq!(component["value"], saved.components[name], "{name}");
    }
    let fixed: Vec<&str> = told
        .iter()
        .filter(|c| c["fixed"] == true)
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(fixed, ["Material", "Name", "Transform"]);
    let addable = inspect["addable"].as_array().unwrap();
    assert!(
        addable.contains(&json!("PointLight")) && addable.contains(&json!("TextureSource")),
        "{addable:?}"
    );
    for not in ["Material", "Name", "Parent", "Visibility"] {
        assert!(!addable.contains(&json!(not)), "{not}");
    }
}

#[test]
fn several_show_what_all_of_them_have_and_where_they_differ() {
    let mut editor = Editor::with(&shapes());
    let messages = editor.done(json!({"command": "select", "ids": [id(4), id(5)]}));
    let inspect = Editor::last(&messages, "inspect");
    assert_eq!((&inspect["id"], &inspect["count"]), (&json!(id(4)), &json!(2)));
    let mixed = inspect["mixed"].as_array().unwrap();
    for differs in ["/Name", "/Transform/translation/2", "/MeshSource"] {
        assert!(mixed.contains(&json!(differs)), "{differs} in {mixed:?}");
    }
    assert!(!mixed.contains(&json!("/Transform/translation/0")));
    let values = inspect["values"].as_object().unwrap();
    assert_eq!(values.len(), mixed.len());
    assert_eq!(values["/Name"], json!(["crate", "ball"]));
    assert_eq!(values["/Transform/translation/2"], json!([0.1, 0.0]));
    assert_eq!(values["/MeshSource"][0], json!({"Cube": {"size": 2.0}}));

    let messages = editor.done(json!({"command": "select", "ids": [id(4), id(2)]}));
    let inspect = Editor::last(&messages, "inspect");
    assert_eq!(component_of(inspect, "MeshSource"), Value::Null, "the sun has none");
    assert_eq!(
        component_of(inspect, "DirectionalLight"),
        Value::Null,
        "the crate has none"
    );
    assert!(inspect["addable"].as_array().unwrap().contains(&json!("MeshSource")));
}

#[test]
fn a_drag_is_one_step_for_all_of_them() {
    let mut editor = Editor::with(&shapes());
    let before = editor.save();
    editor.done(json!({"command": "select", "ids": [id(4), id(5)]}));
    let ids = json!([id(4), id(5)]);
    for n in 1..=30 {
        let last = n == 30;
        editor.post_command(set(ids.clone(), "Transform", json!(["translation", 0]), json!(n), last));
        editor.frames(1);
    }
    let messages = editor.take();
    let told = Editor::all(&messages, "inspect").len();
    assert!((5..=12).contains(&told), "{told} in half a second");
    assert_eq!((editor.x_of("crate"), editor.x_of("ball")), (30.0, 30.0));
    assert_eq!(editor.value("Transform")["translation"], json!([30.0, 0.5, 0.1]));
    assert_eq!(editor.state()["undo"], "Move 2 entities");
    editor.done(json!({"command": "undo"}));
    assert_eq!(editor.state()["canUndo"], false);
    assert_eq!(editor.save(), before);
    editor.done(json!({"command": "redo"}));
    assert_eq!((editor.x_of("crate"), editor.x_of("ball")), (30.0, 30.0));

    // Two that are final are two steps.
    for x in [1, 2] {
        editor.done(set(ids.clone(), "Transform", json!(["translation", 0]), json!(x), true));
    }
    editor.done(json!({"command": "undo"}));
    assert_eq!(editor.x_of("crate"), 1.0);
}

#[test]
fn values_are_told_in_the_order_of_the_selection() {
    let mut editor = Editor::with(&shapes());
    for ids in [json!([id(5), id(4), id(1)]), json!([id(1), id(5), id(4)])] {
        let messages = editor.done(json!({"command": "select", "ids": ids}));
        assert_eq!(Editor::last(&messages, "selection")["ids"], ids);
        let of = |n: u32| match n {
            1 => json!("player"),
            4 => json!("crate"),
            _ => json!("ball"),
        };
        let numbers = ids.as_array().unwrap().iter();
        let names: Vec<Value> = numbers
            .map(|one| of(one.as_str().unwrap()[35..].parse().unwrap()))
            .collect();
        assert_eq!(Editor::last(&messages, "inspect")["values"]["/Name"], json!(names));
    }
    // One alone has no differences, and of very many they are not told.
    let messages = editor.done(json!({"command": "select", "ids": [id(4)]}));
    assert!(Editor::last(&messages, "inspect").get("values").is_none());
    let things: String = (10..211)
        .map(|n| format!(r#"(id: "{}", components: {{"Name": "{n}"}}),"#, id(n)))
        .collect();
    let mut editor = Editor::with(&format!("(entities: [{things}])"));
    let ids: Vec<String> = (10..211).map(id).collect();
    let messages = editor.done(json!({"command": "select", "ids": ids}));
    let inspect = Editor::last(&messages, "inspect");
    assert_eq!((&inspect["count"], &inspect["mixed"]), (&json!(201), &json!(["/Name"])));
    assert!(inspect.get("values").is_none());
    let messages = editor.done(json!({"command": "select", "ids": ids[1..]}));
    let values = &Editor::last(&messages, "inspect")["values"]["/Name"];
    assert_eq!(values.as_array().unwrap().len(), 200);
}

fn set_each(component: &str, path: Value, values: Value, last: bool) -> Value {
    json!({"command": "set-each", "component": component, "path": path, "values": values, "final": last})
}

#[test]
fn each_of_them_gets_its_own_value_in_one_step() {
    let mut editor = Editor::with(&shapes());
    editor.done(json!({"command": "add-component", "ids": [id(5)], "component": "Material"}));
    editor.done(set(
        json!([id(5)]),
        "Material",
        json!(["base_color"]),
        json!([1, 1, 1, 0.5]),
        true,
    ));
    let before = editor.save();
    // A colour for both, and each keeps its opacity.
    for n in 1..=10 {
        let red = f64::from(n) / 10.0;
        let values = json!([{"id": id(4), "value": [red, 0, 0, 1]}, {"id": id(5), "value": [red, 0, 0, 0.5]}]);
        editor.post_command(set_each("Material", json!(["base_color"]), values, n == 10));
        editor.frames(1);
    }
    let color = |editor: &Editor, name: &str| editor.component::<Material>(name).base_color.to_array();
    assert_eq!(color(&editor, "crate"), [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(color(&editor, "ball"), [1.0, 0.0, 0.0, 0.5]);
    assert_eq!(editor.state()["undo"], "Set base color of 2 entities");
    editor.done(json!({"command": "undo"}));
    assert_eq!(editor.save(), before);
    editor.done(json!({"command": "redo"}));
    assert_eq!(color(&editor, "ball"), [1.0, 0.0, 0.0, 0.5]);

    // Two that are final are two steps, and names are cleaned as those of `set`.
    let names = |a: &str, b: &str| json!([{"id": id(4), "value": a}, {"id": id(5), "value": b}]);
    editor.done(set_each("Name", json!([]), names(" box ", "marble"), true));
    editor.done(set_each("Name", json!([]), names("lid", ""), true));
    editor.entity("lid");
    assert_eq!(editor.app.world.query::<&Name>().iter().count(), 4, "the ball has none");
    editor.done(json!({"command": "undo"}));
    editor.entity("box");
    editor.entity("marble");
}

#[test]
fn values_for_each_are_all_set_or_none() {
    let mut editor = Editor::with(&shapes());
    let before = editor.save();
    let path = json!(["translation", 0]);
    for (component, values) in [
        (
            "Transform",
            json!([{"id": id(4), "value": 1}, {"id": id(5), "value": "far"}]),
        ),
        (
            "Transform",
            json!([{"id": id(4), "value": 1}, {"id": id(99), "value": 2}]),
        ),
        (
            "Transform",
            json!([{"id": id(4), "value": 1}, {"id": id(4), "value": 2}]),
        ),
        (
            "Material",
            json!([{"id": id(4), "value": 1}, {"id": id(5), "value": 1}]),
        ),
    ] {
        editor.refused(set_each(component, path.clone(), values, true));
    }
    editor.done(set_each("Transform", path, json!([]), true));
    assert_eq!(editor.save(), before);
    assert_eq!(editor.state()["canUndo"], false);
}

#[test]
fn another_value_or_another_thing_ends_a_drag() {
    let mut editor = Editor::with(&shapes());
    editor.done(set(json!([id(4)]), "Transform", json!(["scale", 1]), json!(2), false));
    editor.done(set(json!([id(4)]), "Transform", json!(["scale", 2]), json!(3), false));
    editor.done(json!({"command": "rename", "id": id(5), "name": "marble"}));
    editor.done(set(json!([id(4)]), "Transform", json!(["scale", 2]), json!(4), true));
    for undone in ["Scale crate", "Rename to marble", "Scale crate", "Scale crate"] {
        assert_eq!(editor.state()["undo"], undone);
        editor.done(json!({"command": "undo"}));
    }
    assert_eq!(editor.state()["canUndo"], false);
}

#[test]
fn steps_have_words() {
    let mut editor = Editor::with(&shapes());
    let one = || json!([id(4)]);
    for (command, undo) in [
        (
            set(one(), "Material", json!(["base_color", 0]), json!(0.5), true),
            "Set base color of crate",
        ),
        (
            set(one(), "MeshSource", json!(["Cube", "size"]), json!(3), true),
            "Set size of crate",
        ),
        (
            set(one(), "Transform", json!(["rotation"]), json!([0, 1, 0, 0]), true),
            "Rotate crate",
        ),
        (set(one(), "Tags", json!([]), json!(["box"]), true), "Set tags of crate"),
        (set(one(), "Visibility", json!([]), json!("Hidden"), true), "Hide crate"),
        (
            json!({"command": "add-component", "ids": [id(4)], "component": "PointLight"}),
            "Add point light to crate",
        ),
        (
            json!({"command": "remove-component", "ids": [id(4)], "component": "Tags"}),
            "Remove tags from crate",
        ),
        (set(one(), "Name", json!([]), json!("box"), true), "Rename to box"),
    ] {
        let messages = editor.done(command);
        assert_eq!(Editor::last(&messages, "state")["undo"], undo);
    }
    assert_eq!(editor.component::<MeshSource>("box"), MeshSource::Cube { size: 3.0 });
    assert_eq!(editor.component::<Material>("box").base_color.x, 0.5);
}

#[test]
fn a_value_that_cannot_be_read_is_refused_and_the_old_one_stays() {
    let mut editor = Editor::with(&shapes());
    let before = editor.save();
    for (component, path, value) in [
        ("Transform", json!(["translation", 0]), json!("far")),
        ("Transform", json!(["translation", 0]), json!(null)),
        ("Transform", json!(["translation", 0]), json!(1e300)),
        ("Transform", json!(["translation", 7]), json!(1)),
        ("Transform", json!(["translation"]), json!([1, 2])),
        ("Transform", json!(["rotation"]), json!([0, 0, 0, 0])),
        ("Transform", json!(["wobble"]), json!(1)),
        ("Transform", json!([]), json!("here")),
        ("Material", json!(["blend"]), json!("Sideways")),
        ("MeshSource", json!([]), json!({"Pyramid": {"size": 1}})),
        ("Visibility", json!([]), json!("Perhaps")),
        ("PointLight", json!(["range"]), json!(3)),
        ("Parent", json!([]), json!(id(1))),
        ("Mesh3d", json!([]), json!(1)),
        ("Nonsense", json!([]), json!(1)),
        ("Name", json!([]), json!(7)),
    ] {
        let error = editor.refused(set(json!([id(4)]), component, path.clone(), value.clone(), true));
        assert!(!error.is_empty(), "{component} {path} {value}");
    }
    // All or nothing: one of them has no such mesh.
    editor.refused(set(
        json!([id(4), id(5)]),
        "MeshSource",
        json!(["Cube", "size"]),
        json!(4),
        true,
    ));
    editor.refused(set(
        json!([id(4), id(66)]),
        "Transform",
        json!(["scale", 0]),
        json!(4),
        true,
    ));
    assert_eq!(editor.save(), before);
    assert_eq!(editor.state()["canUndo"], false);
}

#[test]
fn a_refused_value_does_not_break_a_drag() {
    let mut editor = Editor::with(&shapes());
    let x = |value: Value, last| set(json!([id(4)]), "Transform", json!(["translation", 0]), value, last);
    editor.done(x(json!(5), false));
    editor.refused(x(json!("?"), false));
    editor.done(x(json!(6), false));
    editor.refused(x(json!("?"), true));
    assert_eq!(editor.x_of("crate"), 6.0);
    editor.done(json!({"command": "undo"}));
    assert_eq!(editor.x_of("crate"), 3.0);
}

#[test]
fn components_are_added_and_removed() {
    let mut editor = Editor::with(&shapes());
    let before = editor.save();
    editor.done(json!({"command": "select", "ids": [id(2)]}));
    let messages = editor.done(json!({"command": "add-component", "ids": [id(2)], "component": "MeshSource"}));
    let inspect = Editor::last(&messages, "inspect");
    assert_eq!(
        component_of(inspect, "MeshSource")["value"],
        json!({"Cube": {"size": 1.0}})
    );
    assert_eq!(component_of(inspect, "Material")["fixed"], true);
    assert!(editor.has::<Mesh3d>("sun"));
    editor.done(json!({"command": "undo"}));
    assert_eq!(editor.save(), before, "the material went with it");
    assert!(!editor.has::<Mesh3d>("sun"));

    editor.done(json!({"command": "remove-component", "ids": [id(1)], "component": "MeshSource"}));
    assert!(!editor.has::<Mesh3d>("player"), "nothing is drawn any more");
    editor.done(json!({"command": "undo"}));
    assert!(editor.has::<Mesh3d>("player"));

    for component in ["Name", "Transform", "Parent", "Nonsense", "PointLight"] {
        editor.refused(json!({"command": "remove-component", "ids": [id(1)], "component": component}));
    }
    editor.refused(json!({"command": "remove-component", "ids": [id(4)], "component": "Material"}));
    for component in ["Transform", "Parent", "Nonsense", "Mesh3d"] {
        editor.refused(json!({"command": "add-component", "ids": [id(1)], "component": component}));
    }
    assert_eq!(editor.save(), before);
}

/// The inspector's picture field: it adds the component, and says which picture right after.
#[test]
fn a_picture_is_one_step() {
    let mut editor = Editor::with(&shapes());
    let before = editor.save();
    editor.post_command(json!({"command": "add-component", "ids": [id(2)], "component": "TextureSource"}));
    editor.post_command(set(
        json!([id(2)]),
        "TextureSource",
        json!([]),
        json!({"path": "assets/sky.png"}),
        true,
    ));
    // (There is no such file here.)
    let error = editor.error_in_time();
    assert!(error.starts_with("assets/sky.png: "), "{error}");
    assert_eq!(editor.component::<TextureSource>("sun").path, "assets/sky.png");
    assert_eq!(editor.state()["undo"], "Add texture source to sun");
    editor.done(json!({"command": "undo"}));
    assert_eq!(editor.state()["canUndo"], false);
    assert_eq!(editor.save(), before);
    editor.ask(json!({"command": "redo"}));
    assert_eq!(editor.component::<TextureSource>("sun").path, "assets/sky.png");
    assert!(editor.has::<Material>("sun"));
}

/// The inspector's reset of a component that it does not know.
#[test]
fn removing_and_adding_at_once_is_a_reset() {
    let mut editor = Editor::with(&shapes());
    editor.done(set(json!([id(1)]), "Tags", json!([1]), json!("fast"), true));
    editor.post_command(json!({"command": "remove-component", "ids": [id(1)], "component": "Tags"}));
    editor.done(json!({"command": "add-component", "ids": [id(1)], "component": "Tags"}));
    assert_eq!(editor.state()["undo"], "Reset tags of player");
    assert!(!editor.component::<Tags>("player").has("fast"));
    editor.done(json!({"command": "undo"}));
    assert!(editor.component::<Tags>("player").has("fast"));
}

#[test]
fn while_the_game_runs_its_values_are_shown_and_none_is_set() {
    let mut editor = Editor::with(&shapes());
    editor.done(json!({"command": "select", "ids": [id(1)]}));
    editor.command("play");
    editor.quiet();
    editor.frames(60);
    let messages = editor.take();
    let told = Editor::all(&messages, "inspect");
    assert!((15..=21).contains(&told.len()), "{}", told.len());
    let x = |inspect: &Value| {
        component_of(inspect, "Transform")["value"]["translation"][0]
            .as_f64()
            .unwrap()
    };
    assert!(x(told[told.len() - 1]) > x(told[0]));
    assert!(
        Editor::all(&messages, "selection").is_empty(),
        "the position would be a message a frame"
    );

    for command in [
        set(json!([id(4)]), "Transform", json!(["scale", 0]), json!(4), true),
        json!({"command": "add-component", "ids": [id(4)], "component": "PointLight"}),
        json!({"command": "remove-component", "ids": [id(1)], "component": "Tags"}),
        json!({"command": "rename", "id": id(4), "name": "x"}),
        json!({"command": "hide", "ids": [id(4)], "hidden": true}),
        json!({"command": "parent", "ids": [id(4)], "parent": null}),
        json!({"command": "add", "kind": "cube"}),
        json!({"command": "delete"}),
        json!({"command": "duplicate"}),
        json!({"command": "undo"}),
        json!({"command": "redo"}),
    ] {
        let error = editor.refused(command.clone());
        assert!(error.starts_with("Stop the game first"), "{command}: {error}");
    }
    editor.command("stop");
    assert_eq!(editor.component::<Name>("crate").0, "crate");
    assert!(!editor.has::<PointLight>("crate"));
    assert_eq!(editor.component::<Transform>("crate").scale.x, 1.0);
    assert_eq!(editor.state()["dirty"], false);
}
