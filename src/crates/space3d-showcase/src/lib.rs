//! Deterministic scene generation for Space3d's graphics example and Storybook.
//!
//! Build the CPU-side geometry and textures with [`ShowcaseContent::generate`] on
//! a worker. [`spawn_battle`] creates the scene and [`dress_battle`] attaches
//! its render assets. The native performance probes use the same scene.
#![warn(missing_docs)]

mod content;
#[cfg(not(target_arch = "wasm32"))]
mod perf;
mod scenes;

pub use content::{
    ContentOptions, FACTIONS, Faction, HULL_NAMES, HULL_TILE, HullMaps, RockMaps, ShowcaseAssets, ShowcaseContent,
    asteroid_mesh, hull_maps, hull_mesh, rock_maps, sky_faces, sky_panorama, sun_direction,
};
#[cfg(not(target_arch = "wasm32"))]
pub use perf::{BattleReport, headless_battle, measure_battle};
pub use scenes::{
    BattleHandles, BattleScene, ENV_DIFFUSE, ENV_SPECULAR, LookScene, SPACE, add_environment, battle_look,
    dress_battle, fill_direction, fill_lift, particle_settings, spawn_asteroids, spawn_battle, spawn_engines,
    spawn_fill, spawn_look, spawn_previews, spawn_ship, spawn_sun, turn_previews,
};
