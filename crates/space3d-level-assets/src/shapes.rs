//! Entities with a [`MeshSource::File`]: their bounds and the children that draw them.

use crate::ModelPart;
use crate::files::Files;
use crate::load::ModelFile;
use crate::model::Model;
use space3d_core::hecs::{Entity, World};
use space3d_core::{Parent, Transform};
use space3d_level::{MeshSource, RuntimeOnly};
use space3d_render::{Material, Mesh3d, Visibility};
use std::sync::Arc;

type Models = Files<Arc<Model>, ModelFile>;

/// On an entity whose [`MeshSource::File`] is taken care of.
struct Shape {
    /// The path, as the component has it.
    path: String,
    /// The file, in [`Files`].
    file: String,
    /// What is shown, and the children showing it.
    shown: Option<(Arc<Model>, Vec<Entity>)>,
}

/// Note the files of new and changed components, and take down what was there before. Returns
/// whether some of them changed.
pub(crate) fn name(world: &mut World, models: &mut Models) -> bool {
    let changed: Vec<Entity> = world
        .query::<(Entity, &Shape, Option<&MeshSource>)>()
        .iter()
        .filter(|(_, shape, source)| source.and_then(MeshSource::file_path) != Some(&shape.path))
        .map(|(e, ..)| e)
        .collect();
    for &e in &changed {
        if let Ok(shape) = world.remove_one::<Shape>(e)
            && let Some((model, parts)) = shape.shown
        {
            take_down(world, e, &model, &parts);
        }
    }
    let new: Vec<(Entity, String)> = world
        .query::<(Entity, &MeshSource)>()
        .without::<&Shape>()
        .iter()
        .filter_map(|(e, source)| Some((e, source.file_path()?.to_owned())))
        .collect();
    for (e, path) in new {
        // The mesh of the shape it was before, or of an entity that was copied or brought back.
        let _ = world.remove_one::<Mesh3d>(e);
        let file = models.name(&path);
        let shown = None;
        let _ = world.insert_one(e, Shape { path, file, shown });
    }
    !changed.is_empty()
}

fn take_down(world: &mut World, e: Entity, model: &Model, parts: &[Entity]) {
    for &part in parts {
        let _ = world.despawn(part);
    }
    if world.get::<&Mesh3d>(e).is_ok_and(|mesh| mesh.0 == model.bounds) {
        let _ = world.remove_one::<Mesh3d>(e);
    }
}

/// Show the models that are there, as their entities look now.
pub(crate) fn show(world: &mut World, models: &Models) {
    let build: Vec<(Entity, Arc<Model>)> = world
        .query::<(Entity, &Shape, Option<&Mesh3d>)>()
        .iter()
        .filter_map(|(e, shape, mesh)| {
            let model = models.ready(&shape.file)?;
            (!is_shown(world, e, shape, mesh, model)).then(|| (e, model.clone()))
        })
        .collect();
    for (e, model) in &build {
        put_up(world, *e, model);
    }
    if !build.is_empty() {
        remove_copies(world);
    }
    look_like_their_entity(world);
    let orphans: Vec<Entity> = world
        .query::<(Entity, &Parent)>()
        .with::<&ModelPart>()
        .iter()
        .filter(|(_, parent)| !world.contains(parent.0))
        .map(|(e, _)| e)
        .collect();
    for e in orphans {
        let _ = world.despawn(e);
    }
}

/// Whether `e` shows `model`, with all its parts.
fn is_shown(world: &World, e: Entity, shape: &Shape, mesh: Option<&Mesh3d>, model: &Arc<Model>) -> bool {
    let is_part = |&part: &Entity| world.get::<&Parent>(part).is_ok_and(|parent| parent.0 == e);
    shape.shown.as_ref().is_some_and(|(shown, parts)| {
        Arc::ptr_eq(shown, model) && mesh == Some(&Mesh3d(model.bounds)) && parts.iter().all(is_part)
    })
}

fn put_up(world: &mut World, e: Entity, model: &Arc<Model>) {
    let before = world.get::<&mut Shape>(e).ok().and_then(|mut shape| shape.shown.take());
    if let Some((model, parts)) = before {
        take_down(world, e, &model, &parts);
    }
    let _ = world.insert_one(e, Mesh3d(model.bounds));
    let part = |part: &crate::model::Part| {
        world.spawn((
            Transform::IDENTITY,
            Mesh3d(part.mesh),
            part.material.clone(),
            Parent(e),
            RuntimeOnly,
            ModelPart,
        ))
    };
    let parts = model.parts.iter().map(part).collect();
    if let Ok(mut shape) = world.get::<&mut Shape>(e) {
        shape.shown = Some((model.clone(), parts));
    }
}

/// An entity that an editor copied or brought back (undo, stop) can come with copies of its parts,
/// which are nobody's: remove them.
fn remove_copies(world: &mut World) {
    let is_copy = |(e, parent, mesh): &(Entity, &Parent, &Mesh3d)| {
        let shape = world.get::<&Shape>(parent.0).ok();
        let shown = shape.as_ref().and_then(|shape| shape.shown.as_ref());
        shown.is_some_and(|(model, parts)| model.parts.iter().any(|part| part.mesh == mesh.0) && !parts.contains(e))
    };
    let copies: Vec<Entity> = world
        .query::<(Entity, &Parent, &Mesh3d)>()
        .iter()
        .filter(is_copy)
        .map(|(e, ..)| e)
        .collect();
    for e in copies {
        let _ = world.despawn(e);
    }
}

/// Give the parts the `Material` (or without one, that of the file) and `Visibility` of their
/// entity.
fn look_like_their_entity(world: &mut World) {
    let mut materials: Vec<(Entity, Material)> = Vec::new();
    let mut visibilities: Vec<(Entity, Visibility)> = Vec::new();
    for (shape, material, visibility) in world.query::<(&Shape, Option<&Material>, Option<&Visibility>)>().iter() {
        let Some((model, parts)) = &shape.shown else { continue };
        let visibility = visibility.copied().unwrap_or_default();
        for (part, &e) in model.parts.iter().zip(parts) {
            let material = material.unwrap_or(&part.material);
            if !world.get::<&Material>(e).is_ok_and(|now| *now == *material) {
                materials.push((e, material.clone()));
            }
            if world.get::<&Visibility>(e).map_or(Visibility::Visible, |now| *now) != visibility {
                visibilities.push((e, visibility));
            }
        }
    }
    for (e, material) in materials {
        let _ = world.insert_one(e, material);
    }
    for (e, visibility) in visibilities {
        let _ = world.insert_one(e, visibility);
    }
}
