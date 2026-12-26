//! `Mover` of `samples/bench`, written as a game in Rust writes it: a component and one loop over all that have it.
//! No drawing and no physics, only the rule.
//!
//! The circle that the things steer towards is the same for all of them. [`steer`] computes it once a tick, as `rows`
//! and `behaviours-once` of the sample do. [`steer_each`] computes it for every thing, as `Mover` does: compare a
//! way of C# with the one that does the same work.

use std::cell::RefCell;
use std::hint::black_box;

use space3d_core::Transform;
use space3d_core::glam::Vec3;
use space3d_core::hecs::World;

/// What a mover keeps.
pub struct Mover {
    pub going: Vec3,
    pub home: Vec3,
}

/// Where thing `i` of `count` begins: the grid of `Swarm` in the sample.
pub fn home(i: u32, count: u32) -> Vec3 {
    let side = (count as f32).sqrt().ceil();
    Vec3::new(
        (i as f32 % side - side / 2.0) * 1.6,
        0.5,
        ((i as f32 / side).floor() - side / 2.0) * 1.6,
    )
}

fn circle(now: f32) -> Vec3 {
    Vec3::new(now.cos() * 3.0, 0.0, now.sin() * 3.0)
}

/// Move everything that has a [`Mover`]. What comes back is made of all places, so that no compiler can leave the
/// work out.
#[inline(always)]
fn run(world: &mut World, step: f32, circle: impl Fn() -> Vec3) -> f32 {
    let mut sum = 0.0;
    for (transform, mover) in world.query_mut::<(&mut Transform, &mut Mover)>() {
        let target = mover.home + circle();
        let way = target - transform.translation;
        let want = way / (way.length() + 0.001) * 5.0;
        mover.going += (want - mover.going) * (2.0 * step);
        transform.translation += mover.going * step;
        sum += transform.translation.x;
    }
    sum
}

/// One tick, with the circle computed once.
pub fn steer(world: &mut World, now: f32, step: f32) -> f32 {
    let once = circle(now);
    run(world, step, || once)
}

/// One tick, with the circle computed for every thing.
pub fn steer_each(world: &mut World, now: f32, step: f32) -> f32 {
    // `black_box`: without it the compiler computes the circle once, as for `steer`.
    run(world, step, || circle(black_box(now)))
}

thread_local!(static WORLD: RefCell<World> = RefCell::default());

/// A new world with so many things in it.
#[unsafe(no_mangle)]
pub extern "C" fn begin(count: u32) {
    let mut world = World::new();
    for i in 0..count {
        let home = home(i, count);
        world.spawn((
            Transform::from_xyz(home.x, home.y, home.z),
            Mover {
                going: Vec3::ZERO,
                home,
            },
        ));
    }
    WORLD.set(world);
}

/// One tick of [`steer`].
#[unsafe(no_mangle)]
pub extern "C" fn tick(now: f32, step: f32) -> f32 {
    WORLD.with_borrow_mut(|world| steer(world, now, step))
}

/// One tick of [`steer_each`].
#[unsafe(no_mangle)]
pub extern "C" fn tick_each(now: f32, step: f32) -> f32 {
    WORLD.with_borrow_mut(|world| steer_each(world, now, step))
}
