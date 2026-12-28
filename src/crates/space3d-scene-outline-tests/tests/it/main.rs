use space3d_core::hecs::{Entity, World};
use space3d_core::{Name, Parent};
use space3d_level::MeshSource;
use space3d_render::{Camera3d, DirectionalLight, Mesh3d, MeshHandle, PointLight, RenderAssets, Visibility};
use space3d_scene::StableId;
use space3d_scene_outline::{FileOrder, Item, Kind, outline};

fn id(n: u128) -> StableId {
    StableId::from_u128(n)
}

fn named(world: &mut World, n: u128) -> Entity {
    world.spawn((id(n), Name(n.to_string())))
}

fn names(items: &[Item]) -> Vec<&str> {
    items.iter().map(|item| item.name.as_str()).collect()
}

fn mesh() -> MeshHandle {
    RenderAssets::default().add_mesh(space3d_core::MeshData::cube(1.0))
}

#[test]
fn the_files_order_wins_and_new_things_come_last() {
    let mut world = World::new();
    let all: Vec<Entity> = [5, 1, 9, 2, 7].map(|n| named(&mut world, n)).to_vec();
    let mut order = FileOrder::new([id(1), id(2), id(5)]);
    assert_eq!(names(&outline(&world, &all, &mut order)), ["1", "2", "5", "9", "7"]);
    // However they are given the next time.
    let turned: Vec<Entity> = all.iter().rev().copied().collect();
    assert_eq!(names(&outline(&world, &turned, &mut order)), ["1", "2", "5", "9", "7"]);
}

#[test]
fn what_comes_back_returns_to_its_place() {
    let mut world = World::new();
    let all: Vec<Entity> = [1, 2, 3].map(|n| named(&mut world, n)).to_vec();
    let mut order = FileOrder::new([id(1), id(2), id(3)]);
    world.despawn(all[1]).unwrap();
    let new = named(&mut world, 4);
    assert_eq!(
        names(&outline(&world, &[all[0], all[2], new], &mut order)),
        ["1", "3", "4"]
    );
    let again = named(&mut world, 2);
    let items = outline(&world, &[all[0], all[2], new, again], &mut order);
    assert_eq!(names(&items), ["1", "2", "3", "4"]);
    assert_eq!(items[1].entity, again);
}

#[test]
fn every_kind_is_told_apart() {
    let mut world = World::new();
    let file = MeshSource::File {
        path: "assets/tree.glb".into(),
    };
    let mesh = Mesh3d(mesh());
    let all = [
        (world.spawn((id(1), Camera3d::default(), mesh)), Kind::Camera),
        (world.spawn((id(2), DirectionalLight::default())), Kind::Light),
        (world.spawn((id(3), PointLight::default(), mesh)), Kind::Light),
        (world.spawn((id(4), file)), Kind::Model),
        (world.spawn((id(5), MeshSource::Cube { size: 1.0 })), Kind::Mesh),
        (world.spawn((id(6), mesh)), Kind::Mesh),
        (world.spawn((id(7),)), Kind::Empty),
    ];
    let entities = all.map(|(e, _)| e);
    let items = outline(&world, &entities, &mut FileOrder::default());
    assert_eq!(
        items.iter().map(|item| item.kind).collect::<Vec<_>>(),
        all.map(|(_, kind)| kind)
    );
}

#[test]
fn hidden_is_what_the_entity_says_of_itself() {
    let mut world = World::new();
    let hidden = world.spawn((id(1), Visibility::Hidden));
    let shown = world.spawn((id(2), Visibility::Visible, Parent(hidden)));
    let plain = world.spawn((id(3),));
    let items = outline(&world, &[hidden, shown, plain], &mut FileOrder::default());
    assert_eq!(
        items.iter().map(|item| item.hidden).collect::<Vec<_>>(),
        [true, false, false]
    );
    assert_eq!(items[2].name, "", "no name is no name");
}

#[test]
fn a_parent_that_is_not_listed_is_none() {
    let mut world = World::new();
    let outside = named(&mut world, 1);
    let nameless = world.spawn(());
    let a = world.spawn((id(2), Parent(outside)));
    let b = world.spawn((id(3), Parent(nameless)));
    let c = world.spawn((id(4), Parent(a)));
    let gone = named(&mut world, 5);
    let d = world.spawn((id(6), Parent(gone)));
    world.despawn(gone).unwrap();
    let items = outline(&world, &[a, b, c, d, nameless], &mut FileOrder::default());
    let parents: Vec<_> = items.iter().map(|item| item.parent).collect();
    assert_eq!(
        parents,
        [None, None, Some(id(2)), None],
        "and one without an id is not listed"
    );
}

/// Everything is found by going down from the top.
fn reached(items: &[Item]) -> usize {
    let mut found: Vec<StableId> = items.iter().filter(|i| i.parent.is_none()).map(|i| i.id).collect();
    let mut at = 0;
    while at < found.len() {
        let above = found[at];
        found.extend(items.iter().filter(|i| i.parent == Some(above)).map(|i| i.id));
        at += 1;
    }
    found.len()
}

#[test]
fn rings_of_parents_are_cut_at_their_first() {
    let mut world = World::new();
    // 1 → 2 → 3 → 1, with 4 below 2 and 5 below 4, and 6 its own parent.
    let e: Vec<Entity> = (1..=6).map(|n| named(&mut world, n)).collect();
    for (child, parent) in [(0, 1), (1, 2), (2, 0), (3, 1), (4, 3), (5, 5)] {
        world.insert_one(e[child], Parent(e[parent])).unwrap();
    }
    for given in [e.clone(), e.iter().rev().copied().collect()] {
        let mut order = FileOrder::new((1..=6).map(id));
        let items = outline(&world, &given, &mut order);
        let parents: Vec<_> = items.iter().map(|item| item.parent).collect();
        assert_eq!(
            parents,
            [None, Some(id(3)), Some(id(1)), Some(id(2)), Some(id(4)), None]
        );
        assert_eq!(reached(&items), 6);
    }
}

#[test]
fn a_very_deep_tree_is_no_trouble() {
    let mut world = World::new();
    let mut all = vec![named(&mut world, 1)];
    for n in 2..=20_000 {
        let parent = Parent(all[all.len() - 1]);
        all.push(world.spawn((id(n), parent)));
    }
    // Once as it is, and once as one big ring.
    for ring in [false, true] {
        if ring {
            world.insert_one(all[0], Parent(all[all.len() - 1])).unwrap();
        }
        let items = outline(&world, &all, &mut FileOrder::default());
        assert_eq!(items.len(), all.len());
        assert_eq!(items.iter().filter(|item| item.parent.is_none()).count(), 1);
        assert_eq!(items[0].parent, None);
    }
}
