//! Asset browser: a folder grid with thumbnails, drag-and-drop of assets, and the background
//! resolution of file-backed assets ([`MeshSource::File`], [`TextureSource`], prefab jobs).
//!
//! * [`AssetBrowser`] — UI state: root folder, current folder, a background directory scan,
//!   a thumbnail cache. [`AssetBrowser::ui`] draws a breadcrumb, a search box and a grid of
//!   tiles; each file tile is an egui drag source with an [`AssetDrag`] payload.
//! * [`spawn_asset`] — what to do with a dropped / double-clicked asset (mesh → new entity,
//!   texture → material of a target entity, prefab → instance), undoable.
//! * [`EditorAssetsPlugin`] / [`poll_editor_assets`] — per-frame (`PreUpdate`) completion of
//!   the background work: file meshes, file textures, prefab reads and writes.
//!
//! Directory scans, file reads and decoding run on the `space3d_tasks` compute pool; the
//! frame only polls. On the web there is no local file system: scans and file loads report a
//! clear "not supported on the web" error.

use crate::components::{MeshSource, TextureSource, ensure_stable_id};
use crate::files::{IoJobs, read_file_with};
use crate::history::{EditCommand, EditorHistory};
use crate::prefab::{PREFAB_SUFFIX, PrefabJob, path_string};
use space3d_core::hecs::Entity;
use space3d_core::{App, ImageData, MeshData, Name, Parent, Plugin, Stage, SystemCtx, Transform};
use space3d_render::{Material, Mesh3d, RenderAssets, TextureHandle};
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

    /// Draw the browser: breadcrumb, rescan, search, tile grid. Returns the actions to handle.
    pub fn ui(&mut self, ui: &mut egui::Ui) -> Vec<AssetAction> {
        self.frame += 1;
        self.poll();
        let mut actions = Vec::new();
        let mut open: Option<PathBuf> = None;

        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(self.current != self.root, egui::Button::new("⬆"))
                .on_hover_text("Parent folder")
                .clicked()
            {
                open = self.current.parent().map(Path::to_path_buf);
            }
            let root_label = self
                .root
                .file_name()
                .map_or_else(|| self.root.display().to_string(), |n| n.to_string_lossy().into_owned());
            if ui.link(root_label).clicked() {
                open = Some(self.root.clone());
            }
            let mut acc = self.root.clone();
            if let Ok(rel) = self.current.strip_prefix(&self.root) {
                for part in rel.components() {
                    acc.push(part);
                    ui.label("/");
                    if ui.link(part.as_os_str().to_string_lossy()).clicked() {
                        open = Some(acc.clone());
                    }
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("⟳").on_hover_text("Rescan").clicked() {
                    self.rescan();
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.search)
                        .hint_text("Search")
                        .desired_width(120.0),
                );
            });
        });
        ui.separator();

        if let Some(err) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, err);
        } else if self.scanning() && self.entries.is_empty() {
            ui.label("Scanning...");
        }

        let entries: Vec<AssetEntry> = self.visible_entries().cloned().collect();
        egui::ScrollArea::vertical()
            .id_salt("space3d_asset_browser_grid")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for entry in &entries {
                        let r = self.tile(ui, entry);
                        if r.clicked() {
                            self.selected = Some(entry.path.clone());
                        }
                        if r.double_clicked() {
                            match entry.kind {
                                AssetKind::Folder => open = Some(entry.path.clone()),
                                AssetKind::Scene => actions.push(AssetAction::OpenScene(entry.path.clone())),
                                AssetKind::Mesh | AssetKind::Prefab => {
                                    actions.push(AssetAction::Instantiate(entry.path.clone()));
                                }
                                AssetKind::Texture | AssetKind::Other => {}
                            }
                        }
                    }
                    if entries.is_empty() && !self.scanning() && self.error.is_none() {
                        ui.weak(if self.search.is_empty() {
                            "Empty folder"
                        } else {
                            "No matches"
                        });
                    }
                });
            });
        if let Some(dir) = open {
            self.open_folder(dir);
        }
        if self.scanning() || self.thumbs.values().any(|t| matches!(t.state, ThumbState::Loading(_))) {
            ui.ctx().request_repaint();
        }
        actions
    }

    fn tile(&mut self, ui: &mut egui::Ui, entry: &AssetEntry) -> egui::Response {
        let w = self.tile_width;
        let icon = w - 16.0;
        let (rect, response) = ui.allocate_exact_size(egui::vec2(w, w + 18.0), egui::Sense::click_and_drag());
        let response = response.on_hover_text(format!("{} ({})", entry.path.display(), entry.kind.label()));
        if entry.kind != AssetKind::Folder {
            response.dnd_set_drag_payload(AssetDrag {
                path: entry.path.clone(),
                kind: entry.kind,
            });
        }
        if !ui.is_rect_visible(rect) {
            return response;
        }
        let visuals = ui.visuals();
        let selected = self.selected.as_deref() == Some(entry.path.as_path());
        let painter = ui.painter_at(rect);
        if selected || response.hovered() {
            let fill = if selected {
                visuals.selection.bg_fill
            } else {
                visuals.widgets.hovered.weak_bg_fill
            };
            painter.rect_filled(rect, 4.0, fill);
        }
        let text_color = visuals.text_color();
        let icon_rect = egui::Rect::from_center_size(
            egui::pos2(rect.center().x, rect.top() + 6.0 + icon / 2.0),
            egui::vec2(icon, icon),
        );
        let ctx = ui.ctx().clone();
        if let Some(tex) = self.thumb_for(&ctx, entry) {
            let size = ctx.tex_manager().read().meta(tex).map(|m| m.resolution);
            let fit = size.map_or(icon_rect, |[tw, th]| {
                let s = icon / (tw.max(th) as f32).max(1.0);
                egui::Rect::from_center_size(icon_rect.center(), egui::vec2(tw as f32 * s, th as f32 * s))
            });
            painter.image(
                tex,
                fit,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        } else {
            draw_icon(&painter, icon_rect, entry.kind);
        }
        let name_pos = egui::pos2(rect.center().x, rect.bottom() - 10.0);
        let galley = painter.layout(
            entry.name.clone(),
            egui::TextStyle::Small.resolve(ui.style()),
            text_color,
            f32::INFINITY,
        );
        let mut pos = name_pos - galley.size() / 2.0;
        // Long names: left-align so the start stays readable (the painter clips the rest).
        pos.x = pos.x.max(rect.left() + 2.0);
        painter.galley(pos, galley, text_color);
        if response.dragged()
            && entry.kind != AssetKind::Folder
            && let Some(p) = ctx.pointer_interact_pos()
        {
            egui::Area::new(egui::Id::unique("space3d_asset_drag_preview"))
                .order(egui::Order::Tooltip)
                .fixed_pos(p + egui::vec2(12.0, 12.0))
                .interactable(false)
                .show(&ctx, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.label(format!("{} {}", entry.kind.label(), entry.name));
                    });
                });
        }
        response
    }
}

/// A drawn icon: folder shape, or a colored rounded square with the kind's letter.
fn draw_icon(painter: &egui::Painter, rect: egui::Rect, kind: AssetKind) {
    let color = kind.color();
    if kind == AssetKind::Folder {
        let body = egui::Rect::from_min_max(
            egui::pos2(rect.left() + 4.0, rect.top() + rect.height() * 0.3),
            egui::pos2(rect.right() - 4.0, rect.bottom() - 6.0),
        );
        let tab = egui::Rect::from_min_size(
            egui::pos2(body.left(), body.top() - rect.height() * 0.12),
            egui::vec2(body.width() * 0.42, rect.height() * 0.16),
        );
        painter.rect_filled(tab, 3.0, color.gamma_multiply(0.8));
        painter.rect_filled(body, 4.0, color);
        return;
    }
    let r = rect.shrink(6.0);
    painter.rect_filled(r, 8.0, color.gamma_multiply(0.85));
    painter.text(
        r.center(),
        egui::Align2::CENTER_CENTER,
        kind.letter(),
        egui::FontId::proportional(r.height() * 0.5),
        egui::Color32::WHITE,
    );
}

/// Pending background work of file-backed assets (resource, added by [`EditorAssetsPlugin`];
/// created on demand by [`spawn_asset`] and the prefab functions).
#[derive(Default)]
pub struct AssetJobs {
    meshes: HashMap<String, Task<Result<MeshData, String>>>,
    mesh_cache: HashMap<String, MeshData>,
    mesh_applied: HashMap<Entity, String>,
    textures: HashMap<String, Task<Result<ImageData, String>>>,
    /// Decoded images waiting for `RenderAssets`.
    uploads: Vec<(String, ImageData)>,
    texture_cache: HashMap<String, TextureHandle>,
    texture_applied: HashMap<Entity, (String, TextureHandle)>,
    failed: HashMap<String, String>,
    pub(crate) prefab_reads: Vec<(PrefabJob, Task<Result<Prefab, String>>)>,
    pub(crate) writes: IoJobs<String>,
    pub(crate) messages: Vec<String>,
    pub(crate) spawned: Vec<Entity>,
}

impl std::fmt::Debug for AssetJobs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AssetJobs")
            .field("meshes", &self.meshes.len())
            .field("textures", &self.textures.len())
            .field("prefab_reads", &self.prefab_reads.len())
            .field("failed", &self.failed.len())
            .finish()
    }
}

const MESH_CACHE_CAP: usize = 32;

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

    /// Whether any background work is in flight.
    pub fn busy(&self) -> bool {
        !self.meshes.is_empty() || !self.textures.is_empty() || !self.prefab_reads.is_empty() || !self.writes.is_empty()
    }

    /// Files that failed to load (path → error). They are not retried until
    /// [`Self::reload`] / [`Self::retry_failed`].
    pub fn failed(&self) -> &HashMap<String, String> {
        &self.failed
    }

    /// Retry every failed file.
    pub fn retry_failed(&mut self) {
        self.failed.clear();
    }

    /// Forget the cached mesh / texture of `path` so entities using it load it again (after
    /// the file changed on disk).
    pub fn reload(&mut self, path: &str) {
        self.failed.remove(path);
        self.mesh_cache.remove(path);
        self.mesh_applied.retain(|_, p| p != path);
        self.texture_cache.remove(path);
        self.texture_applied.retain(|_, (p, _)| p != path);
    }
}

/// Parse an OBJ / glTF / GLB file into one merged mesh (external glTF buffers are read from
/// next to the file). Blocking: runs on the compute pool.
fn parse_model(path: &str, bytes: &[u8]) -> Result<MeshData, String> {
    use space3d_assets::AssetLoader;
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    #[cfg_attr(target_arch = "wasm32", allow(unused_mut))]
    let mut ctx = space3d_assets::LoadContext::new(path);
    let model = match ext.as_str() {
        "obj" => space3d_assets::loaders::load_obj(bytes, &ctx, false),
        "gltf" | "glb" => {
            let loader = space3d_assets::GltfLoader { load_images: false };
            #[cfg(not(target_arch = "wasm32"))]
            if let Ok(deps) = loader.dependencies(bytes, &ctx) {
                let dir = Path::new(path).parent().unwrap_or(Path::new(""));
                for uri in deps {
                    if let Ok(b) = std::fs::read(dir.join(&uri)) {
                        ctx = ctx.with_dependency(&uri, b);
                    }
                }
            }
            loader.load(bytes, &ctx)
        }
        _ => return Err(format!("{path}: unsupported model format (obj, gltf, glb)")),
    }
    .map_err(|e| format!("{path}: {e}"))?;
    let mesh = model.merged_mesh();
    if mesh.positions.is_empty() {
        return Err(format!("{path}: no geometry"));
    }
    Ok(mesh)
}

fn decode_texture(path: &str, bytes: &[u8]) -> Result<ImageData, String> {
    let ext = Path::new(path).extension().and_then(|e| e.to_str());
    space3d_assets::edit::texture::decode_image_with_hint(bytes, ext).map_err(|e| format!("{path}: {e}"))
}

/// Spawn / apply a dropped (or double-clicked) asset, undoable through `history`:
///
/// * mesh file → a new entity at `at` with [`MeshSource::File`] (child of `target`, if
///   given); its `Mesh3d` arrives once the file is loaded in the background.
/// * texture file → `target`'s material gets the texture: records a [`TextureSource`] on
///   `target` (required); the image loads in the background.
/// * prefab file → queues [`crate::instantiate_prefab`] at `at` (child of `target`); the
///   instance appears when the file has been read, as its own undo step, and its root is
///   reported by [`AssetJobs::take_spawned`].
///
/// Returns the entities created now: the mesh entity, `target` for textures, and nothing for
/// prefabs (queued). Scenes, folders and other files are rejected.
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
            let name = drag
                .path
                .file_stem()
                .map_or_else(|| "Mesh".to_owned(), |s| s.to_string_lossy().into_owned());
            let e = sys.world.spawn((
                Name(name.clone()),
                at,
                MeshSource::File { path },
                Material::srgb(0.8, 0.8, 0.8),
            ));
            if let Some(p) = target {
                ensure_stable_id(sys.world, p);
                let _ = sys.world.insert_one(e, Parent(p));
            }
            crate::scene_ops::record_spawn(sys, history, &format!("Add {name}"), &[e]);
            Ok(vec![e])
        }
        AssetKind::Texture => {
            let t = target.ok_or("drop a texture on an entity to set its material texture")?;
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

/// Adds [`AssetJobs`] and the `PreUpdate` system that runs [`poll_editor_assets`] every
/// frame. Uses the app's `ComponentRegistry`, `RenderAssets` and `EditorHistory` when present.
#[derive(Clone, Copy, Debug, Default)]
pub struct EditorAssetsPlugin;

impl Plugin for EditorAssetsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AssetJobs>();
        app.add_system_named(Stage::PreUpdate, "editor::assets", poll_editor_assets);
    }
}

/// Per-frame completion of file-backed assets (never blocks):
///
/// * finished prefab reads → instantiate / apply / revert (recorded in the `EditorHistory`
///   resource), finished writes → status messages;
/// * entities with [`MeshSource::File`] get their `Mesh3d` once the file is loaded (cached by
///   path; a changed path loads the new file into the same mesh);
/// * entities with [`TextureSource`] get `Material::base_color_texture` (a removed
///   `TextureSource`, e.g. undone, clears the texture it set).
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
    poll_loads(&mut jobs);
    // Liveness pruning.
    jobs.mesh_applied.retain(|e, _| sys.world.contains(*e));
    crate::scene_ops::resolve_mesh_sources(sys.world, sys.resources.get_mut::<RenderAssets>());
    resolve_file_meshes(sys, &mut jobs);
    resolve_textures(sys, &mut jobs);
    sys.resources.insert(jobs);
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

fn poll_loads(jobs: &mut AssetJobs) {
    let mut finished = Vec::new();
    jobs.meshes.retain(|path, task| match task.poll() {
        Some(r) => {
            finished.push((path.clone(), r));
            false
        }
        None => task.state() == space3d_tasks::TaskState::Pending,
    });
    for (path, r) in finished {
        match r {
            Ok(mesh) => {
                if jobs.mesh_cache.len() >= MESH_CACHE_CAP
                    && let Some(k) = jobs.mesh_cache.keys().next().cloned()
                {
                    jobs.mesh_cache.remove(&k);
                }
                jobs.mesh_cache.insert(path, mesh);
            }
            Err(err) => {
                jobs.messages.push(err.clone());
                jobs.failed.insert(path, err);
            }
        }
    }
    let mut decoded = Vec::new();
    jobs.textures.retain(|path, task| match task.poll() {
        Some(r) => {
            decoded.push((path.clone(), r));
            false
        }
        None => task.state() == space3d_tasks::TaskState::Pending,
    });
    // Uploading needs `RenderAssets`: keep decoded images until `resolve_textures`.
    for (path, r) in decoded {
        match r {
            Ok(img) => jobs.uploads.push((path, img)),
            Err(err) => {
                jobs.messages.push(err.clone());
                jobs.failed.insert(path, err);
            }
        }
    }
}

fn resolve_file_meshes(sys: &mut SystemCtx, jobs: &mut AssetJobs) {
    let wanted: Vec<(Entity, String, Option<Mesh3d>, bool)> = sys
        .world
        .query::<(Entity, &MeshSource, Option<&Mesh3d>, Option<&Material>)>()
        .iter()
        .filter_map(|(e, s, m, mat)| Some((e, s.file_path()?.to_owned(), m.copied(), mat.is_some())))
        .collect();
    if wanted.is_empty() {
        return;
    }
    let Some(assets) = sys.resources.get_mut::<RenderAssets>() else {
        return;
    };
    for (e, path, mesh, has_material) in wanted {
        let applied = jobs.mesh_applied.get(&e);
        if mesh.is_some() && applied == Some(&path) {
            continue;
        }
        if mesh.is_some() && applied.is_none() {
            // Restored with its mesh (undo, snapshot): already up to date.
            jobs.mesh_applied.insert(e, path);
            continue;
        }
        if let Some(data) = jobs.mesh_cache.get(&path) {
            match mesh {
                Some(m) => {
                    assets.update_mesh(m.0, data.clone());
                }
                None => {
                    let h = assets.add_mesh(data.clone());
                    let _ = sys.world.insert_one(e, Mesh3d(h));
                    if !has_material {
                        let _ = sys.world.insert_one(e, Material::srgb(0.8, 0.8, 0.8));
                    }
                }
            }
            jobs.mesh_applied.insert(e, path);
        } else if !jobs.failed.contains_key(&path) && !jobs.meshes.contains_key(&path) {
            let task = read_file_with(path.clone(), |p, bytes| parse_model(p, &bytes));
            jobs.meshes.insert(path, task);
        }
    }
}

fn resolve_textures(sys: &mut SystemCtx, jobs: &mut AssetJobs) {
    let Some(assets) = sys.resources.get_mut::<RenderAssets>() else {
        return;
    };
    for (path, img) in std::mem::take(&mut jobs.uploads) {
        let h = assets.add_image(img);
        jobs.texture_cache.insert(path, h);
    }
    // Sources that went away (removed, undone, entity despawned): clear what we set.
    let gone: Vec<Entity> = jobs
        .texture_applied
        .keys()
        .copied()
        .filter(|&e| !sys.world.satisfies::<&TextureSource>(e))
        .collect();
    for e in gone {
        if let Some((_, h)) = jobs.texture_applied.remove(&e)
            && let Ok(mut m) = sys.world.get::<&mut Material>(e)
            && m.base_color_texture == Some(h)
        {
            m.base_color_texture = None;
        }
    }
    let wanted: Vec<(Entity, String)> = sys
        .world
        .query::<(Entity, &TextureSource)>()
        .iter()
        .map(|(e, s)| (e, s.path.clone()))
        .collect();
    for (e, path) in wanted {
        let up_to_date = jobs.texture_applied.get(&e).is_some_and(|(p, _)| *p == path)
            && sys
                .world
                .get::<&Material>(e)
                .is_ok_and(|m| m.base_color_texture.is_some());
        if up_to_date {
            continue;
        }
        if let Some(&h) = jobs.texture_cache.get(&path) {
            let has_material = sys.world.satisfies::<&Material>(e);
            if has_material {
                if let Ok(mut m) = sys.world.get::<&mut Material>(e) {
                    m.base_color_texture = Some(h);
                }
            } else {
                let m = Material {
                    base_color_texture: Some(h),
                    ..Default::default()
                };
                let _ = sys.world.insert_one(e, m);
            }
            jobs.texture_applied.insert(e, (path, h));
        } else if !jobs.failed.contains_key(&path)
            && !jobs.textures.contains_key(&path)
            && !jobs.uploads.iter().any(|(p, _)| *p == path)
        {
            let task = read_file_with(path.clone(), |p, bytes| decode_texture(p, &bytes));
            jobs.textures.insert(path, task);
        }
    }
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
mod tests {
    use super::*;
    use crate::components::register_editor_components;
    use crate::scene_ops::{load_scene, save_scene};
    use space3d_scene::Scene;

    const OBJ: &str = "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nf 1 2 3\nf 1 3 4\n";

    fn png(w: u32, h: u32) -> Vec<u8> {
        space3d_assets::edit::texture::encode_png(&ImageData::filled(w, h, [200, 40, 40, 255])).unwrap()
    }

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

    fn with_ctx<R>(app: &mut App, f: impl FnOnce(&mut SystemCtx, &mut EditorHistory) -> R) -> R {
        let mut h = app.resources.remove::<EditorHistory>().unwrap();
        let r = f(
            &mut SystemCtx {
                world: &mut app.world,
                resources: &mut app.resources,
            },
            &mut h,
        );
        app.resources.insert(h);
        r
    }

    #[test]
    fn kinds_by_extension() {
        let k = |p: &str| AssetKind::of_path(Path::new(p));
        assert_eq!(k("a/tree.OBJ"), AssetKind::Mesh);
        assert_eq!(k("x.gltf"), AssetKind::Mesh);
        assert_eq!(k("x.glb"), AssetKind::Mesh);
        assert_eq!(k("x.png"), AssetKind::Texture);
        assert_eq!(k("x.JPEG"), AssetKind::Texture);
        assert_eq!(k("x.jpg"), AssetKind::Texture);
        assert_eq!(k("tree.prefab.ron"), AssetKind::Prefab);
        assert_eq!(k("level.ron"), AssetKind::Scene);
        assert_eq!(k("level.json"), AssetKind::Scene);
        assert_eq!(k("notes.txt"), AssetKind::Other);
        assert_eq!(k("Makefile"), AssetKind::Other);
        assert_eq!(AssetDrag::from_path("a/b.glb").kind, AssetKind::Mesh);
    }

    #[test]
    fn scans_folders_first_sorted_and_skips_hidden() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("models")).unwrap();
        std::fs::write(dir.path().join("b.png"), png(2, 2)).unwrap();
        std::fs::write(dir.path().join("A.obj"), OBJ).unwrap();
        std::fs::write(dir.path().join("t.prefab.ron"), "[]").unwrap();
        std::fs::write(dir.path().join(".hidden"), "").unwrap();
        let entries = scan_dir_task(dir.path().to_path_buf()).block().unwrap().unwrap();
        let names: Vec<(&str, AssetKind)> = entries.iter().map(|e| (e.name.as_str(), e.kind)).collect();
        assert_eq!(
            names,
            [
                ("models", AssetKind::Folder),
                ("A.obj", AssetKind::Mesh),
                ("b.png", AssetKind::Texture),
                ("t.prefab.ron", AssetKind::Prefab),
            ]
        );
        assert!(entries[1].modified.is_some());
        assert!(scan_dir(&dir.path().join("missing")).is_err());

        let mut b = AssetBrowser::new(dir.path());
        b.search = "PNG".into();
        b.entries = entries;
        assert_eq!(b.visible_entries().count(), 1);
        b.open_folder(dir.path().join("models"));
        assert_eq!(b.current(), dir.path().join("models"));
        b.open_folder("/elsewhere");
        assert_eq!(b.current(), dir.path(), "kept inside the root");
    }

    /// Run the browser in a headless egui context until `done`.
    fn run_browser(ctx: &egui::Context, b: &mut AssetBrowser, mut done: impl FnMut(&AssetBrowser) -> bool) {
        for _ in 0..1000 {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 400.0))),
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                b.ui(ui);
            });
            out.textures_delta.clear();
            if done(b) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        panic!("browser timed out: {b:?} error {:?}", b.error());
    }

    #[test]
    fn headless_browser_makes_a_thumbnail_texture() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("brick.png"), png(128, 64)).unwrap();
        std::fs::write(dir.path().join("rock.obj"), OBJ).unwrap();
        let ctx = egui::Context::default();
        let mut b = AssetBrowser::new(dir.path());
        run_browser(&ctx, &mut b, |b| b.thumbnail_count() == 1);
        let tex = b.thumbnail(&dir.path().join("brick.png")).expect("thumbnail");
        let size = ctx.tex_manager().read().meta(tex).map(|m| m.resolution);
        assert_eq!(size, Some([64, 32]), "downscaled, aspect kept");
        assert_eq!(b.entries().len(), 2);
        assert!(
            b.thumbnail(&dir.path().join("rock.obj")).is_none(),
            "meshes get drawn icons"
        );

        // A new file appears after a rescan.
        std::fs::write(dir.path().join("level.ron"), "(entities: [])").unwrap();
        b.rescan();
        run_browser(&ctx, &mut b, |b| b.entries().len() == 3);
        assert_eq!(b.thumbnail_count(), 1, "cached thumbnail kept");
    }

    #[test]
    fn mesh_file_spawns_resolves_async_and_round_trips_scenes() {
        let dir = tempfile::tempdir().unwrap();
        let obj = dir.path().join("rock.obj");
        std::fs::write(&obj, OBJ).unwrap();
        let mut app = app();
        let drag = AssetDrag::from_path(&obj);
        let spawned = with_ctx(&mut app, |sys, h| {
            spawn_asset(sys, h, &drag, Transform::from_xyz(1.0, 2.0, 3.0), None)
        })
        .unwrap();
        let e = spawned[0];
        assert_eq!(app.world.get::<&Name>(e).unwrap().0, "rock");
        assert!(!app.world.satisfies::<&Mesh3d>(e), "not loaded on the frame");
        poll_until(&mut app, "mesh", |app| app.world.satisfies::<&Mesh3d>(e));
        let h = app.world.get::<&Mesh3d>(e).unwrap().0;
        assert!(app.resources.expect::<RenderAssets>().mesh_aabb(h).is_some());

        // Save / load: the file path is stored; the loaded entity resolves again (cache).
        let reg = app.resources.remove::<ComponentRegistry>().unwrap();
        let ron = save_scene(&mut app.world, &reg).unwrap().to_ron().unwrap();
        assert!(ron.contains("File") && ron.contains("rock.obj"), "{ron}");
        let scene = Scene::from_ron(&ron).unwrap();
        let mut assets = app.resources.remove::<RenderAssets>().unwrap();
        let loaded = load_scene(&mut app.world, &reg, Some(&mut assets), &scene).unwrap();
        app.resources.insert(assets);
        app.resources.insert(reg);
        assert_eq!(loaded.len(), 1);
        let l = loaded[0];
        assert!(matches!(
            &*app.world.get::<&MeshSource>(l).unwrap(),
            MeshSource::File { .. }
        ));
        poll_until(&mut app, "reloaded mesh", |app| app.world.satisfies::<&Mesh3d>(l));

        // A fresh app (new session) loads the file from disk.
        let mut fresh = self::app();
        let reg = fresh.resources.remove::<ComponentRegistry>().unwrap();
        let mut assets = fresh.resources.remove::<RenderAssets>().unwrap();
        let loaded = load_scene(&mut fresh.world, &reg, Some(&mut assets), &scene).unwrap();
        fresh.resources.insert(assets);
        fresh.resources.insert(reg);
        poll_until(&mut fresh, "mesh in a new session", |app| {
            app.world.satisfies::<&Mesh3d>(loaded[0])
        });

        // A missing file fails cleanly; undo of the drop despawns the entity.
        let missing = dir.path().join("missing.obj");
        let e2 = with_ctx(&mut app, |sys, h| {
            spawn_asset(sys, h, &AssetDrag::from_path(&missing), Transform::IDENTITY, None)
        })
        .unwrap()[0];
        poll_until(&mut app, "failure", |app| {
            app.resources
                .expect::<AssetJobs>()
                .failed()
                .contains_key(&path_string(&missing))
        });
        assert!(!app.world.satisfies::<&Mesh3d>(e2), "missing file: no mesh, no panic");
        let reg = app.resources.remove::<ComponentRegistry>().unwrap();
        let mut h = app.resources.remove::<EditorHistory>().unwrap();
        h.undo(&mut app.world, &reg);
        assert!(!app.world.contains(e2));
        app.resources.insert(reg);
    }

    #[test]
    fn texture_drop_sets_material_texture_and_undo_clears_it() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("brick.png");
        std::fs::write(&file, png(4, 4)).unwrap();
        let mut app = app();
        let target = app
            .world
            .spawn((Name("Box".into()), Transform::IDENTITY, Material::default()));
        let drag = AssetDrag::from_path(&file);
        assert!(with_ctx(&mut app, |sys, h| spawn_asset(sys, h, &drag, Transform::IDENTITY, None)).is_err());
        with_ctx(&mut app, |sys, h| {
            spawn_asset(sys, h, &drag, Transform::IDENTITY, Some(target))
        })
        .unwrap();
        poll_until(&mut app, "texture", |app| {
            app.world.get::<&Material>(target).unwrap().base_color_texture.is_some()
        });
        let reg = app.resources.remove::<ComponentRegistry>().unwrap();
        let ron = save_scene(&mut app.world, &reg).unwrap().to_ron().unwrap();
        assert!(ron.contains("TextureSource") && ron.contains("brick.png"));
        let mut h = app.resources.remove::<EditorHistory>().unwrap();
        h.undo(&mut app.world, &reg);
        app.resources.insert(h);
        app.resources.insert(reg);
        assert!(!app.world.satisfies::<&TextureSource>(target));
        app.update(std::time::Duration::from_secs_f64(1.0 / 60.0));
        assert!(
            app.world.get::<&Material>(target).unwrap().base_color_texture.is_none(),
            "undo clears the texture"
        );
    }
}
