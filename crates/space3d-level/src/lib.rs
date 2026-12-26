//! Levels: the entities, lights and camera of a game, in `assets/scene.ron`.
//!
//! The file is a [`space3d_scene::Scene`] (RON). A game compiles it in with `include_str!` and
//! spawns it at start-up with [`load_level`]; its code gives the entities their behaviour by
//! their [`Tags`], with [`changed_tags`]. The editor (`space3d editor`, Studio's Scene mode)
//! edits the same file, and never saves what code spawned and marked [`RuntimeOnly`].
//!
//! A level names models and pictures by path ([`MeshSource::File`], [`TextureSource`]). Loading
//! them is the job of the crate `space3d-level-assets`; a game adds it beside its scene:
//! `app.add_plugin(space3d::level_assets::LevelAssetsPlugin::default())`.
//!
//! ```
//! use space3d_core::prelude::*;
//! use space3d_level::{changed_tags, load_level};
//!
//! const LEVEL: &str = r#"(entities: [(
//!     id: "00000000-0000-0000-0000-000000000001",
//!     components: {
//!         "Tags": ["player"],
//!         "Transform": {"translation": [0.0, 0.5, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]},
//!     },
//! )])"#;
//!
//! struct Player;
//!
//! let mut app = App::new();
//! app.add_system(Stage::Startup, |ctx| {
//!     if let Err(err) = load_level(ctx, LEVEL) {
//!         tracing::error!("level: {err}");
//!     }
//! });
//! // `PreUpdate` runs before the fixed tick, also for entities that appear later.
//! app.add_system(Stage::PreUpdate, |ctx| {
//!     for (entity, tags) in changed_tags(ctx.world) {
//!         if tags.has("player") {
//!             let _ = ctx.world.insert_one(entity, Player);
//!         }
//!     }
//! });
//! app.step_ticks(1);
//! assert_eq!(app.world.query::<&Player>().iter().count(), 1);
//! ```
#![warn(missing_docs)]

mod floats;
mod load;
mod mesh;
mod render;
mod tags;

pub use floats::shorten_floats;
pub use load::load_level;
pub use mesh::{MeshSource, TextureSource, resolve_mesh_sources};
pub use render::choices;
pub use tags::{Tags, changed_tags};

use serde::{Deserialize, Serialize};
use space3d_scene::ComponentRegistry;

/// Marker for entities that code spawns at run time (effects, procedural content, helpers).
/// The editor never saves them or their children, and keeps them when it loads a scene.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RuntimeOnly;

/// Resource: something loads the files a level names (`space3d_level_assets::LevelAssetsPlugin`
/// inserts it). Without it [`load_level`] warns about a level that names files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FilesAreLoaded;

/// Marks the root of a prefab instance: the prefab file it was spawned from (saved by the
/// editor as `"PrefabInstance"`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrefabInstance {
    /// Prefab file path (as given when instancing / creating).
    pub path: String,
}

/// The names the components of a level are registered under (the keys in `scene.ron`).
pub mod names {
    /// [`space3d_render::Material`].
    pub const MATERIAL: &str = "Material";
    /// [`space3d_render::DirectionalLight`].
    pub const DIRECTIONAL_LIGHT: &str = "DirectionalLight";
    /// [`space3d_render::PointLight`].
    pub const POINT_LIGHT: &str = "PointLight";
    /// [`space3d_render::Camera3d`] (primary-target cameras only).
    pub const CAMERA: &str = "Camera3d";
    /// [`space3d_render::Visibility`].
    pub const VISIBILITY: &str = "Visibility";
    /// [`super::MeshSource`].
    pub const MESH_SOURCE: &str = "MeshSource";
    /// [`super::TextureSource`].
    pub const TEXTURE_SOURCE: &str = "TextureSource";
    /// [`super::PrefabInstance`].
    pub const PREFAB_INSTANCE: &str = "PrefabInstance";
    /// [`super::Tags`].
    pub const TAGS: &str = "Tags";
    /// [`super::RuntimeOnly`] (snapshot-only: never written to scenes).
    pub const RUNTIME_ONLY: &str = "RuntimeOnly";
    /// [`space3d_render::CameraFrame`].
    pub const CAMERA_FRAME: &str = "CameraFrame";
    /// [`space3d_render::PostProcess`] (cameras without a LUT or grading shader: their
    /// handles are session-local).
    pub const POST_PROCESS: &str = "PostProcess";
    /// [`space3d_render::DirectionalShadow`] (fits without an explicit camera entity).
    pub const DIRECTIONAL_SHADOW: &str = "DirectionalShadow";
    /// [`space3d_render::Skybox`] (snapshot-only: its cubemap handle is session-local).
    pub const SKYBOX: &str = "Skybox";
    /// [`space3d_render::EnvironmentLight`] (snapshot-only: its cubemap handle is
    /// session-local).
    pub const ENVIRONMENT_LIGHT: &str = "EnvironmentLight";
}

/// Register the components of a level (render components, [`MeshSource`], [`TextureSource`],
/// [`PrefabInstance`], [`Tags`]) in a scene registry, so scenes, snapshots and the editor
/// understand them. `Mesh3d` and [`RuntimeOnly`] are snapshot-only. Types that are already
/// registered are left alone.
pub fn register_level_components(registry: &mut ComponentRegistry) {
    render::register(registry);
    mesh::register(registry);
    if !registry.is_registered::<PrefabInstance>() {
        registry.register::<PrefabInstance>(names::PREFAB_INSTANCE);
    }
    // Names that were free before: a game that already has its own component under one of
    // them keeps it.
    if !registry.is_registered::<Tags>() && !registry.contains(names::TAGS) {
        registry.register::<Tags>(names::TAGS);
    }
    if !registry.is_registered::<RuntimeOnly>() && !registry.contains(names::RUNTIME_ONLY) {
        registry.register_snapshot_only::<RuntimeOnly>(names::RUNTIME_ONLY);
    }
}
