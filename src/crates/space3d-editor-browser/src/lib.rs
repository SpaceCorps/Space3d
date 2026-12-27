//! Browse assets without a scene or renderer. The host decides how to handle
//! each [`AssetAction`] and where an [`AssetDrag`] can be dropped.
//! Keep one [`AssetBrowser`] across frames so each scan and thumbnail can finish.
//!
//! ```
//! use space3d_editor_browser::{AssetDrag, AssetKind};
//! let drag = AssetDrag::from_path("assets/tower.prefab.ron");
//! assert_eq!(drag.kind, AssetKind::Prefab);
//! ```

#![warn(missing_docs)]

mod panel;

use space3d_core::ImageData;
use space3d_editor_tools::files::{path_string, read_file_with};
use space3d_tasks::Task;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use web_time::SystemTime;

/// File suffix of prefab files.
pub const PREFAB_SUFFIX: &str = ".prefab.ron";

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
/// `response.dnd_release_payload::<AssetDrag>()` and pass it to `space3d_editor::spawn_asset`.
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
    /// Double-clicked a mesh or prefab: spawn it (e.g. `space3d_editor::spawn_asset` with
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

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
