//! The physics library alone, without the engine and without us.

use rapier3d::prelude::*;
use space3d_dotnet_growth_tests::{alone, rounds};

/// Pairs of balls, one inside the other. Each step 16 pairs go and 16 come.
fn churn(name: &str, new_ones_first: bool) -> Vec<isize> {
    let mut world = PhysicsWorld::new();
    let add = |world: &mut PhysicsWorld, i: usize| {
        let place = Vector::new((i / 2) as f32 * 3.0, (i % 2) as f32 * 0.1, 0.0);
        let body = world.insert_body(RigidBodyBuilder::dynamic().translation(place).build());
        world.insert_collider(ColliderBuilder::ball(0.5).build(), Some(body));
        body
    };
    let mut living: Vec<_> = (0..200).map(|i| add(&mut world, i)).collect();
    let mut next = 0;
    rounds(name, || {
        for _ in 0..1000 {
            let going: Vec<_> = (0..32).map(|i| (next + i) % 200).collect();
            let old: Vec<_> = going.iter().map(|&i| living[i]).collect();
            if !new_ones_first {
                old.iter().for_each(|body| drop(world.remove_body(*body)));
            }
            going.iter().for_each(|&i| living[i] = add(&mut world, i));
            if new_ones_first {
                old.iter().for_each(|body| drop(world.remove_body(*body)));
            }
            next = (next + 32) % 200;
            world.step();
        }
    })
}

/// Rapier 0.36.1 forgets which pairs a removed collider had when a new one takes its place in the same step:
/// `BroadPhaseBvh::update` calls `ensure_element_exist` for the new pairs, which throws away the list of the old
/// collider in that place, before the loop over `removed_colliders` asks for that list. The pairs stay for ever.
/// When this test fails, rapier has mended it: take the note out of dotnet/docs/PROOF.md and turn the test around.
#[test]
fn a_new_collider_in_the_place_of_an_old_one_leaves_the_old_pairs_behind() {
    let _alone = alone();
    let grown: isize = churn("old ones go first", false).iter().sum();
    assert!(grown > 100_000, "{grown}");
}

/// The way around it: a place is only free again after a step.
#[test]
fn nothing_stays_when_the_new_ones_come_first() {
    let _alone = alone();
    let grown = churn("new ones come first", true);
    assert!(grown.iter().all(|bytes| *bytes < 1024), "{grown:?}");
}
