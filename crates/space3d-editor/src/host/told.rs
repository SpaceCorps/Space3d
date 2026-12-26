//! What a framed editor tells its page about the scene ([`Teller`]).

use super::edit::is_fixed;
use crate::components::{display_name, ensure_stable_id, names};
use crate::editor::{Tools, with_registry};
use crate::scene_ops::scene_entities;
use crate::sim::SimControl;
use crate::viewport::{GizmoMode, GizmoSettings, GizmoSpace};
use space3d_component_values::{Components, differences, starting_value};
use space3d_core::hecs::{Entity, World};
use space3d_core::{SystemCtx, Time, Transform};
use space3d_editor_protocol::{Component, Entity as Told, EntityKind, Event, Inspect, Selection, Space, State, Tool};
use space3d_editor_reports::Reports;
use space3d_level::shorten_floats;
use space3d_scene::{ComponentRegistry, ComponentValue, PARENT, save_entities};
use space3d_scene_outline::{FileOrder, Kind, outline};
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};

/// So many selected entities are compared for what differs between them, at most.
const COMPARED: usize = 1000;
/// The values of so many are told one by one, at most.
const EACH: usize = 200;

/// What only the host knows of the [`State`].
pub(super) struct Hosts {
    pub(super) dirty: bool,
    pub(super) grid: bool,
    /// Loads so far.
    pub(super) loads: u64,
    /// A value is being dragged.
    pub(super) setting: bool,
}

/// Tells what changed.
#[derive(Debug, Default)]
pub(super) struct Teller {
    reports: Reports,
    /// The selected entities and their ids, the primary one first.
    selected: (Vec<Entity>, Vec<String>),
    /// Where the primary one was when the game was not running.
    position: Vec<f32>,
    /// How many components were registered, and which of them can be added to something.
    offered: (usize, Vec<String>),
}

impl Teller {
    /// Tell everything again.
    pub(super) fn again(&mut self) {
        self.reports.again();
    }

    /// What there is to tell this frame.
    pub(super) fn news(
        &mut self,
        sys: &mut SystemCtx,
        t: &mut Tools,
        order: &mut FileOrder,
        hosts: &Hosts,
    ) -> Vec<Event> {
        let mut news = Vec::new();
        let (now, frame) = sys
            .resources
            .get::<Time>()
            .map_or((0.0, 0), |t| (t.elapsed_secs(), t.frame));
        let state = state(sys, t, hosts);
        let running = state.playing && !state.paused;
        news.extend(self.reports.state(state));

        // Another number whenever something may have changed: every frame while something moves.
        let mut mark = DefaultHasher::new();
        if running || hosts.setting || t.state.gizmo.is_dragging() {
            frame.hash(&mut mark);
        }
        (t.history.revision(), hosts.loads, t.state.is_playing()).hash(&mut mark);
        if self.reports.entities_due(now, mark.finish()) {
            let entities = entities(sys, order);
            news.extend(self.reports.entities(now, mark.finish(), entities));
        }

        let selection = self.selection(sys.world, t, running);
        news.extend(self.reports.selection(now, selection));

        self.selected.0.hash(&mut mark);
        let primary = self.selected.1.first().map(String::as_str);
        if self
            .reports
            .inspect_due(now, mark.finish(), primary, self.selected.0.len())
        {
            let inspect = self.inspect(sys);
            news.extend(self.reports.inspect(now, mark.finish(), inspect));
        }
        news
    }

    fn selection(&mut self, world: &mut World, t: &Tools, running: bool) -> Selection {
        // Inside the editor the primary one is the last.
        let mut selected = t.state.selection.as_slice().to_vec();
        let any = usize::from(!selected.is_empty());
        selected.rotate_right(any);
        let another = selected != self.selected.0;
        if another {
            let id = |&e: &Entity| ensure_stable_id(world, e).map(|id| id.to_string());
            let ids = selected.iter().filter_map(id).collect();
            self.selected = (selected, ids);
        }
        let Some(&primary) = self.selected.0.first() else {
            return Selection::default();
        };
        // While the game runs only a new selection is news: what moves would be a message a frame.
        if another || !running {
            // Rounded: a resting body should not count as moving.
            let round = |v: f32| match v.is_finite() {
                true => (v * 1000.0).round() / 1000.0,
                false => 0.0,
            };
            let place = world.get::<&Transform>(primary).map(|t| t.translation);
            self.position = place.map(|p| p.to_array().map(round).to_vec()).unwrap_or_default();
        }
        Selection {
            ids: self.selected.1.clone(),
            name: display_name(world, primary),
            position: self.position.clone(),
        }
    }

    fn inspect(&mut self, sys: &mut SystemCtx) -> Inspect {
        let (selected, ids) = &self.selected;
        let offered = &mut self.offered;
        let compared = &selected[..selected.len().min(COMPARED)];
        let read = with_registry(sys, |world, registry, _| {
            if offered.0 != registry.len() {
                *offered = (registry.len(), can_be_added(registry));
            }
            let mut scene = save_entities(world, registry, compared).ok()?;
            shorten_floats(&mut scene);
            Some(scene.entities.into_iter().map(|e| e.components))
        });
        let mut all = read.flatten().into_iter().flatten().map(|mut components| {
            components.remove(PARENT);
            components
        });
        let Some(first) = all.next() else {
            return Inspect::default();
        };
        let others: Vec<Components> = all.collect();
        let in_all = |name: &str| others.iter().all(|one| one.contains_key(name));
        let missing = |name: &&String| !(first.contains_key(*name) && in_all(name));
        let addable = offered.1.iter().filter(missing).cloned().collect();
        let mixed = differences(&first, &others);
        let values = (2..=EACH).contains(&selected.len()).then(|| {
            let all: Vec<&Components> = std::iter::once(&first).chain(&others).collect();
            let of_all =
                |at: &str| -> Option<Vec<ComponentValue>> { all.iter().map(|one| value_at(one, at)).collect() };
            let told = mixed.iter().filter_map(|at| Some((at.clone(), of_all(at)?)));
            told.collect::<BTreeMap<_, _>>()
        });
        let fixed = |name: &str| compared.iter().any(|&e| is_fixed(sys.world, e, name));
        let components = first
            .into_iter()
            .filter(|(name, _)| in_all(name))
            .map(|(name, value)| Component {
                fixed: fixed(&name),
                name,
                value,
            })
            .collect();
        Inspect {
            id: ids.first().cloned(),
            count: selected.len(),
            components,
            addable,
            mixed,
            values,
        }
    }
}

/// The value that a JSON pointer with the component's name first leads to. `None` for a long one, such as
/// the points of a mesh.
fn value_at(components: &Components, pointer: &str) -> Option<ComponentValue> {
    fn is_short(value: &ComponentValue, room: &mut usize) -> bool {
        *room = room.saturating_sub(1);
        *room > 0
            && match value {
                ComponentValue::Array(items) => items.iter().all(|item| is_short(item, room)),
                ComponentValue::Object(fields) => fields.values().all(|field| is_short(field, room)),
                _ => true,
            }
    }
    let rest = pointer.trim_start_matches('/');
    let (name, inside) = rest.find('/').map_or((rest, ""), |end| rest.split_at(end));
    let name = name.replace("~1", "/").replace("~0", "~");
    let value = components.get(&name)?.pointer(inside)?;
    is_short(value, &mut 100).then(|| value.clone())
}

/// The components that an inspector can offer: with something to start with, and not those that are set
/// another way.
fn can_be_added(registry: &ComponentRegistry) -> Vec<String> {
    let other_ways = ["Name", PARENT, names::VISIBILITY, names::PREFAB_INSTANCE];
    registry
        .names()
        .filter(|name| !other_ways.contains(name) && starting_value(registry, name).is_some())
        .map(str::to_owned)
        .collect()
}

/// The entities of the scene in the order of its file.
fn entities(sys: &mut SystemCtx, order: &mut FileOrder) -> Vec<Told> {
    let entities = with_registry(sys, |world, registry, _| scene_entities(world, registry)).unwrap_or_default();
    let items = outline(sys.world, &entities, order);
    let told = items.into_iter().map(|item| Told {
        id: item.id.to_string(),
        name: match item.name.is_empty() {
            true => display_name(sys.world, item.entity),
            false => item.name,
        },
        parent: item.parent.map(|id| id.to_string()),
        kind: match item.kind {
            Kind::Camera => EntityKind::Camera,
            Kind::Light => EntityKind::Light,
            Kind::Model => EntityKind::Model,
            Kind::Mesh => EntityKind::Mesh,
            Kind::Empty => EntityKind::Empty,
        },
        hidden: item.hidden,
    });
    told.collect()
}

fn state(sys: &SystemCtx, t: &Tools, hosts: &Hosts) -> State {
    let playing = t.state.is_playing();
    let (can_undo, can_redo) = (t.can_undo(), t.can_redo());
    let label = |can: bool, label: Option<&str>| label.filter(|_| can).unwrap_or_default().to_owned();
    let mut gizmo = t.state.gizmo_settings;
    State {
        playing,
        paused: playing && sys.resources.get::<SimControl>().is_none_or(|s| s.is_paused()),
        dirty: hosts.dirty,
        can_undo,
        can_redo,
        undo: label(can_undo, t.history.undo_label()),
        redo: label(can_redo, t.history.redo_label()),
        tool: match gizmo.mode {
            GizmoMode::Translate => Tool::Translate,
            GizmoMode::Rotate => Tool::Rotate,
            GizmoMode::Scale => Tool::Scale,
        },
        space: match gizmo.space {
            GizmoSpace::Local => Space::Local,
            GizmoSpace::World => Space::World,
        },
        snap: gizmo.snap,
        snap_step: *step_of(&mut gizmo),
        grid: hosts.grid,
    }
}

/// The step that the gizmo in use snaps to.
fn step_of(settings: &mut GizmoSettings) -> &mut f32 {
    match settings.mode {
        GizmoMode::Translate => &mut settings.translate_step,
        GizmoMode::Rotate => &mut settings.rotate_step_deg,
        GizmoMode::Scale => &mut settings.scale_step,
    }
}

/// Set the step that the gizmo in use snaps to, as far as the desktop's toolbar would.
pub(super) fn set_step(settings: &mut GizmoSettings, step: f64) -> Result<(), String> {
    let most = match settings.mode {
        GizmoMode::Translate => 0.001..=1000.0,
        GizmoMode::Rotate => 0.1..=180.0,
        GizmoMode::Scale => 0.001..=100.0,
    };
    if !most.contains(&step) {
        return Err(format!(
            "the snapping step goes from {} to {}",
            most.start(),
            most.end()
        ));
    }
    *step_of(settings) = step as f32;
    Ok(())
}
