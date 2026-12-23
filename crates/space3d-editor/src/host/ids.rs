//! The entities that the page means by their ids.

use crate::components::{EditorInternal, find_all_by_id, shortened};
use space3d_core::Parent;
use space3d_core::hecs::{Entity, World};
use space3d_level::RuntimeOnly;
use space3d_scene::StableId;
use std::collections::{HashMap, HashSet};

/// The entities of the scene with these ids, each once, in their order, and the ids that none has.
pub(super) fn look_up<'a>(world: &World, ids: &'a [String]) -> (Vec<Entity>, Vec<&'a str>) {
    let read = |id: &str| -> Option<StableId> { serde_json::from_value(id.into()).ok() };
    let read: Vec<(&str, Option<StableId>)> = ids.iter().map(|id| (id.as_str(), read(id))).collect();
    let found: HashMap<StableId, Entity> = find_all_by_id(world, read.iter().filter_map(|(_, id)| *id));
    let mut seen = HashSet::new();
    let (mut entities, mut unknown) = (Vec::new(), Vec::new());
    for (text, id) in read {
        match id
            .and_then(|id| found.get(&id).copied())
            .filter(|&e| of_the_scene(world, e))
        {
            Some(e) if seen.insert(e) => entities.push(e),
            Some(_) => {}
            None => unknown.push(text),
        }
    }
    (entities, unknown)
}

/// The entities with these ids; an error when one of them is not there.
pub(super) fn all_of(world: &World, ids: &[String]) -> Result<Vec<Entity>, String> {
    let (entities, unknown) = look_up(world, ids);
    if unknown.is_empty() {
        Ok(entities)
    } else {
        Err(missing(&unknown))
    }
}

/// The entities with these ids, one for each; an error when one of them is not there or comes twice.
pub(super) fn each_of(world: &World, ids: &[String]) -> Result<Vec<Entity>, String> {
    let entities = all_of(world, ids)?;
    if entities.len() == ids.len() {
        Ok(entities)
    } else {
        Err("a value is given twice for the same entity".into())
    }
}

/// The entity with this id.
pub(super) fn one(world: &World, id: &str) -> Result<Entity, String> {
    let ids = [id.to_owned()];
    let found = all_of(world, &ids)?.first().copied();
    found.ok_or_else(|| missing(&[id]))
}

/// Says that there is nothing with these ids.
pub(super) fn missing(ids: &[&str]) -> String {
    let first = shortened(ids.first().copied().unwrap_or_default());
    match ids.len() {
        0 | 1 => format!("nothing in the scene has the id {first}"),
        n => format!("nothing in the scene has {n} of the ids, such as {first}"),
    }
}

/// Neither the editor's own nor something that only exists while the game runs.
fn of_the_scene(world: &World, e: Entity) -> bool {
    let mut seen = HashSet::new();
    let mut at = Some(e);
    while let Some(up) = at.filter(|&up| seen.insert(up)) {
        if world.satisfies::<&RuntimeOnly>(up) {
            return false;
        }
        at = world
            .get::<&Parent>(up)
            .ok()
            .map(|p| p.0)
            .filter(|&p| world.contains(p));
    }
    !world.satisfies::<&EditorInternal>(e)
}
