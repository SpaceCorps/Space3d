//! Terrain and collision queries for the Overgrowth example.
//!
//! The game builds the meshes and registers the obstacles. This crate owns the
//! ground height and the rules for walking, sight lines and impacts. All queries
//! use world coordinates in metres, with Y pointing up.
//!
//! ```
//! use glam::Vec3;
//! use jungle_world::collide::{Solid, Solids, Surface};
//!
//! let mut world = Solids::default();
//! world.add(Solid::column(Vec3::new(0.0, 0.0, -22.0), 0.5, 6.0, Surface::Wood));
//! let hit = world.cast(Vec3::new(0.0, 1.5, -20.0), Vec3::NEG_Z, 5.0).unwrap();
//! assert_eq!(hit.surface, Surface::Wood);
//! assert!((hit.t - 1.5).abs() < 0.001);
//! ```

pub mod collide;
pub mod noise;
pub mod terrain;
