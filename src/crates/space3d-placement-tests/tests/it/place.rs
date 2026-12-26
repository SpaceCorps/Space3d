use space3d_core::glam::{Mat4, Quat, Vec3};
use space3d_core::hecs::{Entity, World};
use space3d_core::transform::propagate_transforms;
use space3d_core::{GlobalTransform, Parent, Transform};
use space3d_placement::Place;

fn turned(x: f32, y: f32, z: f32, angle: f32) -> Transform {
    Transform::from_xyz(x, y, z).with_rotation(Quat::from_rotation_y(angle))
}

fn near(a: Mat4, b: Mat4) -> bool {
    a.abs_diff_eq(b, 1e-3)
}

#[test]
fn a_place_is_what_the_engine_makes_of_it() {
    let mut world = World::new();
    let a = world.spawn((turned(1.0, 2.0, 3.0, 0.7).with_scale(Vec3::splat(2.0)),));
    let b = world.spawn((turned(-1.0, 0.5, 0.0, -1.9), Parent(a)));
    let c = world.spawn((
        turned(0.0, 4.0, 0.0, 0.2).with_scale(Vec3::new(1.0, 3.0, 0.5)),
        Parent(b),
    ));
    propagate_transforms(&mut world);
    for e in [a, b, c] {
        let place = Place::of(&world, e);
        let engine = world.get::<&GlobalTransform>(e).unwrap().0;
        assert!(near(place.matrix, engine));
        assert!(near(place.transform.matrix(), engine));
    }
    // Moved, and not propagated yet.
    world.get::<&mut Transform>(a).unwrap().translation.x += 10.0;
    let engine = world.get::<&GlobalTransform>(c).unwrap().0;
    let moved = Mat4::from_translation(Vec3::X * 10.0) * engine;
    assert!(near(Place::of(&world, c).matrix, moved));
}

#[test]
fn rings_and_lost_parents_end() {
    let mut world = World::new();
    let e: Vec<Entity> = (0..3)
        .map(|_| world.spawn((Transform::from_xyz(1.0, 0.0, 0.0),)))
        .collect();
    for i in 0..3 {
        world.insert_one(e[i], Parent(e[(i + 1) % 3])).unwrap();
    }
    assert_eq!(Place::of(&world, e[0]).transform.translation, Vec3::new(3.0, 0.0, 0.0));
    // Into a ring from outside.
    let outside = world.spawn((Transform::from_xyz(0.0, 1.0, 0.0), Parent(e[0])));
    assert!(Place::of(&world, outside).transform.translation.is_finite());
    let gone = world.spawn((Transform::from_xyz(5.0, 0.0, 0.0),));
    let orphan = world.spawn((Transform::from_xyz(0.0, 2.0, 0.0), Parent(gone)));
    world.despawn(gone).unwrap();
    assert_eq!(Place::of(&world, orphan).transform, Transform::from_xyz(0.0, 2.0, 0.0));
    let bare = world.spawn(());
    assert_eq!(Place::of(&world, bare), Place::ORIGIN);
}

/// Where something with `local` under `parent` is.
fn below(parent: &Place, local: &Transform) -> Mat4 {
    parent.matrix * local.matrix()
}

#[test]
fn a_new_parent_leaves_things_where_they_are() {
    let parents = [
        Place::ORIGIN,
        Place::at(turned(4.0, -1.0, 2.0, 1.1)),
        Place::at(turned(4.0, -1.0, 2.0, 1.1).with_scale(Vec3::splat(0.25))),
        Place::at(Transform::from_xyz(0.0, 3.0, 0.0).with_scale(Vec3::new(16.0, 1.0, 0.5))),
        Place::at(turned(1000.0, 0.0, -1000.0, 3.0).with_scale(Vec3::new(-1.0, 1.0, 1.0))),
    ];
    let straight = Place::at(Transform::from_xyz(1.0, 2.0, 3.0).with_scale(Vec3::new(1.0, 2.0, 3.0)));
    for parent in &parents {
        let local = straight.under(parent).unwrap();
        assert!(near(below(parent, &local), straight.matrix), "{parent:?}: {local:?}");
    }
    let place = Place::at(turned(1.0, 2.0, 3.0, 0.4));
    for parent in &parents[..3] {
        let local = place.under(parent).unwrap();
        assert!(near(below(parent, &local), place.matrix), "{parent:?}: {local:?}");
    }
}

#[test]
fn the_numbers_are_those_a_person_would_write() {
    let place = Place::at(Transform::from_xyz(5.0, 0.5, -3.0));
    let parent = Place::at(turned(1.0, 0.0, 1.0, std::f32::consts::FRAC_PI_2));
    let there = place.under(&parent).unwrap();
    assert_eq!(there.translation, Vec3::new(4.0, 0.5, 4.0));
    assert_eq!(there.scale, Vec3::ONE);
    // And back again.
    let back = Place::at(compose(&parent, &there)).under(&Place::ORIGIN).unwrap();
    assert_eq!(back, place.transform);
}

fn compose(parent: &Place, local: &Transform) -> Transform {
    let mut world = World::new();
    let above = world.spawn((parent.transform,));
    let below = world.spawn((*local, Parent(above)));
    Place::of(&world, below).transform
}

#[test]
fn what_no_transform_can_say_is_as_near_as_it_gets() {
    // Below something stretched along x, a thing that is turned gets skewed.
    let parent = Place::at(Transform::from_xyz(1.0, 0.0, 0.0).with_scale(Vec3::new(3.0, 1.0, 1.0)));
    let place = Place::at(turned(4.0, 1.0, 0.0, 0.6));
    let local = place.under(&parent).unwrap();
    let got = below(&parent, &local).w_axis.truncate();
    assert!(
        got.distance(Vec3::new(4.0, 1.0, 0.0)) < 1e-4,
        "at least it is at the same place: {got}"
    );
}

#[test]
fn a_parent_without_a_size_has_no_place_for_anything() {
    let place = Place::at(Transform::from_xyz(1.0, 2.0, 3.0));
    for scale in [
        Vec3::ZERO,
        Vec3::new(1.0, 0.0, 1.0),
        Vec3::splat(f32::NAN),
        Vec3::splat(f32::INFINITY),
    ] {
        let parent = Place::at(Transform::IDENTITY.with_scale(scale));
        assert_eq!(place.under(&parent), None, "{scale}");
    }
    let far = Place::at(Transform::from_xyz(f32::MAX, 0.0, 0.0));
    let small = Place::at(Transform::IDENTITY.with_scale(Vec3::splat(1e-6)));
    assert_eq!(far.under(&small), None);
}
