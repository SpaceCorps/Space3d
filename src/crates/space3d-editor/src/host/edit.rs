//! Changes to the scene that the page asks for. Each is one undo step, and either all of it is done
//! or nothing: an error says why not.

use super::words::{in_words, label_of_set};
use crate::asset_browser::retry;
use crate::components::{MeshSource, ensure_stable_id, find_all_by_id, names, names_of, short_name, shortened};
use crate::editor::{Tools, selection_roots, with_registry};
use crate::history::{EditCommand, Move, Under};
use crate::scene_ops::{new_material, subtrees};
use space3d_component_values::{accept_all, pointer, put, starting_value};
use space3d_core::hecs::{Entity, World};
use space3d_core::{Name, Parent, SystemCtx, Transform};
use space3d_editor_protocol::PathStep;
use space3d_level_assets::LevelAssets;
use space3d_placement::Place;
use space3d_render::{Material, Mesh3d, Visibility};
use space3d_scene::{ComponentRegistry, ComponentValue, PARENT, StableId, TRANSFORM};
use std::collections::HashSet;
use std::hash::{Hash, Hasher};

/// The longest name, in characters.
const LONGEST_NAME: usize = 256;
/// What the page sends in one go comes within so many seconds.
const AT_ONCE: f64 = 0.25;

/// Undo steps that are not done yet: what the next message may still belong to.
#[derive(Debug, Default)]
pub(super) struct Unfinished {
    /// A value that is being dragged (`final: false` so far), by the key its changes merge under, and
    /// when it last changed.
    setting: Option<(String, f64)>,
    /// A component that was added or removed just now, by the key that what follows merges under, and
    /// when.
    fresh: Option<(String, f64)>,
}

impl Unfinished {
    /// When the value that is being dragged last changed.
    pub(super) fn since(&self) -> Option<f64> {
        self.setting.as_ref().map(|(_, at)| *at)
    }

    /// End all of it: whatever comes next is another undo step.
    pub(super) fn end(&mut self, t: &mut Tools) {
        *self = Self::default();
        t.history.end_merge();
    }

    /// Whether a change under `key` still belongs to the last undo step. If not, that one is done.
    fn goes_on(&mut self, t: &mut Tools, key: &str, now: f64) -> bool {
        let setting = self.setting.take().is_some_and(|(at, _)| at == key);
        let fresh = self
            .fresh
            .take()
            .is_some_and(|(at, since)| at == key && now - since <= AT_ONCE);
        let goes_on = setting || fresh;
        if !goes_on {
            t.history.end_merge();
        }
        goes_on
    }
}

/// A key for the changes of one thing of the same entities.
fn key(what: &str, component: &str, path: &[String], ids: &[StableId]) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    ids.hash(&mut hasher);
    let path = pointer(path.iter().map(String::as_str));
    format!("{what} {component} {path} {:x}", hasher.finish())
}

fn ids_of(world: &mut World, entities: &[Entity]) -> Vec<StableId> {
    entities.iter().filter_map(|&e| ensure_stable_id(world, e)).collect()
}

/// Apply a command and record it.
fn execute(sys: &mut SystemCtx, t: &mut Tools, command: EditCommand) {
    let history = &mut *t.history;
    with_registry(sys, |world, registry, _| history.execute(command, world, registry));
}

fn is_in(registry: Option<&ComponentRegistry>, component: &str) -> Result<(), String> {
    match registry {
        Some(registry) if registry.is_serializable(component) => Ok(()),
        _ => Err(format!("there is no component {}", shortened(component))),
    }
}

/// A name as it is kept: on one line, without space around it. `None`: no name.
fn clean_name(name: &str) -> Result<Option<String>, String> {
    let name: String = name.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let name = name.trim();
    if name.chars().nth(LONGEST_NAME).is_some() {
        return Err(format!("{} is too long for a name", shortened(name)));
    }
    Ok((!name.is_empty()).then(|| name.to_owned()))
}

pub(super) fn rename(sys: &mut SystemCtx, t: &mut Tools, e: Entity, name: &str) -> Result<(), String> {
    let after = clean_name(name)?;
    let before = sys.world.get::<&Name>(e).ok().map(|n| n.0.clone());
    let Some(id) = ensure_stable_id(sys.world, e) else {
        return Ok(());
    };
    if before == after {
        return Ok(());
    }
    let label = match &after {
        Some(name) => format!("Rename to {}", shortened(name)),
        None => format!("Take the name from {}", short_name(sys.world, e)),
    };
    execute(sys, t, EditCommand::set(label, id, before.map(Name), after.map(Name)));
    Ok(())
}

pub(super) fn hide(sys: &mut SystemCtx, t: &mut Tools, entities: &[Entity], hidden: bool) {
    hide_as(sys, t, entities, hidden, None);
}

/// [`hide`], as an undo step that names `of` and not all that changed.
fn hide_as(sys: &mut SystemCtx, t: &mut Tools, entities: &[Entity], hidden: bool, of: Option<&[Entity]>) {
    let mut changed = Vec::new();
    let mut changes = Vec::new();
    for &e in entities {
        let before = sys.world.get::<&Visibility>(e).ok().map(|v| *v);
        if (before == Some(Visibility::Hidden)) == hidden {
            continue;
        }
        let after = if hidden {
            Visibility::Hidden
        } else {
            Visibility::Visible
        };
        if let Some(id) = ensure_stable_id(sys.world, e) {
            changed.push(e);
            changes.push((id, before, Some(after)));
        }
    }
    if !changes.is_empty() {
        let verb = if hidden { "Hide" } else { "Show" };
        let label = format!("{verb} {}", names_of(sys.world, of.unwrap_or(&changed)));
        execute(sys, t, EditCommand::set_many(label, changes));
    }
}

/// The H key: what is selected and all that is under it is hidden when the first selected one is
/// visible, and shown when it is not.
pub(super) fn toggle_hidden(sys: &mut SystemCtx, t: &mut Tools) {
    let selected = t.state.selection.as_slice().to_vec();
    // (Inside the editor the first one is the last.)
    let Some(&first) = selected.last() else { return };
    let hidden = sys
        .world
        .get::<&Visibility>(first)
        .is_ok_and(|v| *v == Visibility::Hidden);
    let all = subtrees(sys.world, &selected);
    hide_as(sys, t, &all, !hidden, Some(&selected));
}

pub(super) fn put_under(
    sys: &mut SystemCtx,
    t: &mut Tools,
    entities: &[Entity],
    parent: Option<Entity>,
) -> Result<(), String> {
    let moving: HashSet<Entity> = entities.iter().copied().collect();
    let above = |world: &World, e: Entity| world.get::<&Parent>(e).ok().map(|p| p.0);
    let mut seen = HashSet::new();
    let mut at = parent;
    while let Some(up) = at.filter(|&up| seen.insert(up)) {
        if moving.contains(&up) {
            let up = short_name(sys.world, up);
            return Err(format!("{up} cannot go under itself or something inside it"));
        }
        at = above(sys.world, up);
    }
    let there = parent.map_or(Place::ORIGIN, |parent| Place::of(sys.world, parent));
    let parent_id = parent.and_then(|parent| ensure_stable_id(sys.world, parent));
    let mut moved = Vec::new();
    let mut moves = Vec::new();
    // Those under another one of them stay with it.
    for e in selection_roots(sys.world, entities) {
        let old = above(sys.world, e).filter(|&old| sys.world.contains(old));
        if old == parent {
            continue;
        }
        let before = sys.world.get::<&Transform>(e).ok().map(|t| *t);
        let after = match before {
            Some(_) => Some(Place::of(sys.world, e).under(&there).ok_or_else(|| {
                format!(
                    "{} would lose its place: what it goes under has no size",
                    short_name(sys.world, e)
                )
            })?),
            None => None,
        };
        let old = old.and_then(|old| ensure_stable_id(sys.world, old));
        let Some(id) = ensure_stable_id(sys.world, e) else {
            continue;
        };
        moved.push(e);
        moves.push(Move {
            id,
            before: Under {
                parent: old,
                transform: before,
            },
            after: Under {
                parent: parent_id,
                transform: after,
            },
        });
    }
    if !moves.is_empty() {
        let what = names_of(sys.world, &moved);
        let label = match parent {
            Some(parent) => format!("Put {what} under {}", short_name(sys.world, parent)),
            None => format!("Move {what} to the top level"),
        };
        execute(sys, t, EditCommand::moved(label, moves));
    }
    Ok(())
}

/// What to set in a component.
pub(super) enum New {
    /// The same for all of the entities.
    Same(ComponentValue),
    /// One for each of them, in their order.
    Each(Vec<ComponentValue>),
}

/// A value for a component of several entities.
pub(super) struct Setting<'a> {
    pub(super) component: &'a str,
    pub(super) path: &'a [PathStep],
    pub(super) value: New,
    /// No other value follows for the same undo step.
    pub(super) last: bool,
}

pub(super) fn set(
    sys: &mut SystemCtx,
    t: &mut Tools,
    unfinished: &mut Unfinished,
    now: f64,
    entities: &[Entity],
    setting: Setting,
) -> Result<(), String> {
    let Setting {
        component,
        path,
        value,
        last,
    } = setting;
    if entities.is_empty() {
        return Ok(());
    }
    let steps: Vec<String> = path.iter().map(ToString::to_string).collect();
    let ids = ids_of(sys.world, entities);
    let key = key("set", component, &steps, &ids);
    let goes_on = unfinished.goes_on(t, &key, now);
    if goes_on && !last {
        // Whatever comes of this one, the drag goes on.
        unfinished.setting = Some((key.clone(), now));
    }
    let end = |t: &mut Tools| {
        if last {
            t.history.end_merge();
        }
    };
    let changed = values(sys, entities, component, &steps, value);
    let (before, after) = match changed {
        Ok(changed) => changed,
        Err(why) => {
            end(t);
            return Err(why);
        }
    };
    if !last {
        unfinished.setting = Some((key.clone(), now));
    }
    if before == after {
        end(t);
        return Ok(());
    }
    let of = names_of(sys.world, entities);
    let shown = after.first().and_then(Option::as_ref).filter(|_| steps.is_empty());
    let label = label_of_set(component, path, shown, &of);
    // A model from a file has the materials of the file.
    let from_file = |value: &Option<ComponentValue>| value.as_ref().is_some_and(|value| value.get("File").is_some());
    let shapes: Vec<Entity> = entities
        .iter()
        .zip(&after)
        .filter(|(_, value)| !from_file(value))
        .map(|(&e, _)| e)
        .collect();
    if let Some(files) = sys.resources.get_mut::<LevelAssets>() {
        for path in after.iter().filter_map(|value| file_of(component, value.as_ref()?)) {
            retry(files, path);
        }
    }
    let zip = |values: Vec<Option<ComponentValue>>| ids.iter().copied().zip(values).collect::<Vec<_>>();
    let mut command = EditCommand::set_values(label.clone(), component, zip(before), zip(after));
    if let Some(material) = material_too(sys.world, &shapes, component) {
        command = EditCommand::group(label.clone(), vec![material, command]);
    }
    execute(sys, t, command.merge_key(key));
    if goes_on && component == "Name" {
        t.history.relabel(label);
    }
    end(t);
    Ok(())
}

/// The file that a component's value names.
fn file_of<'a>(component: &str, value: &'a ComponentValue) -> Option<&'a str> {
    let named = match component {
        names::MESH_SOURCE => value.get("File")?,
        names::TEXTURE_SOURCE => value,
        _ => return None,
    };
    named.get("path")?.as_str()
}

type Values = Vec<Option<ComponentValue>>;

/// The component's value in each of the entities, and what it becomes.
fn values(
    sys: &mut SystemCtx,
    entities: &[Entity],
    component: &str,
    path: &[String],
    value: New,
) -> Result<(Values, Values), String> {
    let registry = sys.resources.get::<ComponentRegistry>();
    is_in(registry, component)?;
    let registry = registry.ok_or("no component registry")?;
    if component == PARENT {
        return Err("what something is under is not set as a value".into());
    }
    let mut before = Vec::with_capacity(entities.len());
    for &e in entities {
        before.push(match registry.value(sys.world, e, component) {
            None => None,
            Some(value) => Some(value.map_err(|err| err.to_string())?),
        });
    }
    let mut new = match value {
        New::Same(value) => vec![value; entities.len()],
        New::Each(values) => values,
    };
    // An empty name takes the name away.
    let mut taken = vec![false; entities.len()];
    if component == "Name" && path.is_empty() {
        for (value, taken) in new.iter_mut().zip(&mut taken) {
            if let Some(name) = value.as_str() {
                let name = clean_name(name)?;
                *taken = name.is_none();
                *value = name.unwrap_or_default().into();
            }
        }
    }
    let mut asked = Vec::with_capacity(entities.len());
    for ((&e, before), value) in entities.iter().zip(&before).zip(new) {
        if before.is_none() && !path.is_empty() {
            return Err(format!("{} has no {}", short_name(sys.world, e), in_words(component)));
        }
        let mut whole = before.clone().unwrap_or_default();
        put(&mut whole, path, value).map_err(|why| format!("{component}: {}", shortened(&why)))?;
        asked.push(whole);
    }
    let after = accept_all(registry, component, &asked)?;
    let after = after
        .into_iter()
        .zip(taken)
        .map(|(value, taken)| (!taken).then_some(value));
    Ok((before, after.collect()))
}

/// What a `component` cannot be seen without: a material for those that have none.
fn material_too(world: &mut World, entities: &[Entity], component: &str) -> Option<EditCommand> {
    let material = match component {
        names::MESH_SOURCE => new_material(),
        names::TEXTURE_SOURCE => Material::default(),
        _ => return None,
    };
    let has = |world: &World, e: Entity| world.satisfies::<&Material>(e);
    let without: Vec<Entity> = entities.iter().copied().filter(|&e| !has(world, e)).collect();
    if entities.is_empty() {
        return None;
    }
    let (without, all) = (ids_of(world, &without), ids_of(world, entities));
    Some(EditCommand::new(
        "Material",
        move |world, _| {
            for e in find_all_by_id(world, without.iter().copied()).into_values() {
                let _ = world.remove_one::<Material>(e);
            }
        },
        // (Merged into an undo step that brought it, this is all that is done again.)
        move |world, _| {
            for e in find_all_by_id(world, all.iter().copied()).into_values() {
                if !has(world, e) {
                    let _ = world.insert_one(e, material.clone());
                }
            }
        },
    ))
}

pub(super) fn add_component(
    sys: &mut SystemCtx,
    t: &mut Tools,
    unfinished: &mut Unfinished,
    now: f64,
    entities: &[Entity],
    component: &str,
) -> Result<(), String> {
    let registry = sys.resources.get::<ComponentRegistry>();
    is_in(registry, component)?;
    if component == PARENT {
        return Err("something is put under another one with parent".into());
    }
    let has = |e: &Entity| registry.and_then(|r| r.value(sys.world, *e, component)).is_some();
    let without: Vec<Entity> = entities.iter().copied().filter(|e| !has(e)).collect();
    if without.is_empty() {
        return match entities {
            [] => Ok(()),
            all => Err(format!(
                "{} already has a {}",
                names_of(sys.world, all),
                in_words(component)
            )),
        };
    }
    let start = registry
        .and_then(|registry| starting_value(registry, component))
        .ok_or_else(|| format!("only the game's code can add a {}", in_words(component)))?;
    let ids = ids_of(sys.world, &without);
    let of = names_of(sys.world, &without);
    // Taken away and added again: back to how it starts.
    let reset = key("remove", component, &[], &ids);
    if unfinished.goes_on(t, &reset, now) && t.history.merging() == Some(&reset) {
        let set = values_for(&ids, Some(&start));
        let command = EditCommand::set_values("Reset", component, values_for(&ids, None), set);
        execute(sys, t, command.merge_key(reset));
        t.history.relabel(format!("Reset {} of {of}", in_words(component)));
        t.history.end_merge();
        return Ok(());
    }
    let label = format!("Add {} to {of}", in_words(component));
    let set = values_for(&ids, Some(&start));
    let mut command = EditCommand::set_values(label.clone(), component, values_for(&ids, None), set);
    if let Some(material) = material_too(sys.world, &without, component) {
        command = EditCommand::group(label, vec![material, command]);
    }
    // What it is set to right after belongs to it.
    let whole = key("set", component, &[], &ids);
    execute(sys, t, command.merge_key(whole.clone()));
    unfinished.fresh = Some((whole, now));
    Ok(())
}

fn values_for(ids: &[StableId], value: Option<&ComponentValue>) -> Vec<(StableId, Option<ComponentValue>)> {
    ids.iter().map(|id| (*id, value.cloned())).collect()
}

/// Whether an entity needs a component, which can then not be taken away.
pub(super) fn is_fixed(world: &World, e: Entity, component: &str) -> bool {
    // (Without one a model from a file has the materials of the file.)
    let has_mesh = || match world.get::<&MeshSource>(e) {
        Ok(source) => source.file_path().is_none(),
        Err(_) => world.satisfies::<&Mesh3d>(e),
    };
    match component {
        "Name" => true,
        TRANSFORM => true,
        names::MATERIAL => has_mesh(),
        _ => false,
    }
}

pub(super) fn remove_component(
    sys: &mut SystemCtx,
    t: &mut Tools,
    unfinished: &mut Unfinished,
    now: f64,
    entities: &[Entity],
    component: &str,
) -> Result<(), String> {
    let registry = sys.resources.get::<ComponentRegistry>();
    is_in(registry, component)?;
    if component == PARENT || entities.iter().any(|&e| is_fixed(sys.world, e, component)) {
        return Err(format!("the {} cannot be removed", in_words(component)));
    }
    let mut with = Vec::new();
    let mut before = Vec::new();
    for &e in entities {
        if let Some(value) = registry.and_then(|registry| registry.value(sys.world, e, component)) {
            with.push(e);
            before.push(Some(value.map_err(|err| err.to_string())?));
        }
    }
    if with.is_empty() {
        return match entities {
            [] => Ok(()),
            all => Err(format!("{} has no {}", names_of(sys.world, all), in_words(component))),
        };
    }
    let ids = ids_of(sys.world, &with);
    let key = key("remove", component, &[], &ids);
    unfinished.end(t);
    let label = format!("Remove {} from {}", in_words(component), names_of(sys.world, &with));
    let before = ids.iter().copied().zip(before).collect();
    let command = EditCommand::set_values(label, component, before, values_for(&ids, None));
    execute(sys, t, command.merge_key(key.clone()));
    unfinished.fresh = Some((key, now));
    Ok(())
}
