//! The scene's file, which the page holds: loading what it sends and saving to it.

use super::{Host, now};
use crate::asset_browser::retry_failed;
use crate::components::{find_all_by_id, short_name, shortened};
use crate::editor::{Tools, with_registry};
use crate::scene_ops;
use space3d_core::hecs::{Entity, World};
use space3d_core::{Parent, SystemCtx};
use space3d_editor_protocol::Event;
use space3d_level_assets::LevelAssets;
use space3d_render::RenderAssets;
use space3d_scene::{ComponentRegistry, Scene, SceneFormat, StableId};
use space3d_scene_ids::{Renewed, renew_repeated};
use space3d_scene_loss::{Unknown, unknown};
use space3d_scene_outline::{FileOrder, outline};
use std::collections::HashSet;

/// A save waits so long for the next value of a drag, in seconds.
const SAVE_WAITS: f64 = 3.0;

/// The page's file could not be loaded.
pub(super) struct Broken {
    /// What the page was told then.
    pub(super) error: String,
    /// Why saving is refused: what is on screen is not that file.
    refuse_save: String,
}

impl Host {
    pub(super) fn load(&mut self, sys: &mut SystemCtx, t: &mut Tools, path: String, text: &str) {
        self.settle(sys, t);
        t.stop(sys);
        if !self.looked {
            // A page that does not say how the editor is to look expects the panels.
            t.state.bare = false;
        }
        let id = |&e: &Entity| sys.world.get::<&StableId>(e).ok().map(|id| *id);
        let selected: Vec<StableId> = t.state.selection.as_slice().iter().filter_map(id).collect();
        let (scene, spawned, renewed) = match spawn(sys, &path, text) {
            Ok(loaded) => loaded,
            Err(err) => {
                let error = format!("{path}: {err}");
                t.state.set_status(format!("load failed: {error}"));
                self.line.surely(error.clone());
                self.broken = Some(Broken {
                    error,
                    refuse_save: format!("not saved: {path} could not be loaded, and saving would replace it"),
                });
                return;
            }
        };
        self.order = FileOrder::new(scene.entities.iter().map(|e| e.id));
        let rings = cut_rings(sys.world, &spawned, &mut self.order);
        t.history.clear();
        t.state.gizmo.forget();
        // The same file again (someone else wrote it): the person stays where they were.
        let same = self.path.as_ref() == Some(&path);
        let kept = if same { selected } else { Vec::new() };
        let found = find_all_by_id(sys.world, kept.iter().copied());
        t.state.select_all(kept.iter().filter_map(|id| found.get(id).copied()));
        t.free_unused_textures(sys);
        if let Some(files) = sys.resources.get_mut::<LevelAssets>() {
            retry_failed(files);
        }
        if !same {
            self.view.open(sys);
        }
        let entities = spawned.len();
        t.state.scene_path = path.clone();
        t.state.set_status(format!("loaded {path} ({entities} entities)"));
        self.path = Some(path.clone());
        self.broken = None;
        self.loads += 1;
        self.saved = t.history.revision();
        self.line.send(Event::Loaded {
            path: path.clone(),
            entities,
        });
        for name in rings {
            self.line
                .error(format!("{path}: {name} was inside itself and is at the top level now"));
        }
        for one in renewed {
            let why = scene_ops::renewed(sys.world, &spawned, &one);
            self.line.error(format!("{path}: {why}"));
        }
    }

    /// Save, or as soon as what is being dragged has its place.
    pub(super) fn ask_to_save(&mut self, sys: &mut SystemCtx, t: &mut Tools) {
        if t.state.gizmo.is_dragging() || self.unfinished.since().is_some() {
            self.save_waits = true;
        } else {
            self.save(sys, t);
        }
    }

    pub(super) fn save_after_a_drag(&mut self, sys: &mut SystemCtx, t: &mut Tools) {
        if !self.save_waits || t.state.gizmo.is_dragging() {
            return;
        }
        // A page that forgets to say `final` gets its file too.
        let over = |since: f64| now(sys) - since >= SAVE_WAITS;
        if self.unfinished.since().is_none_or(over) {
            self.save(sys, t);
        }
    }

    /// A key in the frame starts the game: the page gets what was changed first, since it only asks for
    /// it a while after a change, and not while the game runs.
    pub(super) fn save_before_play(&mut self, sys: &mut SystemCtx, t: &mut Tools) {
        self.settle(sys, t);
        if t.history.revision() != self.saved && self.broken.is_none() {
            self.hand_over(sys, t, false);
        }
    }

    pub(super) fn save(&mut self, sys: &mut SystemCtx, t: &mut Tools) {
        self.save_waits = false;
        if let Some(broken) = &self.broken {
            let why = broken.refuse_save.clone();
            t.state.set_status(why.clone());
            self.line.surely(why);
            return;
        }
        // A scene never holds where the running game left things.
        t.stop(sys);
        self.hand_over(sys, t, true);
    }

    fn hand_over(&mut self, sys: &mut SystemCtx, t: &mut Tools, asked: bool) {
        self.unfinished.end(t);
        let path = self.path.clone().unwrap_or_else(|| t.state.scene_path.clone());
        match self.write(sys, &path) {
            Ok((text, session_only)) => {
                self.saved = t.history.revision();
                t.state.set_status(format!("saved {path}"));
                self.line.send(Event::Saved { path, text, asked });
                if session_only > 0 {
                    self.line.surely(format!(
                        "{session_only} entities have a mesh or texture that is not in the file \
                         (they need a MeshSource or TextureSource)"
                    ));
                }
            }
            Err(err) => {
                let why = format!("save failed: {err}");
                t.state.set_status(why.clone());
                self.line.surely(why);
            }
        }
    }

    /// The scene as the file's text, and how many entities have render state it cannot hold.
    fn write(&mut self, sys: &mut SystemCtx, path: &str) -> Result<(String, usize), String> {
        let (mut scene, session_only) = with_registry(sys, |world, registry, _| {
            let session_only = scene_ops::session_only_render_state(world, registry);
            scene_ops::save_scene(world, registry).map(|scene| (scene, session_only))
        })
        .ok_or("no component registry")?
        .map_err(|err| err.to_string())?;
        // The file's order, new entities after it: ids of removed entities get reused, so the
        // world's own order would move entities around in the file.
        self.order.sort_by_id(&mut scene.entities, |e| e.id);
        let bytes = scene
            .to_bytes(SceneFormat::from_path(path))
            .map_err(|err| err.to_string())?;
        let mut text = String::from_utf8(bytes).map_err(|err| err.to_string())?;
        if !text.ends_with('\n') {
            text.push('\n');
        }
        Ok((text, session_only))
    }
}

/// Put the scene of a file into the world instead of the one that is there. Nothing changes when it
/// cannot be read, or not all of it. Entities that had the id of another one have a new one.
fn spawn(sys: &mut SystemCtx, path: &str, text: &str) -> Result<(Scene, Vec<Entity>, Vec<Renewed>), String> {
    let format = SceneFormat::from_path(path);
    let mut scene = Scene::from_bytes(text.as_bytes(), format).map_err(|err| err.to_string())?;
    // The next save would take it out of the file.
    let registry = sys.resources.get::<ComponentRegistry>();
    if let Some(Unknown { at, what }) = registry.and_then(|registry| unknown(text, format, &scene, registry)) {
        let at = if at.is_empty() {
            at
        } else {
            format!("{}: ", shortened(&at))
        };
        return Err(format!("{at}this editor does not know `{}`", shortened(&what)));
    }
    // The editor goes by ids: it would delete the other one.
    let renewed = renew_repeated(&mut scene);
    let spawned = with_registry(sys, |world, registry, resources| {
        scene_ops::load_scene(world, registry, resources.get_mut::<RenderAssets>(), &scene)
    })
    .ok_or("no component registry")?
    .map_err(|err| err.to_string())?;
    Ok((scene, spawned, renewed))
}

/// Take the first of each ring of parents out of it: nothing else could be done with them. Returns
/// their names.
fn cut_rings(world: &mut World, spawned: &[Entity], order: &mut FileOrder) -> Vec<String> {
    let listed: HashSet<Entity> = spawned.iter().copied().collect();
    let items = outline(world, spawned, order);
    let has_parent = |e: Entity| world.get::<&Parent>(e).is_ok_and(|p| listed.contains(&p.0));
    let first: Vec<Entity> = items
        .iter()
        .filter(|item| item.parent.is_none() && has_parent(item.entity))
        .map(|item| item.entity)
        .collect();
    let names = first.iter().map(|&e| short_name(world, e)).collect();
    for e in first {
        let _ = world.remove_one::<Parent>(e);
    }
    names
}
