//! Slots and rows without an engine loop.

use space3d::core::Transform;
use space3d::core::hecs::World;
use space3d::glam::Vec3;
use space3d::physics::Velocity;
use space3d_dotnet_rows::{Slot, Slots};
use space3d_dotnet_wire::{self as wire, Row};

fn one_thing() -> (World, Slots, Vec<Row>) {
    let mut world = World::new();
    let mut slots = Slots::default();
    let entity = world.spawn((Slot(2), Transform::from_xyz(1.0, 2.0, 3.0), Velocity::default()));
    assert!(slots.put(2, 7, entity));
    let mut rows = vec![Row::default(); 3];
    slots.pack(&mut world, &mut rows);
    (world, slots, rows)
}

fn place(world: &World, slots: &Slots) -> Vec3 {
    world.get::<&Transform>(slots.at(2).unwrap()).unwrap().translation
}

#[test]
fn a_thing_is_in_its_row() {
    let (_, slots, rows) = one_thing();
    assert_eq!((rows[2].position, rows[2].generation), ([1.0, 2.0, 3.0], 7));
    assert_eq!(rows[2].flags, wire::ALIVE | wire::BODY);
    assert_eq!((rows[0].flags, slots.count(), slots.used()), (0, 1, 3));
}

#[test]
fn only_what_is_marked_is_read_back() {
    let (mut world, mut slots, mut rows) = one_thing();
    rows[2].position = [9.0; 3];
    rows[2].velocity = [4.0; 3];
    rows[2].changed = wire::CHANGED_VELOCITY;
    slots.apply(&mut world, &mut rows);
    assert_eq!(place(&world, &slots), Vec3::new(1.0, 2.0, 3.0));
    assert_eq!(
        world.get::<&Velocity>(slots.at(2).unwrap()).unwrap().linear,
        Vec3::splat(4.0)
    );
    assert_eq!(rows[2].changed, 0);
}

#[test]
fn an_old_generation_and_a_value_that_is_no_number_change_nothing() {
    let (mut world, mut slots, mut rows) = one_thing();
    rows[2] = Row {
        position: [9.0; 3],
        generation: 6,
        changed: wire::CHANGED_POSITION,
        ..rows[2]
    };
    slots.apply(&mut world, &mut rows);
    rows[2] = Row {
        position: [f32::NAN, 0.0, 0.0],
        generation: 7,
        changed: wire::CHANGED_POSITION,
        ..rows[2]
    };
    slots.apply(&mut world, &mut rows);
    assert_eq!(place(&world, &slots), Vec3::new(1.0, 2.0, 3.0));
    assert_eq!((slots.stale, slots.not_finite), (1, 1));
}

#[test]
fn every_marked_thing_is_read_back_and_a_row_without_one_is_counted() {
    let mut world = World::new();
    let mut slots = Slots::default();
    let things: Vec<_> = (0..3)
        .map(|slot| {
            let entity = world.spawn((Slot(slot), Transform::default()));
            assert!(slots.put(slot, 1, entity));
            entity
        })
        .collect();
    let mut rows = vec![Row::default(); 4];
    slots.pack(&mut world, &mut rows);
    // The second thing goes, and C# writes every row, also one that never held anything.
    world.despawn(slots.take(1, 1).unwrap()).unwrap();
    for row in &mut rows {
        row.position = [5.0; 3];
        row.changed = wire::CHANGED_POSITION;
    }
    slots.apply(&mut world, &mut rows);
    for thing in [things[0], things[2]] {
        assert_eq!(world.get::<&Transform>(thing).unwrap().translation, Vec3::splat(5.0));
    }
    assert!(rows.iter().all(|row| row.changed == 0));
    assert_eq!(slots.stale, 2);
}

#[test]
fn a_taken_slot_and_one_out_of_range_are_refused() {
    let (mut world, mut slots, _) = one_thing();
    let other = world.spawn(());
    assert!(!slots.put(2, 8, other));
    assert!(!slots.put(wire::MAX_ROWS, 1, other));
    assert!(slots.take(2, 7).is_some());
    assert!(slots.put(2, 8, other));
}
