//! Asset browser: a folder grid with thumbnails, drag-and-drop of assets, and the background work
//! of prefabs. (`space3d-level-assets` loads the models and pictures that entities name.)
//!
//! * [`AssetBrowser`] — UI state: root folder, current folder, a background directory scan,
//!   a thumbnail cache. [`AssetBrowser::ui`] draws a breadcrumb, a search box and a grid of
//!   tiles; each file tile is an egui drag source with an [`AssetDrag`] payload.
//! * [`spawn_asset`] — what to do with a dropped / double-clicked asset (mesh → new entity,
//!   texture → material of a target entity, prefab → instance), undoable.
//! * [`EditorAssetsPlugin`] / [`poll_editor_assets`] — per-frame (`PreUpdate`) completion of
//!   the background work: prefab reads and writes, and word of files that cannot be shown.
//!
//! Directory scans, file reads and decoding run on the `space3d_tasks` compute pool; the
//! frame only polls. On the web there is no local file system: scans report a clear "not supported
//! on the web" error.

pub use space3d_editor_browser::{
    AssetAction, AssetBrowser, AssetDrag, AssetEntry, AssetKind, THUMBNAIL_SIZE, scan_dir, scan_dir_task,
};

use crate::components::{MeshSource, TextureSource, ensure_stable_id};
use crate::files::{IoJobs, is_beside_the_page};
use crate::history::{EditCommand, EditorHistory};
use crate::prefab::{PrefabJob, path_string};
use space3d_assets::AssetServer;
use space3d_core::hecs::Entity;
use space3d_core::{App, Name, Parent, Plugin, Stage, SystemCtx, Transform};
use space3d_level_assets::{FileState, LevelAssets, LevelAssetsPlugin};
use space3d_render::RenderAssets;
use space3d_scene::{ComponentRegistry, Prefab};
use space3d_tasks::Task;
use std::collections::HashMap;
use std::path::Path;

/// Pending background work of prefabs, and what there is to tell about files (resource, added by
/// [`EditorAssetsPlugin`]; created on demand by the prefab functions).
#[derive(Default)]
pub struct AssetJobs {
    /// The files that cannot be shown, and why, as the last messages said.
    told: HashMap<String, String>,
    pub(crate) prefab_reads: Vec<(PrefabJob, Task<Result<Prefab, String>>)>,
    pub(crate) writes: IoJobs<String>,
    pub(crate) messages: Vec<String>,
    pub(crate) spawned: Vec<Entity>,
}

impl std::fmt::Debug for AssetJobs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AssetJobs")
            .field("prefab_reads", &self.prefab_reads.len())
            .field("told", &self.told.len())
            .finish()
    }
}

impl AssetJobs {
    /// Status / error lines since the last call (show them in the status bar).
    pub fn take_messages(&mut self) -> Vec<String> {
        std::mem::take(&mut self.messages)
    }

    /// Roots spawned by finished asynchronous spawns (prefab instances) since the last call
    /// (e.g. to select them).
    pub fn take_spawned(&mut self) -> Vec<Entity> {
        std::mem::take(&mut self.spawned)
    }

    /// Whether prefabs are being read or written.
    pub fn busy(&self) -> bool {
        !self.prefab_reads.is_empty() || !self.writes.is_empty()
    }
}

/// Load the files again that could not be shown: they may be there now.
pub(crate) fn retry_failed(files: &mut LevelAssets) {
    let failed: Vec<String> = files.failures().map(|(name, _)| name.to_owned()).collect();
    for name in failed {
        files.reload(&name);
    }
}

/// [`retry_failed`] for the one file at `path`.
pub(crate) fn retry(files: &mut LevelAssets, path: &str) {
    if let Some(FileState::Failed(_)) = files.state(path) {
        files.reload(path);
    }
}

fn model_extension(path: &str) -> String {
    let ext = Path::new(path).extension().and_then(|e| e.to_str());
    ext.unwrap_or("").to_ascii_lowercase()
}

/// Whether [`MeshSource::File`] can load a file of that name.
pub(crate) fn is_model(path: &str) -> bool {
    matches!(model_extension(path).as_str(), "obj" | "gltf" | "glb")
}

/// Spawn / apply a dropped (or double-clicked) asset, undoable through `history`:
///
/// * mesh file → a new entity at `at` with [`MeshSource::File`] (child of `target`, if
///   given), which shows once the file is loaded in the background, in the file's own colours.
/// * texture file → `target`'s material gets the texture: records a [`TextureSource`] on
///   `target` (required); the image loads in the background.
/// * prefab file → queues [`crate::instantiate_prefab`] at `at` (child of `target`); the
///   instance appears when the file has been read, as its own undo step, and its root is
///   reported by [`AssetJobs::take_spawned`].
///
/// Returns the entities created now: the mesh entity, `target` for textures, and nothing for
/// prefabs (queued). Scenes, folders and other files are rejected, and so are meshes and textures
/// outside the folder of the app's `AssetsPlugin`, which the game would not find.
pub fn spawn_asset(
    sys: &mut SystemCtx,
    history: &mut EditorHistory,
    drag: &AssetDrag,
    at: Transform,
    target: Option<Entity>,
) -> Result<Vec<Entity>, String> {
    let path = path_string(&drag.path);
    let target = target.filter(|t| sys.world.contains(*t));
    match drag.kind {
        AssetKind::Mesh => {
            let path = in_assets(sys, &drag.path)?;
            let name = drag
                .path
                .file_stem()
                .map_or_else(|| "Mesh".to_owned(), |s| s.to_string_lossy().into_owned());
            let e = sys.world.spawn((Name(name.clone()), at, MeshSource::File { path }));
            if let Some(p) = target {
                ensure_stable_id(sys.world, p);
                let _ = sys.world.insert_one(e, Parent(p));
            }
            crate::scene_ops::record_spawn(sys, history, &format!("Add {name}"), &[e]);
            Ok(vec![e])
        }
        AssetKind::Texture => {
            let t = target.ok_or("drop a texture on an entity to set its material texture")?;
            let path = in_assets(sys, &drag.path)?;
            let id = ensure_stable_id(sys.world, t).ok_or("entity no longer exists")?;
            let before = sys.world.get::<&TextureSource>(t).ok().map(|s| (*s).clone());
            let after = TextureSource { path };
            let _ = sys.world.insert_one(t, after.clone());
            history.push(EditCommand::set("Set texture", id, before, Some(after)));
            Ok(vec![t])
        }
        AssetKind::Prefab => {
            crate::prefab::instantiate_prefab(sys, &path, at, target)?;
            Ok(Vec::new())
        }
        AssetKind::Scene => Err(format!("{path}: open scenes instead of dropping them")),
        AssetKind::Folder | AssetKind::Other => Err(format!("{path}: not a mesh, texture or prefab")),
    }
}

/// The file at `path` as a scene names it. An error when it is not in the assets folder (the root of
/// the app's `AssetServer`): neither the game nor this editor would find it there.
fn in_assets(sys: &SystemCtx, path: &Path) -> Result<String, String> {
    let root = sys.resources.get::<AssetServer>();
    let Some(root) = root.and_then(|server| server.default_source().local_root()) else {
        return Ok(path_string(path));
    };
    // (Without looking at the disk. It fails only for an empty path.)
    let full = |path: &Path| std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    match full(path).strip_prefix(full(&root)) {
        Ok(inside) => Ok(path_string(&Path::new("assets").join(inside))),
        Err(_) => Err(format!(
            "{}: a scene can only use files in the assets folder ({}): copy it there first",
            path_string(path),
            path_string(&root)
        )),
    }
}

/// Adds [`AssetJobs`] and the `PreUpdate` system that runs [`poll_editor_assets`] every
/// frame, and [`LevelAssetsPlugin`] (unless the app has it), which shows the models and pictures
/// that entities name. Uses the app's `ComponentRegistry`, `RenderAssets` and `EditorHistory` when
/// present.
#[derive(Clone, Copy, Debug, Default)]
pub struct EditorAssetsPlugin;

impl Plugin for EditorAssetsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AssetJobs>();
        app.add_plugin(LevelAssetsPlugin::default());
        if let Some(files) = app.resources.get_mut::<LevelAssets>() {
            // To put things on models, and to tell what of them is clicked.
            files.keep_shapes();
        }
        app.add_system_named(Stage::PreUpdate, "editor::assets", poll_editor_assets);
    }
}

/// Per-frame completion of background work (never blocks): finished prefab reads → instantiate /
/// apply / revert (recorded in the `EditorHistory` resource), finished writes and files that cannot
/// be shown → status messages.
pub fn poll_editor_assets(sys: &mut SystemCtx) {
    let Some(mut jobs) = sys.resources.remove::<AssetJobs>() else {
        return;
    };
    poll_prefab_jobs(sys, &mut jobs);
    for (label, result) in jobs.writes.poll() {
        jobs.messages.push(match result {
            Ok(msg) => msg,
            Err(err) => format!("{label}: {err}"),
        });
    }
    if let Some(files) = sys.resources.get::<LevelAssets>() {
        tell_failures(&mut jobs, files);
    }
    crate::scene_ops::resolve_mesh_sources(sys.world, sys.resources.get_mut::<RenderAssets>());
    sys.resources.insert(jobs);
}

/// A message for each file that cannot be shown, once (and again when it was tried again).
fn tell_failures(jobs: &mut AssetJobs, files: &LevelAssets) {
    let failures: HashMap<String, String> = files
        .failures()
        .map(|(name, why)| (name.to_owned(), why.to_owned()))
        .collect();
    let mut new: Vec<String> = failures
        .iter()
        .filter(|(name, why)| jobs.told.get(*name) != Some(why))
        .map(|(name, why)| match is_beside_the_page(name) {
            true => format!("assets/{name}: {why}"),
            false => format!("{name}: {why}"),
        })
        .collect();
    new.sort();
    jobs.messages.extend(new);
    jobs.told = failures;
}

fn poll_prefab_jobs(sys: &mut SystemCtx, jobs: &mut AssetJobs) {
    if jobs.prefab_reads.is_empty() {
        return;
    }
    let mut done = Vec::new();
    let mut i = 0;
    while i < jobs.prefab_reads.len() {
        let task = &mut jobs.prefab_reads[i].1;
        let result = match task.poll() {
            Some(r) => Some(r),
            None if task.state() == space3d_tasks::TaskState::Cancelled => Some(Err("prefab read cancelled".into())),
            None => None,
        };
        match result {
            Some(r) => {
                let (job, _) = jobs.prefab_reads.remove(i);
                done.push((job, r));
            }
            None => i += 1,
        }
    }
    if done.is_empty() {
        return;
    }
    let Some(registry) = sys.resources.remove::<ComponentRegistry>() else {
        jobs.messages.push("prefab: no ComponentRegistry resource".into());
        return;
    };
    let mut history = sys.resources.remove::<EditorHistory>().unwrap_or_default();
    for (job, read) in done {
        crate::prefab::finish_job(sys.world, &registry, &mut history, job, read, jobs);
    }
    sys.resources.insert(history);
    sys.resources.insert(registry);
}

/// Drive `app` frame by frame (with short sleeps for the background pool) until `done`.
#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) fn poll_until(app: &mut App, what: &str, mut done: impl FnMut(&mut App) -> bool) {
    // A time limit, not a count of frames: a file job can take seconds on a loaded machine.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while std::time::Instant::now() < deadline {
        app.update(std::time::Duration::from_secs_f64(1.0 / 60.0));
        if done(app) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let msgs = app
        .resources
        .get_mut::<AssetJobs>()
        .map(AssetJobs::take_messages)
        .unwrap_or_default();
    panic!("timed out waiting for {what}; messages: {msgs:?}");
}

/// Storybook story `Editor/Asset browser`: the browser over the folder in knob `root`
/// (default: the working directory). Not screenshotted (the folder contents vary).
pub fn asset_browser_story() -> space3d_story_data::Story {
    use space3d_ui::UiAppExt;
    space3d_story_data::Story::new("Editor/Asset browser", |app, k| {
        let mut browser = AssetBrowser::new(k.text("root").to_owned());
        let mut last: Option<String> = None;
        app.add_ui_system(move |ctx: &egui::Context, _sys: &mut SystemCtx| {
            egui::Window::new("Assets")
                .default_pos([16.0, 16.0])
                .default_size([560.0, 360.0])
                .show(ctx, |ui| {
                    for a in browser.ui(ui) {
                        last = Some(format!("{a:?}"));
                    }
                    if let Some(l) = &last {
                        ui.separator();
                        ui.weak(l);
                    }
                });
        });
    })
    .description("Folder grid with thumbnails; drag tiles, double-click folders / scenes / meshes / prefabs.")
    .knob_text("root", ".")
    .tag("ui")
    .tag("editor")
    .tag(space3d_story_data::NO_SCREENSHOT_TAG)
    .size(640, 420)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
