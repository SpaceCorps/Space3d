use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use space3d_component_values::{Components, accept, accept_all, differences, pointer, put, starting_value};
use space3d_level::register_level_components;
use space3d_scene::ComponentRegistry;

/// Components of a game's own.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Spin {
    speed: f64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    sounds: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Coin;
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Health(f32);
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Door {
    key: String,
}

fn registry() -> ComponentRegistry {
    let mut registry = ComponentRegistry::default();
    register_level_components(&mut registry);
    registry
        .register::<Spin>("Spin")
        .register::<Coin>("Coin")
        .register::<Health>("Health")
        .register::<Door>("Door");
    registry
}

fn path(steps: &[&str]) -> Vec<String> {
    steps.iter().map(|step| step.to_string()).collect()
}

fn transform() -> Value {
    json!({"translation": [1.0, 2.0, 3.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]})
}

#[test]
fn put_changes_only_what_the_path_leads_to() {
    let mut value = transform();
    put(&mut value, &path(&["translation", "1"]), json!(5.0)).unwrap();
    assert_eq!(value["translation"], json!([1.0, 5.0, 3.0]));
    put(&mut value, &path(&["scale"]), json!([2.0, 2.0, 2.0])).unwrap();
    assert_eq!(value["scale"], json!([2.0, 2.0, 2.0]));
    assert_eq!(value["rotation"], transform()["rotation"]);
    put(&mut value, &[], json!("all of it")).unwrap();
    assert_eq!(value, json!("all of it"));

    let mut tags = json!(["a"]);
    put(&mut tags, &path(&["1"]), json!("b")).unwrap();
    assert_eq!(tags, json!(["a", "b"]), "the place after the last one appends");
}

#[test]
fn a_path_that_leads_nowhere_changes_nothing() {
    for steps in [
        &["rotation", "9"][..],
        &["rotation", "-1"],
        &["rotation", "x"],
        &["translation", "0", "deeper"],
        &["nowhere", "0"],
        &["translation", "18446744073709551616"],
        &["", ""],
    ] {
        let mut value = transform();
        assert!(put(&mut value, &path(steps), json!(1)).is_err(), "{steps:?}");
        assert_eq!(value, transform(), "{steps:?}");
    }
    assert!(put(&mut json!(null), &path(&["0"]), json!(1)).is_err());
}

#[test]
fn what_is_accepted_is_what_a_scene_file_would_hold() {
    let registry = registry();
    // What is left out is filled in.
    let material = json!({"base_color": [1, 0.5, 0, 1], "metallic": 0, "roughness": 0.25, "emissive": [0, 0, 0]});
    let accepted = accept(&registry, "Material", &material).unwrap();
    assert_eq!(accepted["roughness"], json!(0.25));
    assert_eq!(accepted["blend"], json!("Opaque"));
    let cube = json!({"Cube": {"size": 2}});
    assert_eq!(
        accept(&registry, "MeshSource", &cube).unwrap(),
        json!({"Cube": {"size": 2.0}})
    );
    assert_eq!(accept(&registry, "Tags", &json!([])).unwrap(), json!([]));
    assert_eq!(accept(&registry, "Name", &json!("box")).unwrap(), json!("box"));
    // Degrees go through radians, and are still what was asked for.
    let camera = json!({"projection": {"Perspective": {"fov_y_degrees": 47.3, "near": 0.1, "far": 500}},
        "clear_color": null, "active": true});
    accept(&registry, "Camera3d", &camera).unwrap();
}

#[test]
fn what_the_engine_would_not_take_is_refused() {
    let registry = registry();
    let with = |name: &str, steps: &[&str], value: Value| {
        let mut whole = starting_value(&registry, name).unwrap();
        put(&mut whole, &path(steps), value).unwrap();
        accept(&registry, name, &whole)
    };
    for (name, steps, value) in [
        ("Transform", &["translation"][..], json!("up")),
        ("Transform", &["translation"], json!([1, 2])),
        ("Transform", &["translation", "0"], json!(null)),
        ("Transform", &["translation", "0"], json!(1e308)),
        ("Transform", &["translation", "0"], json!(-1e39)),
        ("Transform", &["translation", "3"], json!(1)),
        ("Transform", &["rotation"], json!([0, 0, 0, 0])),
        ("Transform", &["skew"], json!(1)),
        ("Transform", &[], json!({})),
        ("Transform", &[], json!([])),
        ("Material", &["blend"], json!("Opaqe")),
        ("Material", &["roughness"], json!({"a": 1})),
        ("Material", &["render_order"], json!(1_000_000)),
        ("Material", &["unlit"], json!("yes")),
        ("MeshSource", &["Cube", "sides"], json!(4)),
        ("MeshSource", &[], json!({"Pyramid": {"size": 1}})),
        ("MeshSource", &[], json!({"Cube": {"size": 1}, "Plane": {"size": 1}})),
        ("CameraFrame", &["hdr"], json!("Hdr")),
        ("PostProcess", &["tonemapper"], json!("none of these")),
        ("Visibility", &[], json!("Sometimes")),
        ("Tags", &[], json!([1, 2])),
        ("Tags", &[], json!("player")),
        ("Name", &[], json!(7)),
    ] {
        let result = with(name, steps, value.clone());
        assert!(result.is_err(), "{name} {steps:?} {value}: {result:?}");
    }
    for name in ["Nothing", "", "StableId", "GlobalTransform", "Mesh3d"] {
        assert!(accept(&registry, name, &json!({})).is_err(), "{name}");
    }
}

#[test]
fn a_refusal_says_what_and_where_but_not_a_whole_mesh() {
    let registry = registry();
    let mut transform = transform();
    put(&mut transform, &path(&["translation", "0"]), json!(1e300)).unwrap();
    let why = accept(&registry, "Transform", &transform).unwrap_err();
    assert_eq!(why, format!("Transform.translation.0 cannot be {}", json!(1e300)));
    let long = json!({"base_color": [1, 1, 1, 1], "metallic": 0, "roughness": 0, "emissive": [0, 0, 0],
        "blend": "Opaque", "x": "y".repeat(100_000)});
    let why = accept(&registry, "Material", &long).unwrap_err();
    assert!(
        why.starts_with("Material.x cannot be \"yyy") && why.len() < 200,
        "{why}"
    );
}

#[test]
fn rotations_get_a_length_of_one() {
    let registry = registry();
    let mut value = transform();
    put(&mut value, &path(&["rotation"]), json!([0.0, 2.0, 0.0, 0.0])).unwrap();
    let accepted = accept(&registry, "Transform", &value).unwrap();
    assert_eq!(accepted["rotation"], json!([0.0, 1.0, 0.0, 0.0]));
}

#[test]
fn one_refusal_refuses_them_all() {
    let registry = registry();
    let good = json!({"Cube": {"size": 1}});
    let all = accept_all(&registry, "MeshSource", &[good.clone(), json!({"Plane": {"size": 3}})]).unwrap();
    assert_eq!(all, [json!({"Cube": {"size": 1.0}}), json!({"Plane": {"size": 3.0}})]);
    assert!(accept_all(&registry, "MeshSource", &[good, json!("cube")]).is_err());
    assert_eq!(accept_all(&registry, "MeshSource", &[]).unwrap(), Vec::<Value>::new());
}

#[test]
fn a_games_own_components_are_checked_too() {
    let registry = registry();
    let spin = accept(&registry, "Spin", &json!({"speed": 0.1})).unwrap();
    assert_eq!(spin, json!({"speed": 0.1}), "64 bits stay 64 bits");
    // Empty, so it is not written: that is no refusal.
    accept(&registry, "Spin", &json!({"speed": 1, "sounds": []})).unwrap();
    assert!(accept(&registry, "Spin", &json!({"sped": 1})).is_err());
}

#[test]
fn a_new_component_starts_with_something_the_engine_takes() {
    let registry = registry();
    for name in registry.names().filter(|name| registry.is_serializable(name)) {
        let start = starting_value(&registry, name);
        if ["Parent", "Door", "PrefabInstance"].contains(&name) {
            assert_eq!(start, None, "{name}");
            continue;
        }
        let start = start.unwrap_or_else(|| panic!("{name} has nothing to start with"));
        assert_eq!(accept(&registry, name, &start).as_ref(), Ok(&start), "{name}");
    }
    assert_eq!(starting_value(&registry, "Coin"), Some(json!(null)));
    assert_eq!(starting_value(&registry, "Spin"), Some(json!({"speed": 0.0})));
    assert_eq!(starting_value(&registry, "Health"), Some(json!(0.0)));
    assert_eq!(starting_value(&registry, "TextureSource"), Some(json!({"path": ""})));
    assert_eq!(starting_value(&registry, "Mesh3d"), None, "not in scene files");
    assert_eq!(starting_value(&registry, "nothing like it"), None);
}

fn components(values: &[(&str, Value)]) -> Components {
    values
        .iter()
        .map(|(name, value)| (name.to_string(), value.clone()))
        .collect()
}

#[test]
fn differences_are_named_down_to_the_value() {
    let mut moved = transform();
    moved["translation"][0] = json!(9.0);
    moved["scale"][2] = json!(9.0);
    let first = components(&[("Transform", transform()), ("Name", json!("a")), ("Tags", json!(["x"]))]);
    let second = components(&[("Transform", moved), ("Name", json!("a"))]);
    let mut found = differences(&first, &[second]);
    found.sort();
    assert_eq!(
        found,
        ["/Transform/scale/2", "/Transform/translation/0"],
        "a component that not all have is no difference"
    );
    assert!(differences(&first, &[]).is_empty());
    assert!(differences(&first, &[first.clone(), first.clone()]).is_empty());
}

#[test]
fn values_of_another_shape_differ_as_a_whole() {
    let differ = |a: Value, b: Value| differences(&components(&[("C", a)]), &[components(&[("C", b)])]);
    let cube = json!({"Cube": {"size": 1.0}});
    assert_eq!(differ(cube.clone(), json!({"Plane": {"size": 1.0}})), ["/C"]);
    assert_eq!(differ(cube, json!({"Cube": {"size": 2.0}})), ["/C/Cube/size"]);
    assert_eq!(
        differ(json!({"viewport": null}), json!({"viewport": [0, 0]})),
        ["/C/viewport"]
    );
    assert_eq!(differ(json!(["a"]), json!(["a", "b"])), ["/C"]);
    let points = |last: f32| Value::from((0..500).map(|i| if i == 499 { last } else { 0.0 }).collect::<Vec<_>>());
    assert_eq!(differ(points(1.0), points(2.0)), ["/C"], "a long list is one value");
}

#[test]
fn pointers_escape_their_steps() {
    assert_eq!(pointer(["a/b", "c~d", "0"]), "/a~1b/c~0d/0");
    let own = |x: i32| components(&[("my/Own~One", json!({"a/b": x}))]);
    assert_eq!(differences(&own(1), &[own(2)]), ["/my~1Own~0One/a~1b"]);
}
