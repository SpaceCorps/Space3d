//! [`load_level`].

use crate::mesh::{MeshSource, TextureSource, resolve_mesh_sources};
use crate::{FilesAreLoaded, register_level_components};
use space3d_core::SystemCtx;
use space3d_core::hecs::{Entity, World};
use space3d_render::RenderAssets;
use space3d_scene::{ComponentRegistry, Scene, SceneError};
use std::collections::BTreeMap;

/// Spawn a level from RON text (a [`Scene`]), usually `include_str!("../assets/scene.ron")`
/// in a `Startup` system, and give its [`MeshSource`]s their meshes. Returns the new entities
/// in file order.
///
/// A level must not stop a shipped game: a component nobody registered is skipped with a
/// logged warning. Text that is not a scene, or a component value that cannot be read, is an
/// error and spawns nothing.
///
/// Register the game's own components in the [`ComponentRegistry`] resource before this runs
/// (in `Plugin::build`).
pub fn load_level(ctx: &mut SystemCtx, ron: &str) -> Result<Vec<Entity>, SceneError> {
    let mut scene = Scene::from_ron(ron)?;
    let registry = ctx.resources.init::<ComponentRegistry>();
    register_level_components(registry);
    skip_unknown(&mut scene, registry);
    let spawned = scene.spawn_into(ctx.world, registry)?;
    if !ctx.resources.contains::<FilesAreLoaded>() {
        warn_about_files(ctx.world, &spawned);
    }
    resolve_mesh_sources(ctx.world, ctx.resources.get_mut::<RenderAssets>());
    Ok(spawned)
}

/// Drop the components scene files cannot carry here, warning once per name.
fn skip_unknown(scene: &mut Scene, registry: &ComponentRegistry) {
    let mut unknown = BTreeMap::<String, usize>::new();
    for entity in &mut scene.entities {
        entity.components.retain(|name, _| {
            let known = registry.is_serializable(name);
            if !known {
                *unknown.entry(name.clone()).or_default() += 1;
            }
            known
        });
    }
    for (name, entities) in unknown {
        tracing::warn!("level: skipped the unknown component `{name}` on {entities} of its entities");
    }
}

/// Nothing in this app loads the files a level names; say so rather than show nothing.
fn warn_about_files(world: &World, spawned: &[Entity]) {
    let named = spawned
        .iter()
        .filter(|&&e| {
            world.satisfies::<&TextureSource>(e) || world.get::<&MeshSource>(e).is_ok_and(|s| s.file_path().is_some())
        })
        .count();
    if named > 0 {
        tracing::warn!(
            "level: {named} entities name a model or picture file, which only show with \
             `app.add_plugin(space3d::level_assets::LevelAssetsPlugin::default())`"
        );
    }
}
