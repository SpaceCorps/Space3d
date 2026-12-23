use serde_json::json;
use space3d_core::hecs::World;
use space3d_core::{GlobalTransform, Name, Parent, Transform};
use space3d_scene::{ComponentRegistry, StableId, save_world, saved_entities};

#[test]
fn a_component_is_removed_by_its_name() {
    let registry = ComponentRegistry::default();
    let mut world = World::new();
    let e = world.spawn((Name("crate".into()), Transform::IDENTITY));
    assert!(registry.remove(&mut world, e, "Name"));
    assert!(!world.satisfies::<&Name>(e) && world.satisfies::<&Transform>(e));
    assert!(!registry.remove(&mut world, e, "Name"), "it is not there any more");
    assert!(!registry.remove(&mut world, e, "Wobble"), "nobody knows it");
    world.despawn(e).unwrap();
    assert!(!registry.remove(&mut world, e, "Transform"));
}

#[test]
fn a_component_is_written_as_a_scene_would_write_it() {
    let registry = ComponentRegistry::default();
    let mut world = World::new();
    let house = world.spawn((StableId::from_u128(7), Name("house".into())));
    let door = world.spawn((Name("door".into()), Parent(house), GlobalTransform::default()));
    let written = |e, name| registry.value(&world, e, name).map(Result::unwrap);
    assert_eq!(written(door, "Name"), Some(json!("door")));
    assert_eq!(written(door, "Parent"), Some(json!(StableId::from_u128(7).to_string())));
    assert_eq!(written(door, "Transform"), None, "it has none");
    assert_eq!(written(door, "GlobalTransform"), None, "scenes do not hold it");
    assert_eq!(written(door, "Wobble"), None);
}

#[test]
fn the_saved_entities_are_those_of_the_scene_in_its_order() {
    let registry = ComponentRegistry::default();
    let mut world = World::new();
    let entities: Vec<_> = (0..5)
        .map(|i| world.spawn((Name(i.to_string()), StableId::from_u128(i))))
        .collect();
    world.spawn((GlobalTransform::default(), StableId::from_u128(9)));
    world.spawn((1_u8,));
    world.despawn(entities[1]).unwrap();
    let late = world.spawn((Transform::IDENTITY, StableId::from_u128(8)));
    let saved = saved_entities(&world, &registry);
    assert_eq!(saved.len(), 5);
    assert!(saved.contains(&late));
    let ids: Vec<StableId> = saved.iter().map(|&e| *world.get::<&StableId>(e).unwrap()).collect();
    let scene = save_world(&world, &registry).unwrap();
    assert_eq!(ids, scene.entities.iter().map(|e| e.id).collect::<Vec<_>>());
}
