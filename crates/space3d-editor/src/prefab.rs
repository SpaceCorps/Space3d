//! Prefabs: reusable entity subtrees stored as `<name>.prefab.ron` files.
//!
//! * [`prefab_from_entity`] captures an entity and its descendants as a [`Prefab`] (without
//!   the root's own `Transform`, `Parent` and [`PrefabInstance`], which are per instance).
//! * [`create_prefab`] writes that prefab to `<asset_dir>/<name>.prefab.ron` in the background
//!   and tags the root with [`PrefabInstance`] (undoable).
//! * [`instantiate_prefab`] reads a prefab file in the background and spawns it with fresh ids
//!   at a transform, tagging the new root with [`PrefabInstance`] (one undo step).
//! * [`apply_prefab`] writes an instance's current subtree back to its file and makes every
//!   other instance of that file match (each keeps its root `Transform` / `Parent`) — one undo
//!   step that also restores the previous file contents. [`revert_prefab`] re-spawns an
//!   instance from its file (undoable).
//!
//! File I/O never blocks the frame: reads and writes are queued in [`AssetJobs`] and finished
//! by [`crate::poll_editor_assets`] (add [`crate::EditorAssetsPlugin`]). On the web reading and
//! writing prefab files is unsupported and these functions return an error.

use crate::asset_browser::AssetJobs;
use crate::components::{display_name, ensure_stable_id, find_by_id};
use crate::files::sanitize_file_name;
use crate::history::{EditCommand, EditorHistory, EntitySnapshot};
use crate::scene_ops::subtree;
use serde::{Deserialize, Serialize};
use space3d_core::hecs::{Entity, World};
use space3d_core::{Parent, SystemCtx, Transform};
use space3d_render::{Material, Mesh3d};
use space3d_scene::{
    ComponentRegistry, Prefab, Scene, SceneEntity, SceneError, SpawnOptions, StableId, TRANSFORM, save_entities,
};
use space3d_tasks::Task;
use std::path::{Path, PathBuf};

/// File suffix of prefab files.
pub const PREFAB_SUFFIX: &str = ".prefab.ron";

/// Marks the root of a prefab instance: the prefab file it was spawned from. Saved in scenes
/// (as `"PrefabInstance"`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrefabInstance {
    /// Prefab file path (as given when instancing / creating).
    pub path: String,
}

/// What the prefab inspector section asks for (see [`prefab_section_ui`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PrefabAction {
    /// Write this instance back to its prefab file and update the other instances
    /// ([`apply_prefab`]).
    Apply(Entity),
    /// Re-spawn this instance from its prefab file ([`revert_prefab`]).
    Revert(Entity),
    /// Show the prefab file in the asset browser ([`crate::AssetBrowser::reveal`]).
    SelectAsset(PathBuf),
}

/// A queued prefab operation waiting for its file read.
pub(crate) enum PrefabJob {
    Instantiate {
        path: String,
        at: Transform,
        parent: Option<StableId>,
    },
    Apply {
        root: StableId,
        path: String,
    },
    Revert {
        root: StableId,
        path: String,
    },
}

/// Path of the prefab file for `name` in `asset_dir`: `<asset_dir>/<name>.prefab.ron` (the
/// name sanitized for the file system).
pub fn prefab_path(asset_dir: &Path, name: &str) -> PathBuf {
    let stem = sanitize_file_name(name.trim());
    let stem = if stem.is_empty() { "prefab".to_owned() } else { stem };
    asset_dir.join(format!("{stem}{PREFAB_SUFFIX}"))
}

/// A path as stored in components (forward slashes, so scene files are portable).
pub(crate) fn path_string(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Capture `root` and its descendants as a prefab. The root's `Transform`, `Parent` and
/// [`PrefabInstance`] are left out (they belong to each instance).
pub fn prefab_from_entity(world: &World, registry: &ComponentRegistry, root: Entity) -> Result<Prefab, SceneError> {
    let mut prefab = Prefab::from_world(world, registry, root)?;
    if let Some(r) = prefab.scene.entities.first_mut() {
        r.components.remove(TRANSFORM);
        r.components.remove(crate::components::names::PREFAB_INSTANCE);
    }
    Ok(prefab)
}

/// Parse a prefab file's bytes (RON, or JSON for `.json` paths).
pub fn parse_prefab(path: &str, bytes: &[u8]) -> Result<Prefab, String> {
    let format = space3d_scene::SceneFormat::from_path(path);
    Scene::from_bytes(bytes, format)
        .map(Prefab::new)
        .map_err(|e| format!("{path}: {e}"))
}

/// Read and parse a prefab file in the background.
pub(crate) fn read_prefab(path: String) -> Task<Result<Prefab, String>> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        crate::files::read_file_with(path, |p, bytes| parse_prefab(p, &bytes))
    }
    #[cfg(target_arch = "wasm32")]
    {
        space3d_tasks::spawn_compute(move || Err(format!("{path}: reading prefab files is not supported on the web")))
    }
}

/// Serialize and write a prefab file in the background.
pub(crate) fn write_prefab(path: String, prefab: Prefab) -> Task<Result<String, String>> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        crate::files::write_file_with(path, move || {
            prefab.scene.to_ron().map(String::into_bytes).map_err(|e| e.to_string())
        })
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = prefab;
        space3d_tasks::spawn_compute(move || Err(format!("{path}: writing prefab files is not supported on the web")))
    }
}

fn unsupported_on_web() -> Result<(), String> {
    if cfg!(target_arch = "wasm32") {
        Err("prefab files are not supported on the web (no local file system)".into())
    } else {
        Ok(())
    }
}

fn jobs<'a>(sys: &'a mut SystemCtx<'_>) -> &'a mut AssetJobs {
    if !sys.resources.contains::<AssetJobs>() {
        sys.resources.insert(AssetJobs::default());
    }
    sys.resources.expect_mut::<AssetJobs>()
}

/// Turn `root` (with descendants) into a prefab: write `<asset_dir>/<name>.prefab.ron` in the
/// background (completion is reported in [`AssetJobs::take_messages`]) and tag the root with
/// [`PrefabInstance`] (one undo step; undo does not delete the file). Returns the file path.
pub fn create_prefab(
    sys: &mut SystemCtx,
    history: &mut EditorHistory,
    root: Entity,
    asset_dir: &Path,
) -> Result<String, String> {
    unsupported_on_web()?;
    if !sys.world.contains(root) {
        return Err("entity no longer exists".into());
    }
    let registry = sys
        .resources
        .get::<ComponentRegistry>()
        .ok_or("no ComponentRegistry resource")?;
    let prefab = prefab_from_entity(sys.world, registry, root).map_err(|e| e.to_string())?;
    let path = path_string(&prefab_path(asset_dir, &display_name(sys.world, root)));
    let id = ensure_stable_id(sys.world, root).ok_or("entity no longer exists")?;
    let before = sys.world.get::<&PrefabInstance>(root).ok().map(|p| (*p).clone());
    let after = PrefabInstance { path: path.clone() };
    let _ = sys.world.insert_one(root, after.clone());
    history.push(EditCommand::set("Create prefab", id, before, Some(after)));
    let task = write_prefab(path.clone(), prefab);
    jobs(sys).writes.push(format!("prefab {path}"), task);
    Ok(path)
}

/// Spawn the prefab file at `path` at `at` (under `parent`, if any) once it has been read in
/// the background. The new root gets [`PrefabInstance`]; the spawn is one undo step. Spawned
/// roots are reported by [`AssetJobs::take_spawned`].
pub fn instantiate_prefab(
    sys: &mut SystemCtx,
    path: &str,
    at: Transform,
    parent: Option<Entity>,
) -> Result<(), String> {
    unsupported_on_web()?;
    let parent = match parent {
        Some(p) if sys.world.contains(p) => ensure_stable_id(sys.world, p),
        _ => None,
    };
    let task = read_prefab(path.to_owned());
    jobs(sys).prefab_reads.push((
        PrefabJob::Instantiate {
            path: path.to_owned(),
            at,
            parent,
        },
        task,
    ));
    Ok(())
}

fn instance_of(world: &mut World, root: Entity) -> Result<(StableId, String), String> {
    let path = world
        .get::<&PrefabInstance>(root)
        .map(|p| p.path.clone())
        .map_err(|_| "entity is not a prefab instance")?;
    let id = ensure_stable_id(world, root).ok_or("entity no longer exists")?;
    Ok((id, path))
}

/// "Apply to prefab": once the current file has been read (for undo), write `root`'s current
/// subtree to its prefab file and update every other instance of that file in the world
/// (keeping each one's root `Transform` / `Parent`) — one undo step, which also restores the
/// previous file contents.
pub fn apply_prefab(sys: &mut SystemCtx, root: Entity) -> Result<(), String> {
    unsupported_on_web()?;
    let (id, path) = instance_of(sys.world, root)?;
    let task = read_prefab(path.clone());
    jobs(sys).prefab_reads.push((PrefabJob::Apply { root: id, path }, task));
    Ok(())
}

/// "Revert": re-spawn `root`'s subtree from its prefab file (keeping the root's `Transform` /
/// `Parent`) once the file has been read. Undoable.
pub fn revert_prefab(sys: &mut SystemCtx, root: Entity) -> Result<(), String> {
    unsupported_on_web()?;
    let (id, path) = instance_of(sys.world, root)?;
    let task = read_prefab(path.clone());
    jobs(sys)
        .prefab_reads
        .push((PrefabJob::Revert { root: id, path }, task));
    Ok(())
}

/// Run a [`PrefabAction`] from [`prefab_section_ui`]. `SelectAsset` is returned as the path to
/// reveal in the asset browser (`Ok(Some(path))`); the others queue their job (`Ok(None)`).
pub fn run_prefab_action(sys: &mut SystemCtx, action: &PrefabAction) -> Result<Option<PathBuf>, String> {
    match action {
        PrefabAction::Apply(e) => apply_prefab(sys, *e).map(|_| None),
        PrefabAction::Revert(e) => revert_prefab(sys, *e).map(|_| None),
        PrefabAction::SelectAsset(p) => Ok(Some(p.clone())),
    }
}

/// Inspector section for prefab instances: "Prefab: path" with Apply / Revert / Select asset.
/// Draws nothing (and returns `None`) when `entity` is not an instance root.
pub fn prefab_section_ui(ui: &mut egui::Ui, world: &World, entity: Entity) -> Option<PrefabAction> {
    let path = world.get::<&PrefabInstance>(entity).ok()?.path.clone();
    let mut action = None;
    ui.group(|ui| {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Prefab").strong());
            ui.add(egui::Label::new(egui::RichText::new(&path).monospace()).truncate())
                .on_hover_text(&path);
        });
        ui.horizontal(|ui| {
            if ui
                .button("Apply")
                .on_hover_text("Write this instance to the prefab file and update the other instances")
                .clicked()
            {
                action = Some(PrefabAction::Apply(entity));
            }
            if ui
                .button("Revert")
                .on_hover_text("Re-spawn this instance from the prefab file")
                .clicked()
            {
                action = Some(PrefabAction::Revert(entity));
            }
            if ui.button("Select asset").clicked() {
                action = Some(PrefabAction::SelectAsset(PathBuf::from(&path)));
            }
        });
    });
    action
}

/// Snapshot of one entity for subtree replacement (registered components + session-local
/// render components).
#[derive(Clone, Debug)]
struct Snap {
    scene: SceneEntity,
    mesh: Option<Mesh3d>,
    material: Option<Material>,
}

fn capture(world: &mut World, registry: &ComponentRegistry, entities: &[Entity]) -> Vec<Snap> {
    for &e in entities {
        ensure_stable_id(world, e);
        if let Ok(p) = world.get::<&Parent>(e).map(|p| p.0) {
            ensure_stable_id(world, p);
        }
    }
    let Ok(scene) = save_entities(world, registry, entities) else {
        return Vec::new();
    };
    scene
        .entities
        .into_iter()
        .zip(entities)
        .map(|(se, &e)| Snap {
            scene: se,
            mesh: world.get::<&Mesh3d>(e).ok().map(|m| *m),
            material: world.get::<&Material>(e).ok().map(|m| (*m).clone()),
        })
        .collect()
}

fn despawn_snaps(world: &mut World, snaps: &[Snap]) {
    for s in snaps {
        if let Some(e) = find_by_id(world, s.scene.id) {
            let _ = world.despawn(e);
        }
    }
}

fn restore_snaps(world: &mut World, registry: &ComponentRegistry, snaps: &[Snap]) {
    let scene = Scene {
        entities: snaps.iter().map(|s| s.scene.clone()).collect(),
    };
    match scene.spawn_into(world, registry) {
        Ok(spawned) => {
            for (e, s) in spawned.into_iter().zip(snaps) {
                if let Some(m) = s.mesh {
                    let _ = world.insert_one(e, m);
                }
                if let Some(m) = &s.material {
                    let _ = world.insert_one(e, m.clone());
                }
            }
        }
        Err(err) => tracing::warn!("editor: could not restore prefab instance: {err}"),
    }
}

/// One replaced instance subtree: before / after snapshots (the root keeps its stable id).
#[derive(Clone, Debug)]
struct Replaced {
    old: Vec<Snap>,
    new: Vec<Snap>,
}

impl Replaced {
    fn undo(&self, world: &mut World, registry: &ComponentRegistry) {
        despawn_snaps(world, &self.new);
        restore_snaps(world, registry, &self.old);
    }
    fn redo(&self, world: &mut World, registry: &ComponentRegistry) {
        despawn_snaps(world, &self.old);
        restore_snaps(world, registry, &self.new);
    }
}

/// Replace the instance subtree under `root` by a fresh spawn of `prefab`. The new root keeps
/// the old root's stable id, `Transform`, `Parent` and [`PrefabInstance`].
fn replace_instance(
    world: &mut World,
    registry: &ComponentRegistry,
    root: Entity,
    prefab: &Prefab,
) -> Result<Replaced, String> {
    let root_id = ensure_stable_id(world, root).ok_or("entity no longer exists")?;
    let keep_transform = world.get::<&Transform>(root).ok().map(|t| *t);
    let keep_parent = world.get::<&Parent>(root).ok().map(|p| p.0);
    let keep_instance = world.get::<&PrefabInstance>(root).ok().map(|p| (*p).clone());
    let old_entities = subtree(world, root);
    let old = capture(world, registry, &old_entities);
    let spawned = prefab
        .scene
        .spawn_with(
            world,
            registry,
            &SpawnOptions {
                fresh_ids: true,
                root_transform: None,
            },
        )
        .map_err(|e| e.to_string())?;
    let Some(&new_root) = spawned.first() else {
        return Err("the prefab is empty".into());
    };
    for e in old_entities {
        let _ = world.despawn(e);
    }
    let _ = world.insert_one(new_root, root_id);
    let _ = world.remove_one::<Parent>(new_root);
    if let Some(t) = keep_transform {
        let _ = world.insert_one(new_root, t);
    }
    if let Some(p) = keep_parent.filter(|p| world.contains(*p)) {
        let _ = world.insert_one(new_root, Parent(p));
    }
    if let Some(i) = keep_instance {
        let _ = world.insert_one(new_root, i);
    }
    let new_entities = subtree(world, new_root);
    let new = capture(world, registry, &new_entities);
    Ok(Replaced { old, new })
}

/// Spawn `prefab` (read from `path`) at `at` under `parent`, tag the root and record one undo
/// step. Returns the spawned entities (root first).
pub fn spawn_prefab_instance(
    world: &mut World,
    registry: &ComponentRegistry,
    history: &mut EditorHistory,
    prefab: &Prefab,
    path: &str,
    at: Transform,
    parent: Option<Entity>,
) -> Result<Vec<Entity>, String> {
    let spawned = prefab.instantiate(world, registry, at).map_err(|e| e.to_string())?;
    let Some(&root) = spawned.first() else {
        return Err(format!("{path}: the prefab is empty"));
    };
    let _ = world.insert_one(root, PrefabInstance { path: path.to_owned() });
    if let Some(p) = parent.filter(|p| world.contains(*p) && *p != root) {
        ensure_stable_id(world, p);
        let _ = world.insert_one(root, Parent(p));
    }
    let snaps: Vec<EntitySnapshot> = spawned
        .iter()
        .filter_map(|&e| EntitySnapshot::capture(world, registry, e))
        .collect();
    let name = Path::new(path)
        .file_name()
        .map_or_else(|| path.to_owned(), |n| n.to_string_lossy().into_owned());
    history.push(EditCommand::spawned(format!("Instantiate {name}"), snaps));
    Ok(spawned)
}

/// Write `prefab` to `path` from an undo/redo closure (fire and forget: the write runs in the
/// background; failures are logged).
fn write_detached(path: &str, prefab: &Prefab) {
    let task = write_prefab(path.to_owned(), prefab.clone());
    // Dropping the task does not cancel it: the compute pool still runs the write.
    drop(task);
}

/// The other instance roots of `path` (excluding `except`).
fn instances_of(world: &World, path: &str, except: Entity) -> Vec<Entity> {
    let mut out: Vec<Entity> = world
        .query::<(Entity, &PrefabInstance)>()
        .iter()
        .filter(|(e, i)| *e != except && i.path == path)
        .map(|(e, _)| e)
        .collect();
    out.sort_unstable_by_key(|e| e.id());
    out
}

/// Apply `root` to its prefab file now. `old_file` is the file's current contents (for undo).
/// Returns the updated other instance roots.
pub(crate) fn apply_now(
    world: &mut World,
    registry: &ComponentRegistry,
    history: &mut EditorHistory,
    root: Entity,
    path: &str,
    old_file: Option<Prefab>,
    jobs: &mut AssetJobs,
) -> Result<Vec<Entity>, String> {
    let prefab = prefab_from_entity(world, registry, root).map_err(|e| e.to_string())?;
    let mut replaced = Vec::new();
    let mut updated = Vec::new();
    for other in instances_of(world, path, root) {
        // The source subtree may contain nested instances of the same file: skip those.
        if subtree(world, root).contains(&other) {
            continue;
        }
        match replace_instance(world, registry, other, &prefab) {
            Ok(r) => {
                if let Some(id) = r.new.first().map(|s| s.scene.id)
                    && let Some(e) = find_by_id(world, id)
                {
                    updated.push(e);
                }
                replaced.push(r);
            }
            Err(err) => jobs
                .messages
                .push(format!("{path}: could not update an instance: {err}")),
        }
    }
    jobs.writes
        .push(format!("prefab {path}"), write_prefab(path.to_owned(), prefab.clone()));
    let (p_undo, p_redo) = (path.to_owned(), path.to_owned());
    let (r_undo, r_redo) = (replaced.clone(), replaced);
    let new_file = prefab;
    history.push(EditCommand::new(
        "Apply to prefab",
        move |w, r| {
            for x in r_undo.iter().rev() {
                x.undo(w, r);
            }
            if let Some(old) = &old_file {
                write_detached(&p_undo, old);
            }
        },
        move |w, r| {
            for x in &r_redo {
                x.redo(w, r);
            }
            write_detached(&p_redo, &new_file);
        },
    ));
    Ok(updated)
}

/// Revert `root` to `prefab` now (one undo step). Returns the new root.
pub(crate) fn revert_now(
    world: &mut World,
    registry: &ComponentRegistry,
    history: &mut EditorHistory,
    root: Entity,
    prefab: &Prefab,
) -> Result<Entity, String> {
    let replaced = replace_instance(world, registry, root, prefab)?;
    let id = replaced.new.first().map(|s| s.scene.id).ok_or("the prefab is empty")?;
    let (a, b) = (replaced.clone(), replaced);
    history.push(EditCommand::new(
        "Revert prefab instance",
        move |w, r| a.undo(w, r),
        move |w, r| b.redo(w, r),
    ));
    find_by_id(world, id).ok_or_else(|| "reverted instance missing".into())
}

/// Finish a prefab job whose file read completed.
pub(crate) fn finish_job(
    world: &mut World,
    registry: &ComponentRegistry,
    history: &mut EditorHistory,
    job: PrefabJob,
    read: Result<Prefab, String>,
    jobs: &mut AssetJobs,
) {
    match job {
        PrefabJob::Instantiate { path, at, parent } => {
            let result = read.and_then(|prefab| {
                let parent = parent.and_then(|id| find_by_id(world, id));
                spawn_prefab_instance(world, registry, history, &prefab, &path, at, parent)
            });
            match result {
                Ok(spawned) => {
                    jobs.messages.push(format!("instantiated {path}"));
                    jobs.spawned.push(spawned[0]);
                }
                Err(err) => jobs.messages.push(err),
            }
        }
        PrefabJob::Apply { root, path } => {
            let Some(e) = find_by_id(world, root) else {
                jobs.messages.push(format!("{path}: the instance no longer exists"));
                return;
            };
            // A missing / unreadable file is simply overwritten (undo then leaves it as is).
            match apply_now(world, registry, history, e, &path, read.ok(), jobs) {
                Ok(updated) => jobs
                    .messages
                    .push(format!("applied to {path} ({} other instances updated)", updated.len())),
                Err(err) => jobs.messages.push(format!("{path}: {err}")),
            }
        }
        PrefabJob::Revert { root, path } => {
            let Some(e) = find_by_id(world, root) else {
                jobs.messages.push(format!("{path}: the instance no longer exists"));
                return;
            };
            match read.and_then(|prefab| revert_now(world, registry, history, e, &prefab)) {
                Ok(_) => jobs.messages.push(format!("reverted instance of {path}")),
                Err(err) => jobs.messages.push(format!("{path}: {err}")),
            }
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::asset_browser::{EditorAssetsPlugin, poll_until};
    use crate::components::{MeshSource, register_editor_components};
    use space3d_core::{App, Name};
    use space3d_render::RenderAssets;

    fn app() -> App {
        let mut app = App::new();
        app.init_resource::<RenderAssets>();
        let mut r = ComponentRegistry::default();
        register_editor_components(&mut r);
        app.insert_resource(r);
        app.init_resource::<EditorHistory>();
        app.add_plugin(EditorAssetsPlugin);
        app
    }

    fn ctx(app: &mut App) -> SystemCtx<'_> {
        SystemCtx {
            world: &mut app.world,
            resources: &mut app.resources,
        }
    }

    fn named(world: &World, name: &str) -> Vec<Entity> {
        let mut v: Vec<Entity> = world
            .query::<(Entity, &Name)>()
            .iter()
            .filter(|(_, n)| n.0 == name)
            .map(|(e, _)| e)
            .collect();
        v.sort_unstable_by_key(|e| e.id());
        v
    }

    fn child_of(world: &World, parent: Entity) -> Entity {
        world
            .query::<(Entity, &Parent)>()
            .iter()
            .find(|(_, p)| p.0 == parent)
            .map(|(e, _)| e)
            .expect("child")
    }

    fn instance_roots(world: &World) -> Vec<Entity> {
        let mut v: Vec<Entity> = world
            .query::<(Entity, &PrefabInstance)>()
            .iter()
            .map(|(e, _)| e)
            .collect();
        v.sort_unstable_by_key(|e| e.id());
        v
    }

    fn undo(app: &mut App) {
        let reg = app.resources.remove::<ComponentRegistry>().unwrap();
        let mut h = app.resources.remove::<EditorHistory>().unwrap();
        h.undo(&mut app.world, &reg);
        app.resources.insert(h);
        app.resources.insert(reg);
    }

    fn read_text(path: &str) -> String {
        std::fs::read_to_string(path).unwrap_or_default()
    }

    #[test]
    fn create_instantiate_apply_revert_undo() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app();
        let root = app.world.spawn((
            Name("Tree".into()),
            Transform::from_xyz(5.0, 0.0, 0.0),
            MeshSource::Cube { size: 1.0 },
        ));
        app.world.spawn((
            Name("Leaf".into()),
            Transform::from_xyz(0.0, 1.0, 0.0),
            Parent(root),
            MeshSource::Sphere {
                radius: 0.5,
                sectors: 8,
                stacks: 4,
            },
        ));

        // Create: file written in the background, root tagged.
        let mut h = app.resources.remove::<EditorHistory>().unwrap();
        let path = create_prefab(&mut ctx(&mut app), &mut h, root, dir.path()).unwrap();
        app.resources.insert(h);
        assert!(path.ends_with("Tree.prefab.ron"), "{path}");
        assert_eq!(app.world.get::<&PrefabInstance>(root).unwrap().path, path);
        poll_until(&mut app, "prefab written", |_| read_text(&path).contains("Leaf"));
        let text = read_text(&path);
        assert!(!text.contains("PrefabInstance"), "root instance tag not in the file");
        assert!(!text.contains("5.0"), "root transform is per instance:\n{text}");

        // Instantiate twice (async read).
        for x in [10.0, 20.0] {
            instantiate_prefab(&mut ctx(&mut app), &path, Transform::from_xyz(x, 0.0, 0.0), None).unwrap();
        }
        poll_until(&mut app, "instances", |app| instance_roots(&app.world).len() == 3);
        let spawned = app.resources.expect_mut::<AssetJobs>().take_spawned();
        assert_eq!(spawned.len(), 2);
        let (a, b) = (spawned[0], spawned[1]);
        assert_eq!(app.world.get::<&Transform>(a).unwrap().translation.x, 10.0);
        assert_eq!(app.world.get::<&Name>(child_of(&app.world, b)).unwrap().0, "Leaf");
        assert!(
            app.world.satisfies::<&Mesh3d>(child_of(&app.world, a)),
            "meshes resolved"
        );

        // Edit instance `a`: rename its child and the root, then apply.
        let a_child = child_of(&app.world, a);
        app.world.get::<&mut Name>(a_child).unwrap().0 = "Big leaf".into();
        app.world.get::<&mut Name>(a).unwrap().0 = "Oak".into();
        apply_prefab(&mut ctx(&mut app), a).unwrap();
        poll_until(&mut app, "applied", |app| named(&app.world, "Big leaf").len() == 3);
        assert_eq!(
            named(&app.world, "Oak").len(),
            3,
            "both other instances (and the original) match"
        );
        let b_root = named(&app.world, "Oak")
            .into_iter()
            .find(|&e| app.world.get::<&Transform>(e).unwrap().translation.x == 20.0)
            .expect("b keeps its transform");
        assert!(app.world.satisfies::<&PrefabInstance>(b_root));
        poll_until(&mut app, "file updated", |_| read_text(&path).contains("Big leaf"));

        // Undo of apply: other instances back, file restored.
        undo(&mut app);
        assert_eq!(named(&app.world, "Big leaf").len(), 1, "only the edited instance");
        assert_eq!(named(&app.world, "Leaf").len(), 2);
        assert_eq!(instance_roots(&app.world).len(), 3);
        poll_until(&mut app, "file restored", |_| {
            let t = read_text(&path);
            t.contains("Leaf") && !t.contains("Big leaf")
        });

        // Revert instance `a` to the (restored) file; keeps its transform.
        let a = named(&app.world, "Oak")[0];
        revert_prefab(&mut ctx(&mut app), a).unwrap();
        poll_until(&mut app, "reverted", |app| named(&app.world, "Big leaf").is_empty());
        let reverted = named(&app.world, "Tree")
            .into_iter()
            .find(|&e| app.world.get::<&Transform>(e).unwrap().translation.x == 10.0)
            .expect("reverted root keeps transform");
        assert!(app.world.satisfies::<&PrefabInstance>(reverted));
        assert_eq!(
            app.world.get::<&Name>(child_of(&app.world, reverted)).unwrap().0,
            "Leaf"
        );

        // Undo the revert.
        undo(&mut app);
        assert_eq!(named(&app.world, "Big leaf").len(), 1);
        assert_eq!(named(&app.world, "Oak").len(), 1);
    }

    #[test]
    fn prefab_section_ui_shows_for_instances_only() {
        let mut world = World::new();
        let plain = world.spawn((Name("x".into()),));
        let inst = world.spawn((PrefabInstance {
            path: "a/b.prefab.ron".into(),
        },));
        let ctx = egui::Context::default();
        let mut shown = (None, None);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            shown.0 = Some(prefab_section_ui(ui, &world, plain).is_none());
            shown.1 = Some(prefab_section_ui(ui, &world, inst).is_none());
        });
        out.textures_delta.clear();
        assert_eq!(shown, (Some(true), Some(true)), "no clicks, no action");
        assert_eq!(
            prefab_path(Path::new("assets"), "My tree"),
            Path::new("assets").join("My_tree.prefab.ron")
        );
    }
}
