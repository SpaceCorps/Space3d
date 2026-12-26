use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use space3d_level::register_level_components;
use space3d_scene::{ComponentRegistry, Scene, SceneFormat};
use space3d_scene_loss::{Unknown, unknown};

/// Components of a game's own.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Spin {
    speed: f64,
    #[serde(alias = "turns_around")]
    around: [f32; 3],
    #[serde(skip_serializing_if = "Vec::is_empty")]
    sounds: Vec<Sound>,
    #[serde(skip_serializing_if = "is_usual")]
    grip: f32,
    /// Read from older files only.
    #[serde(skip_serializing)]
    angle: Option<f32>,
    /// Whatever the game likes.
    more: Value,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Sound {
    file: String,
}
/// Written in another shape than it was read.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(from = "Either", into = "[f32; 2]")]
struct Span([f32; 2]);
#[derive(Deserialize)]
#[serde(untagged)]
enum Either {
    Named { from: f32, to: f32 },
    Pair([f32; 2]),
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Mood {
    #[serde(deserialize_with = "mood")]
    now: String,
}

fn is_usual(grip: &f32) -> bool {
    *grip == 1.0
}

/// As the engine's own lists of names: what it does not know is the first one.
fn mood<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let word = String::deserialize(deserializer)?;
    Ok(match word.as_str() {
        "Angry" | "Cross" => "Angry",
        _ => "Calm",
    }
    .into())
}

impl From<Either> for Span {
    fn from(either: Either) -> Self {
        match either {
            Either::Named { from, to } => Self([from, to]),
            Either::Pair(pair) => Self(pair),
        }
    }
}

impl From<Span> for [f32; 2] {
    fn from(span: Span) -> Self {
        span.0
    }
}

fn registry() -> ComponentRegistry {
    let mut registry = ComponentRegistry::default();
    register_level_components(&mut registry);
    registry
        .register::<Spin>("Spin")
        .register::<Span>("Span")
        .register::<Mood>("Mood");
    registry
}

fn in_text(text: &str, format: SceneFormat) -> Option<Unknown> {
    let scene = Scene::from_bytes(text.as_bytes(), format).unwrap();
    unknown(text, format, &scene, &registry())
}

/// What is lost of a scene with one component on the second of two entities.
fn lost(component: &str, value: Value) -> Option<(String, String)> {
    let scene = json!({"entities": [
        {"id": "00000000-0000-0000-0000-000000000001", "components": {"Name": "first"}},
        {"id": "00000000-0000-0000-0000-000000000002", "components": {component: value}},
    ]});
    let found = in_text(&scene.to_string(), SceneFormat::Json)?;
    Some((found.at, found.what))
}

fn is(at: &str, what: &str) -> Option<(String, String)> {
    Some((at.into(), what.into()))
}

#[test]
fn a_field_that_nobody_reads_is_found_at_any_depth() {
    assert_eq!(lost("Spin", json!({"speed": 1, "axis": [0, 1, 0]})), is("Spin", "axis"));
    // Also when there is nothing in it: the newer code put it there.
    for blank in [json!(0), json!(null), json!(""), json!([]), json!({}), json!(false)] {
        assert_eq!(lost("Spin", json!({"axis": blank})), is("Spin", "axis"));
    }
    assert_eq!(
        lost("Spin", json!({"sounds": [{"file": "a"}, {"file": "b", "volume": 0.5}]})),
        is("Spin.sounds.1", "volume")
    );
    assert_eq!(
        lost("MeshSource", json!({"Cube": {"size": 1, "sides": 4}})),
        is("MeshSource.Cube", "sides")
    );
    assert_eq!(
        lost("PostProcess", json!({"bloom": {"enabled": true, "halo": 1}})),
        is("PostProcess.bloom", "halo")
    );
}

#[test]
fn what_is_left_out_or_spelled_another_way_is_no_loss() {
    for value in [
        json!({}),
        json!({"sounds": []}),
        json!({"grip": 1.0}),
        json!({"turns_around": [0, 1, 0]}),
        json!({"turns_around": [0, 0, 0]}),
        json!({"angle": 5}),
        json!({"angle": null}),
        json!({"more": {"anything": [1, {"at": "all"}]}}),
    ] {
        assert_eq!(lost("Spin", value.clone()), None, "{value}");
    }
    assert_eq!(lost("Span", json!({"from": 1, "to": 2})), None);
    assert_eq!(lost("Visibility", json!(true)), None, "as older scenes have it");
    assert_eq!(lost("CameraFrame", json!({})), None);
}

#[test]
fn a_word_that_is_taken_for_another_one_is_a_loss() {
    assert_eq!(lost("Mood", json!({"now": "Curious"})), is("Mood.now", "Curious"));
    assert_eq!(lost("Mood", json!({"now": "Cross"})), None, "an older word for it");
    assert_eq!(
        lost("PostProcess", json!({"tonemapper": "Filmic2030"})),
        is("PostProcess.tonemapper", "Filmic2030")
    );
}

#[test]
fn fields_beside_the_components_count_too() {
    let entity = r#"id: "00000000-0000-0000-0000-000000000001", components: {"Name": "a"}"#;
    assert_eq!(in_text(&format!("(entities: [({entity})])"), SceneFormat::Ron), None);
    let found = in_text(&format!("(entities: [({entity}, layer: 3)])"), SceneFormat::Ron).unwrap();
    assert_eq!((found.at.as_str(), found.what.as_str()), ("", "layer"));
    let found = in_text(
        &format!("(sky: (color: \"blue\"), entities: [({entity})])"),
        SceneFormat::Ron,
    );
    assert_eq!(found.unwrap().what, "sky");
    let found = in_text(r#"{"entities": [], "version": 2}"#, SceneFormat::Json);
    assert_eq!(found.unwrap().what, "version");
}

#[test]
fn references_to_other_entities_are_followed() {
    let first = "00000000-0000-0000-0000-000000000001";
    assert_eq!(lost("Parent", json!(first)), None);
    assert_eq!(lost("Parent", json!("00000000-0000-0000-0000-00000000000A")), None);
}

/// Every scene that comes with the engine.
#[test]
fn the_templates_lose_nothing() {
    for level in [
        include_str!("../../../space3d-cli/templates/basic/assets/scene.ron"),
        include_str!("../../../space3d-cli/templates/3d/assets/scene.ron"),
    ] {
        assert_eq!(in_text(level, SceneFormat::Ron), None);
    }
}

/// Thousands of things that leave the same out are looked at once.
#[test]
fn a_large_scene_does_not_take_long() {
    let entities: Vec<Value> = (0..5000)
        .map(|i| json!({"id": format!("00000000-0000-0000-0000-{i:012}"), "components": {"Spin": {"sounds": [], "grip": 1.0}}}))
        .collect();
    let since = std::time::Instant::now();
    let text = json!({"entities": entities}).to_string();
    assert_eq!(in_text(&text, SceneFormat::Json), None);
    assert!(since.elapsed().as_secs() < 20, "{:?}", since.elapsed());
}
