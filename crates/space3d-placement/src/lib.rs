//! Placing entities, for editors: where one is in the world ([`Place`]), what keeps it there under
//! another parent ([`Place::under`]), what a ray meets ([`ray_mesh`], [`ray_ground`]) and how to
//! put something on that ([`resting_on`]).
//!
//! ```
//! use space3d_core::hecs::World;
//! use space3d_core::{Parent, Transform};
//! use space3d_placement::Place;
//!
//! let mut world = World::new();
//! let table = world.spawn((Transform::from_xyz(5.0, 1.0, 0.0),));
//! let cup = world.spawn((Transform::from_xyz(5.0, 2.0, 0.0),));
//! let on_the_table = Place::of(&world, cup).under(&Place::of(&world, table)).unwrap();
//! assert_eq!(on_the_table, Transform::from_xyz(0.0, 1.0, 0.0));
//! ```
#![warn(missing_docs)]

mod place;
mod surface;

pub use place::Place;
pub use surface::{ray_ground, ray_mesh, resting_on};
