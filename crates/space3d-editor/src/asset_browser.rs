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

mod panel;

use crate::components::{MeshSource, TextureSource, ensure_stable_id};
use crate::files::{IoJobs, is_beside_the_page, read_file_with};
use crate::history::{EditCommand, EditorHistory};
use crate::prefab::{PREFAB_SUFFIX, PrefabJob, path_string};
use space3d_assets::AssetServer;
use space3d_core::hecs::Entity;
use space3d_core::{App, ImageData, Name, Parent, Plugin, Stage, SystemCtx, Transform};
use space3d_level_assets::{FileState, LevelAssets, LevelAssetsPlugin};
use space3d_render::RenderAssets;
use space3d_scene::{ComponentRegistry, Prefab};
use space3d_tasks::Task;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use web_time::SystemTime;

/// What a file is, by extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AssetKind {
    /// A directory.
    Folder,
    /// OBJ / glTF / GLB model.
    Mesh,
    /// PNG / JPEG image.
    Texture,
    /// `*.prefab.ron` (or `*.prefab.json`).
    Prefab,
    /// Other `.ron` / `.json` files (scenes).
    Scene,
    /// Anything else.
    Other,
}

impl AssetKind {
    /// Kind of a file path by its extension (never [`AssetKind::Folder`]).
    pub fn of_path(path: &Path) -> Self {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if name.ends_with(PREFAB_SUFFIX) || name.ends_with(".prefab.json") {
            return Self::Prefab;
        }
        match name.rsplit_once('.').map(|(_, e)| e) {
            Some("obj" | "gltf" | "glb") => Self::Mesh,
            Some("png" | "jpg" | "jpeg") => Self::Texture,
            Some("ron" | "json") => Self::Scene,
            _ => Self::Other,
        }
    }

    /// Short label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::Mesh => "mesh",
            Self::Texture => "texture",
            Self::Prefab => "prefab",
            Self::Scene => "scene",
            Self::Other => "file",
        }
    }

    fn letter(self) -> &'static str {
        match self {
            Self::Folder => "",
            Self::Mesh => "M",
            Self::Texture => "T",
            Self::Prefab => "P",
            Self::Scene => "S",
            Self::Other => "?",
        }
    }

    fn color(self) -> egui::Color32 {
        match self {
            Self::Folder => egui::Color32::from_rgb(214, 168, 72),
            Self::Mesh => egui::Color32::from_rgb(86, 156, 214),
            Self::Texture => egui::Color32::from_rgb(106, 178, 96),
            Self::Prefab => egui::Color32::from_rgb(78, 186, 190),
            Self::Scene => egui::Color32::from_rgb(196, 120, 196),
            Self::Other => egui::Color32::from_gray(128),
        }
    }
}

/// One entry of a scanned folder.
#[derive(Clone, Debug, PartialEq)]
pub struct AssetEntry {
    /// Full path.
    pub path: PathBuf,
    /// File name.
    pub name: String,
    /// Kind.
    pub kind: AssetKind,
    /// Last modification time, if the file system reports one.
    pub modified: Option<SystemTime>,
}

/// List a folder: sub-folders first, then files, each sorted by name (case-insensitive).
/// Hidden entries (starting with `.`) are skipped. Blocking: call it off the frame
/// ([`scan_dir_task`]).
pub fn scan_dir(dir: &Path) -> Result<Vec<AssetEntry>, String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let rd = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let mut out = Vec::new();
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            let meta = entry.metadata().ok();
            let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
            out.push(AssetEntry {
                kind: if is_dir {
                    AssetKind::Folder
                } else {
                    AssetKind::of_path(&path)
                },
                modified: meta.and_then(|m| m.modified().ok()),
                path,
                name,
            });
        }
        out.sort_by_cached_key(|e| (e.kind != AssetKind::Folder, e.name.to_lowercase()));
        Ok(out)
    }
    #[cfg(target_arch = "wasm32")]
    {
        Err(format!(
            "{}: browsing local folders is not supported on the web",
            dir.display()
        ))
    }
}

/// [`scan_dir`] on the compute pool.
pub fn scan_dir_task(dir: PathBuf) -> Task<Result<Vec<AssetEntry>, String>> {
    space3d_tasks::spawn_compute(move || scan_dir(&dir))
}

/// Drag-and-drop payload of an asset tile (`egui::DragAndDrop`): accept it with
/// `response.dnd_release_payload::<AssetDrag>()` and pass it to [`spawn_asset`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetDrag {
    /// File path.
    pub path: PathBuf,
    /// Kind of the file.
    pub kind: AssetKind,
}

impl AssetDrag {
    /// Payload for a path (kind from the extension).
    pub fn from_path(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        Self {
            kind: AssetKind::of_path(&path),
            path,
        }
    }
}

/// What a user did in [`AssetBrowser::ui`] that the editor must handle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssetAction {
    /// Double-clicked a scene file: open it.
    OpenScene(PathBuf),
    /// Double-clicked a mesh or prefab: spawn it (e.g. [`spawn_asset`] with
    /// [`AssetDrag::from_path`]).
    Instantiate(PathBuf),
}

/// Thumbnail edge (px).
pub const THUMBNAIL_SIZE: u32 = 64;
const THUMBNAIL_CAP: usize = 256;
const THUMBNAILS_IN_FLIGHT: usize = 4;

enum ThumbState {
    Loading(Task<Result<ImageData, String>>),
    Decoded(ImageData),
    Ready(egui::TextureHandle),
    Failed,
}

struct Thumb {
    modified: Option<SystemTime>,
    state: ThumbState,
    last_used: u64,
}

/// Decode an image and fit it into `THUMBNAIL_SIZE`² (aspect kept). Blocking.
fn thumbnail(path: &str, bytes: &[u8]) -> Result<ImageData, String> {
    use space3d_assets::edit::texture as tex;
    let ext = Path::new(path).extension().and_then(|e| e.to_str());
    let img = tex::decode_image_with_hint(bytes, ext).map_err(|e| format!("{path}: {e}"))?;
    let (w, h) = (img.width.max(1), img.height.max(1));
    let scale = (THUMBNAIL_SIZE as f32 / w.max(h) as f32).min(1.0);
    let (tw, th) = (
        ((w as f32 * scale).round() as u32).max(1),
        ((h as f32 * scale).round() as u32).max(1),
    );
    Ok(tex::resize(&img, tw, th, tex::Filter::Bilinear))
}

/// A background directory scan.
type ScanTask = Task<Result<Vec<AssetEntry>, String>>;

/// Asset browser state (see the module docs). Not a resource by itself: keep it wherever the
/// editor keeps its panels, and call [`AssetBrowser::ui`] every frame it is shown.
pub struct AssetBrowser {
    root: PathBuf,
    current: PathBuf,
    /// Search filter (case-insensitive substring of the file name).
    pub search: String,
    entries: Vec<AssetEntry>,
    scanned: Option<PathBuf>,
    scan: Option<(PathBuf, ScanTask)>,
    error: Option<String>,
    selected: Option<PathBuf>,
    thumbs: HashMap<PathBuf, Thumb>,
    frame: u64,
    /// Tile width (logical px).
    pub tile_width: f32,
}

impl std::fmt::Debug for AssetBrowser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AssetBrowser")
            .field("root", &self.root)
            .field("current", &self.current)
            .field("entries", &self.entries.len())
            .finish()
    }
}

impl Default for AssetBrowser {
    fn default() -> Self {
        Self::new("assets")
    }
}

impl AssetBrowser {
    /// Browser rooted at `root` (the folder is scanned on the first [`Self::ui`]).
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self {
            current: root.clone(),
            root,
            search: String::new(),
            entries: Vec::new(),
            scanned: None,
            scan: None,
            error: None,
            selected: None,
            thumbs: HashMap::new(),
            frame: 0,
            tile_width: 84.0,
        }
    }

    /// Root folder.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Change the root folder (and go there).
    pub fn set_root(&mut self, root: impl Into<PathBuf>) {
        self.root = root.into();
        self.open_folder(self.root.clone());
    }

    /// Folder being shown.
    pub fn current(&self) -> &Path {
        &self.current
    }

    /// Show `folder` (kept inside the root: anything else opens the root).
    pub fn open_folder(&mut self, folder: impl Into<PathBuf>) {
        let folder = folder.into();
        self.current = if folder.starts_with(&self.root) {
            folder
        } else {
            self.root.clone()
        };
        if self.scanned.as_deref() != Some(self.current.as_path()) {
            self.entries.clear();
            self.scanned = None;
        }
    }

    /// Open the folder of `path` and select it (e.g. "Select asset" of a prefab instance).
    pub fn reveal(&mut self, path: impl Into<PathBuf>) {
        let path = path.into();
        if let Some(dir) = path.parent() {
            self.open_folder(dir.to_path_buf());
        }
        self.selected = Some(path);
    }

    /// Selected tile.
    pub fn selected(&self) -> Option<&Path> {
        self.selected.as_deref()
    }

    /// Scan the current folder again.
    pub fn rescan(&mut self) {
        self.scanned = None;
        self.scan = None;
    }

    /// Entries of the current folder (last finished scan).
    pub fn entries(&self) -> &[AssetEntry] {
        &self.entries
    }

    /// Entries matching [`Self::search`].
    pub fn visible_entries(&self) -> impl Iterator<Item = &AssetEntry> {
        let needle = self.search.trim().to_lowercase();
        self.entries
            .iter()
            .filter(move |e| needle.is_empty() || e.name.to_lowercase().contains(&needle))
    }

    /// Last scan error.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Whether a scan is running.
    pub fn scanning(&self) -> bool {
        self.scan.is_some()
    }

    /// The uploaded thumbnail of `path`, if ready.
    pub fn thumbnail(&self, path: &Path) -> Option<egui::TextureId> {
        match &self.thumbs.get(path)?.state {
            ThumbState::Ready(t) => Some(t.id()),
            _ => None,
        }
    }

    /// Number of uploaded thumbnails.
    pub fn thumbnail_count(&self) -> usize {
        self.thumbs
            .values()
            .filter(|t| matches!(t.state, ThumbState::Ready(_)))
            .count()
    }

    /// Advance the background work: finish scans, start a scan when the folder changed,
    /// collect decoded thumbnails. Called by [`Self::ui`].
    pub fn poll(&mut self) {
        if let Some((dir, task)) = &mut self.scan {
            let result = task.poll();
            let cancelled = result.is_none() && task.state() == space3d_tasks::TaskState::Cancelled;
            if result.is_some() || cancelled {
                let dir = dir.clone();
                self.scan = None;
                if dir == self.current {
                    match result.unwrap_or_else(|| Err("scan cancelled".into())) {
                        Ok(entries) => {
                            self.entries = entries;
                            self.error = None;
                        }
                        Err(err) => {
                            self.entries.clear();
                            self.error = Some(err);
                        }
                    }
                    self.scanned = Some(dir);
                }
            }
        }
        if self.scan.is_none() && self.scanned.as_deref() != Some(self.current.as_path()) {
            self.scan = Some((self.current.clone(), scan_dir_task(self.current.clone())));
        }
        for t in self.thumbs.values_mut() {
            if let ThumbState::Loading(task) = &mut t.state {
                match task.poll() {
                    Some(Ok(img)) => t.state = ThumbState::Decoded(img),
                    Some(Err(err)) => {
                        tracing::debug!("asset browser: no thumbnail: {err}");
                        t.state = ThumbState::Failed;
                    }
                    None if task.state() == space3d_tasks::TaskState::Cancelled => t.state = ThumbState::Failed,
                    None => {}
                }
            }
        }
    }

    /// The thumbnail texture of a texture entry (starting its decode when needed).
    fn thumb_for(&mut self, ctx: &egui::Context, entry: &AssetEntry) -> Option<egui::TextureId> {
        if entry.kind != AssetKind::Texture {
            return None;
        }
        let stale = self
            .thumbs
            .get(&entry.path)
            .is_some_and(|t| t.modified != entry.modified);
        if stale {
            self.thumbs.remove(&entry.path);
        }
        if !self.thumbs.contains_key(&entry.path) {
            let in_flight = self
                .thumbs
                .values()
                .filter(|t| matches!(t.state, ThumbState::Loading(_)))
                .count();
            if in_flight >= THUMBNAILS_IN_FLIGHT {
                return None;
            }
            self.evict();
            let task = read_file_with(path_string(&entry.path), |p, bytes| thumbnail(p, &bytes));
            self.thumbs.insert(
                entry.path.clone(),
                Thumb {
                    modified: entry.modified,
                    state: ThumbState::Loading(task),
                    last_used: self.frame,
                },
            );
        }
        let t = self.thumbs.get_mut(&entry.path)?;
        t.last_used = self.frame;
        if let ThumbState::Decoded(img) = &t.state {
            let color =
                egui::ColorImage::from_rgba_unmultiplied([img.width as usize, img.height as usize], &img.pixels);
            let name = format!("space3d asset thumbnail {}", entry.path.display());
            t.state = ThumbState::Ready(ctx.load_texture(name, color, egui::TextureOptions::LINEAR));
        }
        match &t.state {
            ThumbState::Ready(tex) => Some(tex.id()),
            _ => None,
        }
    }

    /// Drop the least recently used thumbnails above the cap.
    fn evict(&mut self) {
        while self.thumbs.len() >= THUMBNAIL_CAP {
            let Some(oldest) = self
                .thumbs
                .iter()
                .filter(|(_, t)| !matches!(t.state, ThumbState::Loading(_)))
                .min_by_key(|(_, t)| t.last_used)
                .map(|(p, _)| p.clone())
            else {
                break;
            };
            self.thumbs.remove(&oldest);
        }
    }
}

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
    for _ in 0..2000 {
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
pub fn asset_browser_story() -> space3d_stories::Story {
    use space3d_ui::UiAppExt;
    space3d_stories::Story::new("Editor/Asset browser", |app, k| {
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
    .tag(space3d_stories::NO_SCREENSHOT_TAG)
    .size(640, 420)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
