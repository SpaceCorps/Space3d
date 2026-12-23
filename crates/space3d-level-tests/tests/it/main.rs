use serde::{Deserialize, Serialize};
use space3d_core::glam::Vec4;
use space3d_core::hecs::{Entity, World};
use space3d_core::{Name, Resources, SystemCtx, Transform};
use space3d_level::{
    MeshSource, RuntimeOnly, Tags, changed_tags, load_level, names, register_level_components, shorten_floats,
};
use space3d_render::{Camera3d, Material, Mesh3d, Projection, RenderAssets, Visibility};
use space3d_scene::{ComponentRegistry, Scene, SceneError, StableId, save_world};

const LEVEL: &str = r#"(entities: [
    (id: "00000000-0000-0000-0000-000000000001", components: {
        "Name": "player",
        "Tags": ["player", "spin:1.5"],
        "Transform": {"translation": [0.0, 0.5, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]},
        "MeshSource": {"Cube": {"size": 1.0}},
    }),
    (id: "00000000-0000-0000-0000-000000000002", components: {
        "Name": "marker",
        "Parent": "00000000-0000-0000-0000-000000000001",
    }),
])"#;

/// Load `level` into a fresh world (with render assets when `render`).
fn load(level: &str, render: bool) -> (World, Result<Vec<Entity>, SceneError>) {
    let mut world = World::new();
    let mut resources = Resources::default();
    if render {
        resources.insert(RenderAssets::default());
    }
    let loaded = load_level(
        &mut SystemCtx {
            world: &mut world,
            resources: &mut resources,
        },
        level,
    );
    (world, loaded)
}

#[test]
fn a_level_spawns_in_file_order_with_meshes_and_tags() {
    let (world, loaded) = load(LEVEL, true);
    let spawned = loaded.unwrap();
    assert_eq!(spawned.len(), 2);
    let (player, marker) = (spawned[0], spawned[1]);
    assert_eq!(world.get::<&Name>(player).unwrap().0, "player");
    assert_eq!(*world.get::<&Tags>(player).unwrap(), Tags::new(["player", "spin:1.5"]));
    assert_eq!(world.get::<&Transform>(player).unwrap().translation.y, 0.5);
    assert!(world.satisfies::<&Mesh3d>(player), "MeshSource gets its mesh");
    assert!(world.satisfies::<&Material>(player), "and a material");
    assert_eq!(world.get::<&space3d_core::Parent>(marker).unwrap().0, player);
    assert_eq!(
        *world.get::<&StableId>(player).unwrap(),
        StableId::from_u128(1),
        "ids are the file's"
    );
}

#[test]
fn a_server_loads_the_level_without_render_assets() {
    let (world, loaded) = load(LEVEL, false);
    let player = loaded.unwrap()[0];
    assert!(world.satisfies::<&MeshSource>(player));
    assert!(!world.satisfies::<&Mesh3d>(player));
}

#[test]
fn unknown_and_unsaveable_components_are_skipped() {
    let level = r#"(entities: [(id: "00000000-0000-0000-0000-000000000001", components: {
        "Name": "thing",
        "Wobble": {"amount": 1.0},
        "RuntimeOnly": (),
    })])"#;
    let (world, loaded) = load(level, true);
    let spawned = loaded.unwrap();
    assert_eq!(world.get::<&Name>(spawned[0]).unwrap().0, "thing");
    assert!(!world.satisfies::<&RuntimeOnly>(spawned[0]));
}

#[test]
fn a_bad_level_is_an_error_and_spawns_nothing() {
    for bad in [
        "not a scene",
        r#"(entities: [(id: "nonsense", components: {})])"#,
        r#"(entities: [(id: "00000000-0000-0000-0000-000000000001", components: {"Name": "a"}),
                       (id: "00000000-0000-0000-0000-000000000002", components: {"Transform": 3})])"#,
    ] {
        let (world, loaded) = load(bad, true);
        assert!(loaded.is_err(), "{bad}");
        assert_eq!(world.len(), 0, "{bad}");
    }
}

#[test]
fn changed_tags_reports_each_change_once() {
    let mut world = World::new();
    let a = world.spawn((Tags::new(["ball"]),));
    let b = world.spawn((Name("plain".into()),));
    assert_eq!(changed_tags(&mut world), vec![(a, Tags::new(["ball"]))]);
    assert!(changed_tags(&mut world).is_empty());

    // Added later, changed, and removed.
    world.insert_one(b, Tags::new(["crate"])).unwrap();
    assert_eq!(changed_tags(&mut world), vec![(b, Tags::new(["crate"]))]);
    *world.get::<&mut Tags>(a).unwrap() = Tags::new(["ball", "follow"]);
    assert_eq!(changed_tags(&mut world), vec![(a, Tags::new(["ball", "follow"]))]);
    world.remove_one::<Tags>(a).unwrap();
    assert_eq!(changed_tags(&mut world), vec![(a, Tags::default())]);
    assert!(changed_tags(&mut world).is_empty());
}

#[test]
fn tags_answer_by_name_and_value() {
    let tags = Tags::new(["spin:1.5", "player"]);
    assert!(tags.has("player") && !tags.has("spin"));
    assert_eq!(tags.value("spin"), Some("1.5"));
    assert_eq!(tags.value("play"), None);
}

/// A game's own component with a double.
#[derive(Clone, Serialize, Deserialize)]
struct Precise(f64);

#[test]
fn floats_are_written_short_and_read_back_the_same() {
    let mut registry = ComponentRegistry::default();
    register_level_components(&mut registry);
    register_level_components(&mut registry); // Twice is as once.
    registry.register::<Precise>("Precise");
    let mut world = World::new();
    let color = Vec4::new(0.32, 0.36, 0.42, 1.0);
    let precise = f64::from(0.32_f32);
    let e = world.spawn((
        StableId::from_u128(1),
        Material::color(color),
        Transform::from_xyz(0.1, -0.7, 1.0e-3),
        Precise(precise),
    ));
    let mut scene = save_world(&world, &registry).unwrap();
    shorten_floats(&mut scene);
    let text = scene.to_ron().unwrap();
    assert!(text.contains("-0.7") && !text.contains("-0.699999"), "{text}");
    assert_eq!(
        scene.entities[0].components["Precise"].as_f64(),
        Some(precise),
        "a game's f64 is left alone"
    );

    let mut loaded = World::new();
    let spawned = Scene::from_ron(&text)
        .unwrap()
        .spawn_into(&mut loaded, &registry)
        .unwrap();
    assert_eq!(
        loaded.get::<&Material>(spawned[0]).unwrap().base_color,
        world.get::<&Material>(e).unwrap().base_color
    );
    assert_eq!(
        *loaded.get::<&Transform>(spawned[0]).unwrap(),
        *world.get::<&Transform>(e).unwrap()
    );
}

#[test]
fn level_names_are_the_keys_of_the_file() {
    let mut registry = ComponentRegistry::default();
    register_level_components(&mut registry);
    for name in [
        names::MATERIAL,
        names::CAMERA,
        names::DIRECTIONAL_LIGHT,
        names::MESH_SOURCE,
        names::TAGS,
        names::PREFAB_INSTANCE,
    ] {
        assert!(registry.is_serializable(name), "{name}");
    }
    for name in [names::RUNTIME_ONLY, "Mesh3d", "Nothing"] {
        assert!(!registry.is_serializable(name), "{name}");
    }
}

/// One entity with `components`, written and read back.
fn written(components: impl space3d_core::hecs::DynamicBundle, name: &str) -> serde_json::Value {
    let mut registry = ComponentRegistry::default();
    register_level_components(&mut registry);
    let mut world = World::new();
    world.spawn(components);
    let mut scene = save_world(&world, &registry).unwrap();
    shorten_floats(&mut scene);
    scene.entities[0].components[name].clone()
}

/// The components of the only entity of a level that says `component`.
fn read(component: &str) -> Result<World, SceneError> {
    let level = format!(
        r#"(entities: [(id: "00000000-0000-0000-0000-000000000001", components: {{{component}}})])"#
    );
    let (world, loaded) = load(&level, false);
    loaded.map(|_| world)
}

#[test]
fn visibility_is_a_word_and_older_levels_still_load() {
    assert_eq!(written((Visibility::Hidden,), "Visibility"), "Hidden");
    assert_eq!(written((Visibility::Visible,), "Visibility"), "Visible");
    for (text, expected) in [
        (r#""Hidden""#, Visibility::Hidden),
        (r#""Visible""#, Visibility::Visible),
        ("false", Visibility::Hidden),
        ("true", Visibility::Visible),
    ] {
        let world = read(&format!(r#""Visibility": {text}"#)).unwrap();
        let read: Vec<Visibility> = world.query::<&Visibility>().iter().copied().collect();
        assert_eq!(read, [expected], "{text}");
    }
    for bad in [r#""hidden""#, "0", "[]"] {
        let Err(why) = read(&format!(r#""Visibility": {bad}"#)) else {
            panic!("{bad} was read");
        };
        assert!(why.to_string().contains(r#""Visible" or "Hidden""#), "{why}");
    }
}

#[test]
fn an_angle_is_written_as_it_was() {
    for degrees in [60.0_f32, 45.0, 47.3, 90.0, 0.5, 119.9999] {
        let projection = Projection::Perspective {
            fov_y: degrees.to_radians(),
            near: 0.1,
            far: 500.0,
        };
        let camera = Camera3d {
            projection,
            ..Default::default()
        };
        let value = written((camera,), "Camera3d");
        let text = value["projection"]["Perspective"]["fov_y_degrees"].to_string();
        assert_eq!(text.parse::<f32>().unwrap(), degrees, "{text}");
        assert!(text.len() <= 8, "{text}");
    }
}
