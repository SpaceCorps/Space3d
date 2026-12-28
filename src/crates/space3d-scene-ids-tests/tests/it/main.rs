use space3d_core::hecs::World;
use space3d_core::{Name, Parent};
use space3d_scene::{ComponentRegistry, Scene, StableId};
use space3d_scene_ids::{Renewed, renew_repeated};
use std::collections::HashSet;

/// Two pairs with the same id, a third one with the first id, and two below that id: one before those
/// who have it and one after them.
const REPEATED: &str = r#"(entities: [
    (id: "00000000-0000-0000-0000-000000000005", components: {"Name": "early", "Parent": "00000000-0000-0000-0000-000000000001"}),
    (id: "00000000-0000-0000-0000-000000000001", components: {"Name": "a"}),
    (id: "00000000-0000-0000-0000-000000000002", components: {"Name": "b"}),
    (id: "00000000-0000-0000-0000-000000000001", components: {"Name": "c"}),
    (id: "00000000-0000-0000-0000-000000000002", components: {"Name": "d"}),
    (id: "00000000-0000-0000-0000-000000000001", components: {"Name": "e"}),
    (id: "00000000-0000-0000-0000-000000000006", components: {"Name": "late", "Parent": "00000000-0000-0000-0000-000000000001"}),
])"#;

#[test]
fn all_but_the_last_get_an_id_of_their_own() {
    let mut scene = Scene::from_ron(REPEATED).unwrap();
    let before = scene.clone();
    let one = |entity, other, id| Renewed {
        entity,
        other,
        id: StableId::from_u128(id),
    };
    assert_eq!(renew_repeated(&mut scene), [one(1, 5, 1), one(2, 4, 2), one(3, 5, 1)]);
    let ids: HashSet<StableId> = scene.entities.iter().map(|e| e.id).collect();
    assert_eq!(ids.len(), 7);
    for (i, (was, is)) in before.entities.iter().zip(&scene.entities).enumerate() {
        assert_eq!(was.components, is.components, "{i}");
        assert_eq!(was.id == is.id, ![1, 2, 3].contains(&i), "{i}");
    }
    assert_eq!(renew_repeated(&mut scene), []);
}

/// Name and parent's name of all, as they are when the scene was spawned.
fn parents(scene: &Scene) -> Vec<(String, Option<String>)> {
    let mut world = World::new();
    let spawned = scene.spawn_into(&mut world, &ComponentRegistry::default()).unwrap();
    let name = |e| world.get::<&Name>(e).unwrap().0.clone();
    let parent = |e| world.get::<&Parent>(e).ok().map(|p| name(p.0));
    spawned.into_iter().map(|e| (name(e), parent(e))).collect()
}

#[test]
fn everything_stays_connected_as_the_game_has_it() {
    let mut scene = Scene::from_ron(REPEATED).unwrap();
    let before = parents(&scene);
    assert_eq!(before[0], ("early".into(), Some("e".into())));
    renew_repeated(&mut scene);
    assert_eq!(parents(&scene), before);
}

#[test]
fn a_scene_without_repeated_ids_stays_as_it_is() {
    let mut scene = Scene::from_ron(REPEATED).unwrap();
    scene.entities.drain(1..4);
    let before = scene.clone();
    assert_eq!(renew_repeated(&mut scene), []);
    assert_eq!(scene, before);
    assert_eq!(renew_repeated(&mut Scene::default()), []);
}
