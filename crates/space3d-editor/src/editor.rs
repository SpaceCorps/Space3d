//! [`EditorPlugin`], [`EditorState`] and the main editor UI system: the menu bar, the play
//! toolbar, the dock areas with their tabs ([`crate::panels`]) and the viewport.

use crate::asset_browser::{
    AssetAction, AssetBrowser, AssetDrag, AssetJobs, AssetKind, EditorAssetsPlugin, spawn_asset,
};
use crate::camera::{EditorCamera, add_editor_camera, editor_camera_input, screen_aspect, shown_camera};
use crate::components::{MeshSource, ensure_stable_id, register_editor_components};
use crate::files::{IoJobs, read_file_with, write_file, write_file_with};
use crate::hierarchy::{HierarchyAction, RenameState, hierarchy_ui};
use crate::history::{EditCommand, EditorHistory, HistoryMark};
use crate::host::{Pressed, read_keys};
use crate::inspector::{InspectorState, inspector_ui};
use crate::model_editor::ModelEditor;
use crate::panels::{
    DockArea, DockLayout, EditorPanels, PanelCtx, Selection, TabAction, builtin, tab_bar, viewport_drop_zones,
};
use crate::project::{ProjectAction, ProjectSettings, project_ui};
use crate::scene_ops::{self, AddKind};
use crate::sim::{SimControl, SimControlPlugin};
use crate::texture_editor::TextureEditor;
use crate::view_tools::{By, Seen, ViewTools, add_outlines, axis_widget};
use crate::viewport::{Gizmo, GizmoSettings, ViewportOutcome, gizmo_toolbar};
use space3d_core::glam::Vec3;
use space3d_core::hecs::{Entity, World};
use space3d_core::{App, Name, Parent, Plugin, Stage, SystemCtx, TickRate, Time, Transform};
use space3d_level_assets::LevelAssets;
use space3d_render::{Material, Mesh3d, RenderAssets, TextureHandle};
use space3d_scene::{ComponentRegistry, Scene, SceneFormat, ScenePlugin, WorldSnapshot};
use space3d_scene_ids::renew_repeated;
use space3d_ui::{Console, DebugOverlay, EguiContext, Profiler, UiPlugin, set_tool_dock_area};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

/// The world as it was when Play was pressed (Stop brings it back).
pub(crate) struct PlaySession {
    snapshot: WorldSnapshot,
    history: HistoryMark,
}

/// Editor state (resource inserted by [`EditorPlugin`]).
pub struct EditorState {
    /// Primary selected entity (the inspector and the gizmo show it). Setting it selects only
    /// that entity; [`EditorState::selection`] holds the whole multi-selection.
    pub selected: Option<Entity>,
    /// All selected entities (primary last).
    pub selection: Selection,
    /// Draw the editor UI at all (F1 toggles).
    pub visible: bool,
    /// Scene file for save/load (`.ron` or `.json`).
    pub scene_path: String,
    /// Tick count of the "Step N" button.
    pub step_count: u64,
    /// Hierarchy search text.
    pub hierarchy_filter: String,
    /// Which tab is where.
    pub layout: DockLayout,
    /// File the layout is saved to (`None`: not saved).
    pub layout_path: Option<String>,
    /// Project settings (loaded from / saved to `project_path`).
    pub project: ProjectSettings,
    /// Project settings file.
    pub project_path: String,
    /// Gizmo mode, space and snapping.
    pub gizmo_settings: GizmoSettings,
    /// The asset browser (its root follows `project.asset_dir`).
    pub assets: AssetBrowser,
    rename: RenameState,
    status: String,
    inspector: InspectorState,
    pub(crate) gizmo: Gizmo,
    pub(crate) view_tools: ViewTools,
    pub(crate) play: Option<PlaySession>,
    /// Framed by a host page ([`crate::connect_host`]): scenes are loaded from and saved to it.
    pub(crate) hosted: bool,
    /// Only the 3D view is drawn, and its grid and gizmo: the page has panels of its own.
    pub(crate) bare: bool,
    /// The person asked to save while hosted; the host system answers.
    pub(crate) save_requested: bool,
    /// What the keys pressed in the frame ask of the host system.
    pub(crate) pressed: Vec<Pressed>,
    /// What went wrong while hosted, for the host system to tell the page.
    pub(crate) problems: Vec<String>,
    scene_reads: IoJobs<Scene>,
    /// Pending scene writes, labelled with a note appended to the status when done.
    scene_writes: IoJobs<String>,
    layout_reads: IoJobs<DockLayout>,
    project_reads: IoJobs<ProjectSettings>,
    other_writes: IoJobs<String>,
    /// Layout JSON last written (or read), and when the current one should be written.
    layout_saved: String,
    layout_save_at: Option<f64>,
    /// Apply the layout's panel sizes this frame (after loading one).
    apply_sizes: bool,
    /// Where the added panels were drawn last frame: plain-key editor shortcuts (Delete, Space,
    /// Ctrl+Z, ...) are left to a panel while the pointer is over it.
    panel_rects: Vec<egui::Rect>,
    mesh_prints: HashMap<Entity, MeshPrint>,
    /// Textures the editor uploaded ("Use on selection"); freed when unused after the undo
    /// history is cleared (new/open scene).
    owned_textures: Vec<TextureHandle>,
    /// Texture-editor revision and texture of the last "Use on selection" (re-used while the
    /// image is unchanged).
    applied_texture: Option<(u64, TextureHandle)>,
}

impl std::fmt::Debug for EditorState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EditorState")
            .field("selected", &self.selected)
            .field("selection", &self.selection)
            .field("scene_path", &self.scene_path)
            .field("playing", &self.play.is_some())
            .field("status", &self.status)
            .finish()
    }
}

/// The default tabs and where they open.
const BUILTIN_TABS: [(&str, &str, DockArea); 6] = [
    (builtin::HIERARCHY, "Hierarchy", DockArea::Left),
    (builtin::INSPECTOR, "Inspector", DockArea::Right),
    (builtin::PROJECT, "Project", DockArea::Right),
    (builtin::ASSETS, "Assets", DockArea::Bottom),
    (builtin::CONSOLE, "Console", DockArea::Bottom),
    (builtin::HISTORY, "History", DockArea::Bottom),
];

fn default_layout() -> DockLayout {
    let mut l = DockLayout::default();
    for (id, _, area) in BUILTIN_TABS {
        l.ensure(id, area);
    }
    l
}

impl EditorState {
    fn new(plugin: &EditorPlugin) -> Self {
        let layout = default_layout();
        Self {
            selected: None,
            selection: Selection::default(),
            visible: true,
            scene_path: plugin.scene_path.clone(),
            step_count: 10,
            hierarchy_filter: String::new(),
            layout_saved: serde_json::to_string(&layout).unwrap_or_default(),
            layout,
            layout_path: plugin.layout_path.clone(),
            project: ProjectSettings::default(),
            project_path: plugin.project_path.clone(),
            gizmo_settings: GizmoSettings::default(),
            assets: AssetBrowser::new(ProjectSettings::default().asset_dir),
            rename: RenameState::default(),
            status: String::new(),
            inspector: InspectorState::default(),
            gizmo: Gizmo::default(),
            view_tools: ViewTools::default(),
            play: None,
            hosted: false,
            bare: false,
            save_requested: false,
            pressed: Vec::new(),
            problems: Vec::new(),
            scene_reads: IoJobs::default(),
            scene_writes: IoJobs::default(),
            layout_reads: IoJobs::default(),
            project_reads: IoJobs::default(),
            other_writes: IoJobs::default(),
            layout_save_at: None,
            apply_sizes: false,
            panel_rects: Vec::new(),
            mesh_prints: HashMap::new(),
            owned_textures: Vec::new(),
            applied_texture: None,
        }
    }

    /// Last status message.
    pub fn status(&self) -> &str {
        &self.status
    }

    /// Show a status message.
    pub fn set_status(&mut self, msg: impl Into<String>) {
        self.status = msg.into();
        tracing::info!("editor: {}", self.status);
    }

    /// Whether a scene file operation is in flight.
    pub fn io_pending(&self) -> bool {
        !self.scene_reads.is_empty() || !self.scene_writes.is_empty()
    }

    /// Whether a play session is running or paused (Stop restores the scene).
    pub fn is_playing(&self) -> bool {
        self.play.is_some()
    }

    /// Whether the layout file is being read or written.
    pub fn layout_io_pending(&self) -> bool {
        !self.layout_reads.is_empty() || self.layout_save_at.is_some() || !self.other_writes.is_empty()
    }

    /// Whether the menu, the toolbar and the docks are drawn.
    pub fn shows_panels(&self) -> bool {
        self.visible && !self.bare
    }

    /// Scenes come from and go to a host page: what is about local files is put away.
    pub(crate) fn set_hosted(&mut self) {
        self.hosted = true;
        self.bare = true;
        self.layout_path = None;
        self.close_file_tabs();
    }

    /// Close the tabs that browse and write local files (a framed page has none).
    fn close_file_tabs(&mut self) {
        self.layout.set_open(builtin::PROJECT, false, DockArea::Right);
        self.layout.set_open(builtin::ASSETS, false, DockArea::Bottom);
    }

    /// Select only `e` (`None`: nothing).
    pub fn select(&mut self, e: Option<Entity>) {
        match e {
            Some(e) => self.selection.set_single(e),
            None => self.selection.clear(),
        }
        self.selected = e;
    }

    /// Select these; the last one is the primary one.
    pub(crate) fn select_all(&mut self, entities: impl IntoIterator<Item = Entity>) {
        self.selection.set(entities);
        self.selected = self.selection.primary();
    }

    /// Forget selected entities that are gone.
    pub(crate) fn drop_gone(&mut self, world: &World) {
        self.selection.retain_alive(world);
        self.selected = self.selection.primary();
    }
}

/// The in-app editor: dockable hierarchy, inspector, console, history and project tabs,
/// gizmo + picking, play / pause / stop / step, scene save/load, undo/redo, texture editor and
/// model editor. See the [crate docs](crate).
///
/// Adds [`UiPlugin`] (default settings) if no UI plugin exists yet, [`ScenePlugin`] and
/// [`SimControlPlugin`], and registers render components in the scene
/// [`ComponentRegistry`] ([`register_editor_components`]).
#[derive(Clone, Debug)]
pub struct EditorPlugin {
    /// Start with `FixedUpdate` paused.
    pub start_paused: bool,
    /// Default scene file.
    pub scene_path: String,
    /// Open the texture editor at startup.
    pub show_texture_editor: bool,
    /// Open the model editor at startup.
    pub show_model_editor: bool,
    /// Load and save the dock layout here (`None`: the default layout, not saved).
    pub layout_path: Option<String>,
    /// Project settings file (read at startup when it exists).
    pub project_path: String,
}

impl Default for EditorPlugin {
    fn default() -> Self {
        Self {
            start_paused: true,
            scene_path: "scene.ron".into(),
            show_texture_editor: false,
            show_model_editor: false,
            layout_path: None,
            project_path: "project.ron".into(),
        }
    }
}

impl Plugin for EditorPlugin {
    fn build(&self, app: &mut App) {
        if !app.has_plugin(std::any::type_name::<UiPlugin>()) {
            app.add_plugin(UiPlugin::default());
        }
        app.add_plugin(ScenePlugin);
        register_editor_components(app.resources.init::<ComponentRegistry>());
        app.add_plugin(SimControlPlugin {
            paused: self.start_paused,
        });
        app.init_resource::<RenderAssets>();
        app.init_resource::<EditorPanels>();
        let mut state = EditorState::new(self);
        if let Some(path) = &self.layout_path {
            state.layout_reads.push(
                path.clone(),
                read_file_with(path.clone(), |path, bytes| {
                    serde_json::from_slice::<DockLayout>(&bytes).map_err(|e| format!("{path}: {e}"))
                }),
            );
        }
        state.project_reads.push(
            "startup",
            read_file_with(self.project_path.clone(), |path, bytes| {
                let text = String::from_utf8(bytes).map_err(|e| format!("{path}: {e}"))?;
                ProjectSettings::from_ron(&text).map_err(|e| format!("{path}: {e}"))
            }),
        );
        app.insert_resource(state);
        app.init_resource::<EditorHistory>();
        add_editor_camera(app);
        add_outlines(app);
        app.add_plugin(EditorAssetsPlugin);
        let mut tex = TextureEditor::default();
        tex.open = self.show_texture_editor;
        app.insert_resource(tex);
        let mut model = ModelEditor::default();
        model.open = self.show_model_editor;
        app.insert_resource(model);
        app.add_system_named(Stage::PreUpdate, "editor::resolve_meshes", |sys| {
            scene_ops::resolve_mesh_sources(sys.world, sys.resources.get_mut::<RenderAssets>());
        });
        app.add_system_named(Stage::Update, "editor::ui", editor_ui_system);
        // Visual scripting: the script graph tab (Window menu, F6).
        app.add_plugin(crate::GraphEditorPlugin);
    }
}

fn fingerprint(s: &MeshSource) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    match s {
        MeshSource::Data(m) => {
            ("data", m.positions.len(), m.indices.len()).hash(&mut h);
            for p in m.positions.iter().take(8).chain(m.positions.iter().rev().take(8)) {
                p.map(f32::to_bits).hash(&mut h);
            }
        }
        other => format!("{other:?}").hash(&mut h),
    }
    h.finish()
}

/// What an entity's mesh was made from.
struct MeshPrint {
    source: u64,
    from_file: bool,
}

/// Rebuild GPU meshes whose [`MeshSource`] changed (edits, undo/redo).
fn sync_mesh_sources(world: &mut World, assets: Option<&mut RenderAssets>, prints: &mut HashMap<Entity, MeshPrint>) {
    let Some(assets) = assets else { return };
    let mut seen = HashMap::with_capacity(prints.len());
    let mut stale = Vec::new();
    for (e, source, mesh) in world.query::<(Entity, &MeshSource, &Mesh3d)>().iter() {
        let print = MeshPrint {
            source: fingerprint(source),
            from_file: source.file_path().is_some(),
        };
        if let Some(old) = prints.get(&e).filter(|old| old.source != print.source) {
            if print.from_file || old.from_file {
                // `space3d-level-assets` puts up and takes down what comes from files. (Their
                // meshes are shared.)
            } else if source.is_drawable() {
                assets.update_mesh(mesh.0, source.mesh());
            } else {
                stale.push(e);
            }
        }
        seen.insert(e, print);
    }
    // Whatever had its mesh from a source and has none any more is not drawn as if it had.
    let gone =
        |e: &Entity| !seen.contains_key(e) && world.satisfies::<&Mesh3d>(*e) && !world.satisfies::<&MeshSource>(*e);
    stale.extend(prints.keys().copied().filter(gone));
    for e in stale {
        // The mesh itself stays: an undo step may hold it.
        let _ = world.remove_one::<Mesh3d>(e);
        seen.remove(&e);
    }
    *prints = seen;
}

pub(crate) fn with_registry<R>(
    sys: &mut SystemCtx,
    f: impl FnOnce(&mut World, &ComponentRegistry, &mut space3d_core::Resources) -> R,
) -> Option<R> {
    let registry = sys.resources.remove::<ComponentRegistry>()?;
    let out = f(sys.world, &registry, sys.resources);
    sys.resources.insert(registry);
    Some(out)
}

/// The selected entities whose ancestors are not selected (operating on them covers the rest).
pub(crate) fn selection_roots(world: &World, selection: &[Entity]) -> Vec<Entity> {
    let set: HashSet<Entity> = selection.iter().copied().collect();
    let above = |e: Entity| world.get::<&Parent>(e).ok().map(|p| p.0);
    selection
        .iter()
        .copied()
        .filter(|&e| {
            let mut seen = HashSet::from([e]);
            let mut cur = above(e);
            // (In a ring of parents the way up comes back: what is there has no top.)
            while let Some(p) = cur.filter(|&p| seen.insert(p)) {
                if set.contains(&p) {
                    return false;
                }
                cur = above(p);
            }
            true
        })
        .collect()
}

pub(crate) struct Tools<'a> {
    pub(crate) state: &'a mut EditorState,
    pub(crate) history: &'a mut EditorHistory,
    tex: &'a mut TextureEditor,
    model: &'a mut ModelEditor,
}

/// Run `f` with the editor's tools. `None` when the editor's resources are missing.
pub(crate) fn with_tools<R>(sys: &mut SystemCtx, f: impl FnOnce(&mut SystemCtx, &mut Tools) -> R) -> Option<R> {
    let mut state = sys.resources.remove::<EditorState>();
    let mut history = sys.resources.remove::<EditorHistory>();
    let mut tex = sys.resources.remove::<TextureEditor>();
    let mut model = sys.resources.remove::<ModelEditor>();
    let out = match (&mut state, &mut history, &mut tex, &mut model) {
        (Some(state), Some(history), Some(tex), Some(model)) => Some(f(
            sys,
            &mut Tools {
                state,
                history,
                tex,
                model,
            },
        )),
        _ => None,
    };
    if let Some(state) = state {
        sys.resources.insert(state);
    }
    if let Some(history) = history {
        sys.resources.insert(history);
    }
    if let Some(tex) = tex {
        sys.resources.insert(tex);
    }
    if let Some(model) = model {
        sys.resources.insert(model);
    }
    out
}

impl Tools<'_> {
    /// Whether [`Self::undo`] has a step to take. Hosted and playing, the edits from before
    /// Play are not offered: undone now, Stop would bring them back without their undo steps.
    pub(crate) fn can_undo(&self) -> bool {
        let floor = match &self.state.play {
            Some(session) if self.state.hosted => session.history.len,
            _ => 0,
        };
        self.history.undo_len() > floor
    }

    /// Whether [`Self::redo`] has a step to take (hosted, not while playing).
    pub(crate) fn can_redo(&self) -> bool {
        self.history.can_redo() && !(self.state.hosted && self.state.is_playing())
    }

    /// Undo one step. `false` when there is none to take.
    pub(crate) fn undo(&mut self, sys: &mut SystemCtx) -> bool {
        if !self.can_undo() {
            self.state.set_status(if self.history.can_undo() {
                "stop to undo the edits made before Play"
            } else {
                "nothing to undo"
            });
            return false;
        }
        let label = with_registry(sys, |w, r, _| self.history.undo(w, r)).flatten();
        match label {
            Some(l) => {
                self.state.set_status(format!("undo: {l}"));
                true
            }
            None => false,
        }
    }

    pub(crate) fn redo(&mut self, sys: &mut SystemCtx) {
        let label = with_registry(sys, |w, r, _| self.history.redo(w, r)).flatten();
        match label {
            Some(l) => self.state.set_status(format!("redo: {l}")),
            None => self.state.set_status("nothing to redo"),
        }
    }

    /// Serialize the scene now (it needs the world) and encode + write it in the background.
    /// Hosted, the host system sends it to the page instead.
    fn save_scene(&mut self, sys: &mut SystemCtx) {
        if self.state.hosted {
            self.state.save_requested = true;
            return;
        }
        let path = self.state.scene_path.clone();
        let result = with_registry(sys, |w, r, _| {
            scene_ops::save_scene(w, r).map(|scene| (scene, scene_ops::session_only_render_state(w, r)))
        });
        match result {
            Some(Ok((scene, session_only))) => {
                let format = SceneFormat::from_path(&path);
                let note = if session_only > 0 {
                    format!(
                        " · {session_only} entities have a mesh without MeshSource or a texture: \
                         kept in this session only"
                    )
                } else {
                    String::new()
                };
                self.state.set_status(format!("saving {path}..."));
                self.state.scene_writes.push(
                    note,
                    write_file_with(path, move || scene.to_bytes(format).map_err(|e| e.to_string())),
                );
            }
            Some(Err(e)) => self.state.set_status(format!("save failed: {e}")),
            None => self.state.set_status("no component registry"),
        }
    }

    /// Read + parse the scene file in the background; [`Self::poll_io`] swaps it in.
    fn open_scene(&mut self, sys: &mut SystemCtx) {
        if self.state.hosted {
            self.state.set_status("the page around the editor opens scenes");
            return;
        }
        self.stop(sys);
        let path = self.state.scene_path.clone();
        self.state.set_status(format!("loading {path}..."));
        let task = read_file_with(path.clone(), |path, bytes| {
            Scene::from_bytes(&bytes, SceneFormat::from_path(path)).map_err(|e| format!("{path}: {e}"))
        });
        self.state.scene_reads.push(path, task);
    }

    fn new_scene(&mut self, sys: &mut SystemCtx) {
        self.stop(sys);
        with_registry(sys, |w, r, res| {
            scene_ops::clear_scene(w, r, res.get_mut::<RenderAssets>())
        });
        self.history.clear();
        self.state.select(None);
        self.free_unused_textures(sys);
        self.state.set_status("new scene");
    }

    /// Free editor-uploaded textures no material uses (only valid right after the undo history
    /// was cleared: history entries may reference textures).
    pub(crate) fn free_unused_textures(&mut self, sys: &mut SystemCtx) {
        let used: HashSet<TextureHandle> = sys
            .world
            .query::<&Material>()
            .iter()
            .filter_map(|m| m.base_color_texture)
            .collect();
        let Some(assets) = sys.resources.get_mut::<RenderAssets>() else {
            return;
        };
        self.state.owned_textures.retain(|t| {
            let keep = used.contains(t);
            if !keep {
                assets.remove_texture(*t);
            }
            keep
        });
        if self
            .state
            .applied_texture
            .is_some_and(|(_, t)| !self.state.owned_textures.contains(&t))
        {
            self.state.applied_texture = None;
        }
    }

    fn poll_io(&mut self, sys: &mut SystemCtx) {
        for (path, loaded) in self.state.scene_reads.poll() {
            match loaded {
                Ok(mut scene) => {
                    // Everything here goes by ids: it would delete the other one.
                    let renewed = renew_repeated(&mut scene);
                    let result = with_registry(sys, |w, r, res| {
                        scene_ops::load_scene(w, r, res.get_mut::<RenderAssets>(), &scene)
                    });
                    match result {
                        Some(Ok(spawned)) => {
                            self.history.clear();
                            self.state.select(None);
                            self.free_unused_textures(sys);
                            let mut status = format!("loaded {path} ({} entities)", spawned.len());
                            let mended = scene_ops::mended(sys.world, &scene, &spawned, &renewed);
                            if let Some(first) = mended.first() {
                                status += &format!(" · {first}");
                            }
                            if mended.len() > 1 {
                                status += &format!(" · and {} more like that", mended.len() - 1);
                            }
                            self.state.set_status(status);
                        }
                        Some(Err(e)) => self.state.set_status(format!("load failed: {e}")),
                        None => self.state.set_status("no component registry"),
                    }
                }
                Err(e) => self.state.set_status(format!("load failed: {e}")),
            }
        }
        for (note, result) in self.state.scene_writes.poll() {
            let msg = match result {
                Ok(msg) => msg + &note,
                Err(e) => format!("save failed: {e}"),
            };
            self.state.set_status(msg);
        }
        for (path, loaded) in self.state.layout_reads.poll() {
            match loaded {
                Ok(layout) => {
                    let layout = layout.sanitize();
                    self.state.layout_saved = serde_json::to_string(&layout).unwrap_or_default();
                    self.state.layout = layout;
                    for (id, _, area) in BUILTIN_TABS {
                        self.state.layout.ensure(id, area);
                    }
                    self.state.apply_sizes = true;
                    tracing::info!("editor: layout loaded from {path}");
                }
                // No layout file yet (first run): keep the default.
                Err(e) => tracing::debug!("editor: no layout: {e}"),
            }
        }
        for (label, loaded) in self.state.project_reads.poll() {
            match loaded {
                Ok(p) => {
                    self.state.project = p.sanitized();
                    self.apply_project(sys);
                    self.state
                        .set_status(format!("project settings loaded from {}", self.state.project_path));
                }
                Err(e) if label == "startup" => tracing::debug!("editor: no project settings: {e}"),
                Err(e) => self.state.set_status(format!("project settings: {e}")),
            }
        }
        for (_, result) in self.state.other_writes.poll() {
            match result {
                Ok(msg) => tracing::debug!("editor: {msg}"),
                Err(e) => self.state.set_status(format!("save failed: {e}")),
            }
        }
    }

    /// Write the layout a second after it last changed (native, when a layout file is set).
    fn persist_layout(&mut self, sys: &mut SystemCtx) {
        let Some(path) = self.state.layout_path.clone() else {
            return;
        };
        if cfg!(target_arch = "wasm32") {
            return;
        }
        let now = sys.resources.get::<Time>().map_or(0.0, |t| t.elapsed.as_secs_f64());
        let json = serde_json::to_string_pretty(&self.state.layout).unwrap_or_default();
        let compact = serde_json::to_string(&self.state.layout).unwrap_or_default();
        if compact == self.state.layout_saved {
            self.state.layout_save_at = None;
            return;
        }
        match self.state.layout_save_at {
            None => self.state.layout_save_at = Some(now + 1.0),
            Some(at) if now >= at => {
                self.state.layout_saved = compact;
                self.state.layout_save_at = None;
                self.state
                    .other_writes
                    .push(path.clone(), write_file(path, json.into_bytes()));
            }
            Some(_) => {}
        }
    }

    fn apply_project(&mut self, sys: &mut SystemCtx) {
        let hz = self.state.project.tick_hz;
        let rate = sys.resources.get::<TickRate>().copied().unwrap_or_default();
        if (rate.hz - hz).abs() > 1e-9 {
            let rate = TickRate { hz, ..rate };
            sys.resources.insert(rate);
            if let Some(t) = sys.resources.get_mut::<Time>() {
                t.fixed_delta = rate.step();
            }
        }
    }

    fn save_project(&mut self) {
        let path = self.state.project_path.clone();
        match self.state.project.to_ron() {
            Ok(text) => {
                self.state.set_status(format!("saving {path}..."));
                self.state.scene_writes.push("", write_file(path, text.into_bytes()));
            }
            Err(e) => self.state.set_status(format!("project settings: {e}")),
        }
    }

    fn reload_project(&mut self) {
        let path = self.state.project_path.clone();
        self.state.project_reads.push(
            "reload",
            read_file_with(path, |path, bytes| {
                let text = String::from_utf8(bytes).map_err(|e| format!("{path}: {e}"))?;
                ProjectSettings::from_ron(&text).map_err(|e| format!("{path}: {e}"))
            }),
        );
    }

    // ----- assets and prefabs -----

    /// Keep the asset browser on the project's asset folder; report background asset work.
    fn poll_assets(&mut self, sys: &mut SystemCtx) {
        let dir = std::path::PathBuf::from(&self.state.project.asset_dir);
        if self.state.assets.root() != dir {
            self.state.assets.set_root(dir);
        }
        self.state.assets.poll();
        if let Some(jobs) = sys.resources.get_mut::<AssetJobs>() {
            let messages = jobs.take_messages();
            let spawned = jobs.take_spawned();
            if let Some(m) = messages.last() {
                self.state.set_status(m.clone());
            }
            if self.state.hosted {
                self.state.problems.extend(messages);
            }
            if !spawned.is_empty() {
                self.state.selection.set(spawned);
                self.state.selected = self.state.selection.primary();
            }
        }
    }

    fn drop_asset(&mut self, sys: &mut SystemCtx, drag: &AssetDrag, at: Transform, target: Option<Entity>) {
        match drag.kind {
            AssetKind::Scene => {
                self.state.scene_path = crate::prefab::path_string(&drag.path);
                self.open_scene(sys);
            }
            _ => match spawn_asset(sys, self.history, drag, at, target) {
                Ok(spawned) => {
                    if drag.kind == AssetKind::Mesh && !spawned.is_empty() {
                        self.state.selection.set(spawned);
                        self.state.selected = self.state.selection.primary();
                    }
                    let what = match drag.kind {
                        AssetKind::Texture => "texture set",
                        AssetKind::Prefab => "instancing prefab...",
                        _ => "added",
                    };
                    self.state.set_status(format!("{what}: {}", drag.path.display()));
                }
                Err(e) => self.state.set_status(e),
            },
        }
    }

    fn asset_actions(&mut self, sys: &mut SystemCtx, actions: Vec<AssetAction>) {
        for a in actions {
            match a {
                AssetAction::OpenScene(path) => {
                    self.state.scene_path = crate::prefab::path_string(&path);
                    self.open_scene(sys);
                }
                AssetAction::Instantiate(path) => {
                    let drag = AssetDrag::from_path(path);
                    self.drop_asset(sys, &drag, Transform::IDENTITY, None);
                }
            }
        }
    }

    fn create_prefab(&mut self, sys: &mut SystemCtx, e: Entity) {
        if self.state.hosted {
            self.state.set_status("prefabs cannot be saved in this editor");
            return;
        }
        let dir = std::path::PathBuf::from(&self.state.project.asset_dir);
        match crate::prefab::create_prefab(sys, self.history, e, &dir) {
            Ok(path) => {
                self.state.set_status(format!("prefab {path}"));
                self.state.assets.rescan();
            }
            Err(err) => self.state.set_status(format!("create prefab: {err}")),
        }
    }

    // ----- play mode -----

    /// Play: from edit mode, remember the world first (Stop restores it).
    pub(crate) fn play(&mut self, sys: &mut SystemCtx) {
        self.begin_session(sys);
        if let Some(sim) = sys.resources.get_mut::<SimControl>() {
            sim.play();
        }
        self.state.set_status("playing (Stop restores the scene)");
    }

    fn begin_session(&mut self, sys: &mut SystemCtx) {
        if self.state.play.is_some() {
            return;
        }
        self.history.end_merge();
        let history = self.history.mark();
        if let Some(snapshot) = with_registry(sys, |w, r, _| WorldSnapshot::capture(w, r)) {
            self.state.play = Some(PlaySession { snapshot, history });
        }
    }

    pub(crate) fn pause(&mut self, sys: &mut SystemCtx) {
        if let Some(sim) = sys.resources.get_mut::<SimControl>() {
            sim.pause();
        }
    }

    fn toggle_play(&mut self, sys: &mut SystemCtx) {
        let paused = sys.resources.get::<SimControl>().is_none_or(|s| s.is_paused());
        if paused { self.play(sys) } else { self.pause(sys) }
    }

    pub(crate) fn step(&mut self, sys: &mut SystemCtx, n: u64) {
        self.begin_session(sys);
        if let Some(sim) = sys.resources.get_mut::<SimControl>() {
            sim.step(n);
        }
    }

    /// Stop: pause and bring the world back to how it was when Play was pressed. Edits made
    /// while playing are dropped from the undo history.
    pub(crate) fn stop(&mut self, sys: &mut SystemCtx) {
        if let Some(sim) = sys.resources.get_mut::<SimControl>() {
            sim.pause();
        }
        let Some(session) = self.state.play.take() else {
            return;
        };
        with_registry(sys, |w, r, _| session.snapshot.restore(w, r));
        self.history.forget_since(session.history);
        self.state.drop_gone(sys.world);
        self.state.set_status("stopped: scene restored");
    }

    // ----- scene edits -----

    pub(crate) fn add(&mut self, sys: &mut SystemCtx, kind: AddKind, parent: Option<Entity>) {
        let e = scene_ops::add_entity(sys, self.history, kind, parent);
        self.state.select(Some(e));
        self.state.set_status(format!("added {}", kind.label()));
    }

    /// The selection when `e` is part of it, else just `e`.
    fn targets(&self, sys: &SystemCtx, e: Entity) -> Vec<Entity> {
        if self.state.selection.contains(e) {
            selection_roots(sys.world, self.state.selection.as_slice())
        } else {
            vec![e]
        }
    }

    fn delete(&mut self, sys: &mut SystemCtx, targets: Vec<Entity>) {
        if targets.is_empty() {
            return;
        }
        scene_ops::delete_entities(sys, self.history, &targets);
        let n = targets.len();
        self.state.drop_gone(sys.world);
        self.state.set_status(if n > 1 {
            format!("deleted {n}")
        } else {
            "deleted".into()
        });
    }

    fn duplicate(&mut self, sys: &mut SystemCtx, targets: Vec<Entity>) {
        let copies = scene_ops::duplicate_entities(sys, self.history, &targets);
        if copies.is_empty() {
            return;
        }
        self.state.select_all(copies);
        self.state.set_status("duplicated");
    }

    pub(crate) fn delete_selected(&mut self, sys: &mut SystemCtx) {
        let targets = selection_roots(sys.world, self.state.selection.as_slice());
        self.delete(sys, targets);
    }

    pub(crate) fn duplicate_selected(&mut self, sys: &mut SystemCtx) {
        let targets = selection_roots(sys.world, self.state.selection.as_slice());
        self.duplicate(sys, targets);
    }

    fn reparent(&mut self, sys: &mut SystemCtx, child: Entity, parent: Option<Entity>) -> bool {
        if !crate::hierarchy::can_reparent(sys.world, child, parent) {
            return false;
        }
        let Some(id) = ensure_stable_id(sys.world, child) else {
            return false;
        };
        let before = sys
            .world
            .get::<&Parent>(child)
            .ok()
            .map(|p| p.0)
            .and_then(|p| ensure_stable_id(sys.world, p));
        let after = parent.and_then(|p| ensure_stable_id(sys.world, p));
        if before == after {
            return false;
        }
        let history = &mut *self.history;
        with_registry(sys, |w, r, _| {
            history.execute(EditCommand::reparent(id, before, after), w, r)
        });
        true
    }

    fn rename(&mut self, sys: &mut SystemCtx, e: Entity, text: String) {
        let Some(id) = ensure_stable_id(sys.world, e) else {
            return;
        };
        let before = sys.world.get::<&Name>(e).ok().map(|n| Name(n.0.clone()));
        let after = (!text.is_empty()).then_some(Name(text));
        if before.as_ref().map(|n| &n.0) == after.as_ref().map(|n| &n.0) {
            return;
        }
        let history = &mut *self.history;
        with_registry(sys, |w, r, _| {
            history.execute(EditCommand::set("Rename", id, before, after), w, r)
        });
        self.state.set_status("renamed");
    }

    fn apply_hierarchy(&mut self, sys: &mut SystemCtx, action: HierarchyAction) {
        match action {
            HierarchyAction::Select(e) => self.state.select(Some(e)),
            HierarchyAction::ToggleSelect(e) => {
                self.state.selection.toggle(e);
                self.state.selected = self.state.selection.primary();
            }
            HierarchyAction::SelectMany(list) => {
                self.state.selection.set(list);
                self.state.selected = self.state.selection.primary();
            }
            HierarchyAction::Rename(e, text) => self.rename(sys, e, text),
            HierarchyAction::Delete(e) => {
                let targets = self.targets(sys, e);
                self.delete(sys, targets);
            }
            HierarchyAction::Duplicate(e) => {
                let targets = self.targets(sys, e);
                self.duplicate(sys, targets);
            }
            HierarchyAction::Add(kind, parent) => self.add(sys, kind, parent),
            HierarchyAction::CreatePrefab(e) => self.create_prefab(sys, e),
            HierarchyAction::DropAsset(drag, target) => {
                // Under an entity: at its origin (local identity); else at the world origin.
                self.drop_asset(sys, &drag, Transform::IDENTITY, target);
            }
            HierarchyAction::Reparent { child, parent } => {
                let targets = self.targets(sys, child);
                let start = self.history.undo_len();
                let moved = targets
                    .into_iter()
                    .filter(|&c| Some(c) != parent)
                    .filter(|&c| self.reparent(sys, c, parent))
                    .count();
                if moved > 1 {
                    self.history.squash_since(start, format!("Reparent {moved} entities"));
                }
                if moved > 0 {
                    self.state.set_status("reparented");
                }
            }
        }
    }

    /// Texture editor "use on selection": set the image as the selected entity's material
    /// texture (undoable). The uploaded texture is re-used while the image is unchanged.
    fn texture_to_selection(&mut self, sys: &mut SystemCtx) {
        self.tex.apply_to_selection = false;
        let (Some(e), true) = (self.state.selected, self.tex.image().is_some()) else {
            self.state.set_status("select an entity with a material first");
            return;
        };
        let Some(id) = ensure_stable_id(sys.world, e) else {
            return;
        };
        let Some(assets) = sys.resources.get_mut::<RenderAssets>() else {
            return;
        };
        let revision = self.tex.revision();
        let handle = match self.state.applied_texture {
            Some((rev, handle)) if rev == revision && self.state.owned_textures.contains(&handle) => handle,
            _ => {
                let Some(img) = self.tex.image().cloned() else { return };
                let handle = assets.add_image(img);
                self.state.owned_textures.push(handle);
                self.state.applied_texture = Some((revision, handle));
                handle
            }
        };
        let before = sys.world.get::<&Material>(e).ok().map(|m| (*m).clone());
        let mut after = before.clone().unwrap_or_default();
        after.base_color_texture = Some(handle);
        let _ = sys.world.insert_one(e, after.clone());
        self.history
            .push(EditCommand::set("Set texture", id, before, Some(after)));
        self.state.set_status("texture applied to selection");
    }

    /// Model editor "add to scene" (undoable).
    fn model_to_scene(&mut self, sys: &mut SystemCtx) {
        self.model.add_to_scene = false;
        let mesh = self.model.mesh().clone();
        let color = self.model.color;
        let Some(assets) = sys.resources.get_mut::<RenderAssets>() else {
            return;
        };
        let handle = assets.add_mesh(mesh.clone());
        let e = sys.world.spawn((
            Name("Model".into()),
            Transform::IDENTITY,
            MeshSource::Data(mesh),
            Mesh3d(handle),
            Material::color(color.into()),
        ));
        scene_ops::record_spawn(sys, self.history, "Add model", &[e]);
        self.state.select(Some(e));
        self.state.set_status("model added to scene");
    }
}

fn menu_bar(ui: &mut egui::Ui, sys: &mut SystemCtx, t: &mut Tools, panels: &EditorPanels) {
    let frame = crate::widgets::menu_bar_frame(ui.style());
    egui::Panel::top("space3d_editor_menu").frame(frame).show(ui, |ui| {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if t.state.hosted {
                    // The page holds the file: only saving makes sense here.
                    if ui.button("Save").clicked() {
                        t.save_scene(sys);
                        ui.close();
                    }
                    return;
                }
                if ui.button("New scene").clicked() {
                    t.new_scene(sys);
                    ui.close();
                }
                ui.horizontal(|ui| {
                    ui.label("file");
                    ui.text_edit_singleline(&mut t.state.scene_path);
                });
                if ui.button("Open").clicked() {
                    t.open_scene(sys);
                    ui.close();
                }
                if ui.button("Save").clicked() {
                    t.save_scene(sys);
                    ui.close();
                }
                ui.separator();
                if ui.button("Project settings...").clicked() {
                    t.state.layout.open(builtin::PROJECT, DockArea::Right);
                    ui.close();
                }
                if ui.button("Quit").clicked() {
                    sys.send(space3d_core::AppExit);
                }
            });
            ui.menu_button("Edit", |ui| {
                let undo = t
                    .history
                    .undo_label()
                    .map(|l| format!("Undo {l}"))
                    .unwrap_or("Undo".into());
                if ui.add_enabled(t.can_undo(), egui::Button::new(undo)).clicked() {
                    t.undo(sys);
                    ui.close();
                }
                let redo = t
                    .history
                    .redo_label()
                    .map(|l| format!("Redo {l}"))
                    .unwrap_or("Redo".into());
                if ui.add_enabled(t.can_redo(), egui::Button::new(redo)).clicked() {
                    t.redo(sys);
                    ui.close();
                }
                ui.separator();
                let has_sel = !t.state.selection.is_empty();
                if ui.add_enabled(has_sel, egui::Button::new("Rename (F2)")).clicked() {
                    if let Some(e) = t.state.selected {
                        t.state.rename.start(sys.world, e);
                        t.state.layout.open(builtin::HIERARCHY, DockArea::Left);
                    }
                    ui.close();
                }
                if ui.add_enabled(has_sel, egui::Button::new("Duplicate")).clicked() {
                    t.duplicate_selected(sys);
                    ui.close();
                }
                if ui.add_enabled(has_sel, egui::Button::new("Delete")).clicked() {
                    t.delete_selected(sys);
                    ui.close();
                }
                if !t.state.hosted
                    && ui
                        .add_enabled(has_sel, egui::Button::new("Create prefab from selection"))
                        .clicked()
                {
                    if let Some(e) = t.state.selected {
                        t.create_prefab(sys, e);
                    }
                    ui.close();
                }
                if ui.add_enabled(has_sel, egui::Button::new("Deselect all")).clicked() {
                    t.state.select(None);
                    ui.close();
                }
            });
            ui.menu_button("Add", |ui| {
                for kind in AddKind::ALL {
                    if ui.button(kind.label()).clicked() {
                        t.add(sys, kind, None);
                        ui.close();
                    }
                }
            });
            ui.menu_button("Window", |ui| {
                let console = sys.resources.contains::<Console>();
                for (id, title, area) in BUILTIN_TABS {
                    if (id == builtin::CONSOLE && !console)
                        || (t.state.hosted && matches!(id, builtin::PROJECT | builtin::ASSETS))
                    {
                        continue;
                    }
                    let mut open = t.state.layout.is_open(id);
                    if ui.checkbox(&mut open, title).changed() {
                        t.state.layout.set_open(id, open, area);
                    }
                }
                for p in &panels.panels {
                    let mut open = t.state.layout.is_open(p.id());
                    let label = match p.shortcut() {
                        Some(sc) => format!("{} ({})", p.title(), ui.ctx().format_shortcut(&sc)),
                        None => p.title(),
                    };
                    if ui.checkbox(&mut open, label).changed() {
                        t.state.layout.set_open(p.id(), open, p.default_area());
                    }
                }
                if ui.button("Reset layout").clicked() {
                    t.state.layout = default_layout();
                    for p in &panels.panels {
                        t.state.layout.ensure(p.id(), p.default_area());
                    }
                    if t.state.hosted {
                        t.state.close_file_tabs();
                    }
                    t.state.apply_sizes = true;
                    ui.close();
                }
                ui.separator();
                ui.checkbox(&mut t.tex.open, "Texture editor");
                ui.checkbox(&mut t.model.open, "Model editor");
                if let Some(d) = sys.resources.get_mut::<DebugOverlay>() {
                    ui.checkbox(&mut d.visible, "Debug overlay (F3)");
                }
                if let Some(p) = sys.resources.get_mut::<Profiler>() {
                    ui.checkbox(&mut p.visible, "Profiler (F4)");
                }
                if let Some(c) = sys.resources.get_mut::<Console>() {
                    ui.checkbox(&mut c.visible, "Console overlay (`)");
                }
            });
            ui.separator();
            ui.label(egui::RichText::new(&t.state.status).weak());
        });
    });
}

/// Toolbar under the menu bar: play / pause / stop / step and the tick counter.
fn toolbar(ui: &mut egui::Ui, sys: &mut SystemCtx, t: &mut Tools) {
    let mut frame = crate::widgets::menu_bar_frame(ui.style());
    if t.state.is_playing() {
        // Tint the bar while a play session runs (edits are not kept after Stop).
        frame = frame.fill(egui::Color32::from_rgb(70, 52, 24));
    }
    egui::Panel::top("space3d_editor_toolbar").frame(frame).show(ui, |ui| {
        ui.horizontal(|ui| {
            let (tick, hz) = (
                sys.resources.get::<Time>().map_or(0, |t| t.tick),
                sys.resources.get::<TickRate>().map_or(0.0, |r| r.hz),
            );
            let paused = sys.resources.get::<SimControl>().is_none_or(|s| s.is_paused());
            let label = if paused { "Play" } else { "Pause" };
            if ui.button(label).on_hover_text("Space").clicked() {
                t.toggle_play(sys);
            }
            if ui
                .add_enabled(t.state.is_playing(), egui::Button::new("Stop"))
                .on_hover_text("Restore the scene from before Play (Shift+Space)")
                .clicked()
            {
                t.stop(sys);
            }
            if ui.button("Step").on_hover_text("Run one fixed tick (.)").clicked() {
                t.step(sys, 1);
            }
            ui.add(
                egui::DragValue::new(&mut t.state.step_count)
                    .range(1..=100_000)
                    .suffix(" ticks"),
            );
            if ui.button("Step N").clicked() {
                let n = t.state.step_count;
                t.step(sys, n);
            }
            let run = match (t.state.is_playing(), paused) {
                (false, _) => "editing",
                (true, true) => "paused",
                (true, false) => "playing",
            };
            ui.label(format!("tick {tick} @ {hz} Hz · {run}"));
            ui.separator();
            if let Some(camera) = sys.resources.get_mut::<EditorCamera>() {
                gizmo_toolbar(ui, &mut t.state.gizmo_settings, camera);
            }
        });
    });
}

/// The keys of the panels, which work wherever the pointer is: a panel's own (F6: the script graph),
/// F2 renames the selection in the hierarchy, F1 hides them all.
fn panel_keys(ctx: &egui::Context, sys: &SystemCtx, t: &mut Tools, panels: &EditorPanels) {
    use egui::{Key, KeyboardShortcut, Modifiers};
    for p in &panels.panels {
        if let Some(sc) = p.shortcut()
            && ctx.input_mut(|i| i.consume_shortcut(&sc))
        {
            let open = !t.state.layout.is_open(p.id());
            t.state.layout.set_open(p.id(), open, p.default_area());
        }
    }
    let pressed = |k: Key| ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::NONE, k)));
    if pressed(Key::F2)
        && let Some(e) = t.state.selected
    {
        t.state.rename.start(sys.world, e);
        t.state.layout.open(builtin::HIERARCHY, DockArea::Left);
    }
    if pressed(Key::F1) {
        t.state.visible = !t.state.visible;
    }
}

/// Whether the pointer is over an added panel: Delete, Space, undo and the like are its own there (a
/// graph canvas has them all).
fn over_a_panel(ctx: &egui::Context, state: &EditorState) -> bool {
    ctx.pointer_hover_pos()
        .is_some_and(|p| state.panel_rects.iter().any(|r| r.contains(p)))
}

fn shortcuts(ctx: &egui::Context, sys: &mut SystemCtx, t: &mut Tools, panels: &EditorPanels) {
    use egui::{Key, KeyboardShortcut, Modifiers};
    if ctx.egui_wants_keyboard_input() {
        return;
    }
    panel_keys(ctx, sys, t, panels);
    let pressed = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(m, k)));
    if pressed(Modifiers::COMMAND, Key::S) {
        t.save_scene(sys);
    }
    if pressed(Modifiers::COMMAND, Key::O) {
        t.open_scene(sys);
    }
    if over_a_panel(ctx, t.state) {
        return;
    }
    if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) || pressed(Modifiers::COMMAND, Key::Y) {
        t.redo(sys);
    } else if pressed(Modifiers::COMMAND, Key::Z) {
        t.undo(sys);
    }
    if pressed(Modifiers::COMMAND, Key::D) {
        t.duplicate_selected(sys);
    }
    if pressed(Modifiers::NONE, Key::Delete) {
        t.delete_selected(sys);
    }
    if pressed(Modifiers::NONE, Key::Escape) {
        t.state.select(None);
    }
    if pressed(Modifiers::SHIFT, Key::Space) {
        t.stop(sys);
    }
    if pressed(Modifiers::NONE, Key::Space) {
        t.toggle_play(sys);
    }
    if pressed(Modifiers::NONE, Key::Period) {
        t.step(sys, 1);
    }
}

/// While the game runs in a framed editor the keyboard is the game's: Space, Escape, WASD and
/// the other plain or Shift keys do not drive the editor (no widget sees them either). Ctrl/Cmd
/// shortcuts, F1 and typing into a text field still work.
fn leave_keys_to_the_game(ctx: &egui::Context, sys: &SystemCtx) {
    let running = sys.resources.get::<SimControl>().is_some_and(|s| !s.is_paused());
    if !running || ctx.text_edit_focused() {
        return;
    }
    ctx.input_mut(|i| {
        i.events.retain(|event| {
            !matches!(event, egui::Event::Key { key, modifiers, .. } if !modifiers.command && *key != egui::Key::F1)
        });
    });
}

/// Title of tab `id` when it can be drawn this run.
fn tab_title(id: &str, sys: &SystemCtx, panels: &EditorPanels) -> Option<String> {
    if let Some((_, title, _)) = BUILTIN_TABS.iter().find(|(b, _, _)| *b == id) {
        if id == builtin::CONSOLE && !sys.resources.contains::<Console>() {
            return None;
        }
        return Some((*title).to_owned());
    }
    panels.panels.iter().find(|p| p.id() == id).map(|p| p.title())
}

/// Draw the contents of tab `id`.
fn tab_contents(ui: &mut egui::Ui, id: &str, sys: &mut SystemCtx, t: &mut Tools, panels: &mut EditorPanels) {
    match id {
        builtin::HIERARCHY => {
            let count = crate::hierarchy::entity_count(sys.world);
            let info = match t.state.selection.len() {
                0 | 1 => format!("{count} entities"),
                n => format!("{n} of {count} selected"),
            };
            tab_info(ui, &info);
            crate::widgets::visible_scroll_bars(ui);
            let actions = hierarchy_ui(
                ui,
                sys.world,
                &t.state.selection,
                &mut t.state.hierarchy_filter,
                &mut t.state.rename,
            );
            for a in actions {
                t.apply_hierarchy(sys, a);
            }
        }
        builtin::INSPECTOR => {
            let info = match t.state.selection.len() {
                0 | 1 => String::new(),
                n => format!("{n} selected"),
            };
            tab_info(ui, &info);
            crate::widgets::visible_scroll_bars(ui);
            let mut prefab_action = None;
            // Full width whatever is selected: the panel keeps its width.
            egui::ScrollArea::vertical()
                .id_salt("space3d_inspector_scroll")
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    match (t.state.selected, sys.resources.get::<ComponentRegistry>()) {
                        (Some(e), Some(registry)) => {
                            prefab_action = crate::prefab::prefab_section_ui(ui, sys.world, e);
                            // MeshSource edits are picked up by `sync_mesh_sources`.
                            let _mesh_changed = inspector_ui(
                                ui,
                                sys.world,
                                registry,
                                sys.resources.get::<RenderAssets>(),
                                t.history,
                                &mut t.state.inspector,
                                e,
                            );
                        }
                        _ => {
                            ui.label("Select an entity (hierarchy or click in the viewport).");
                        }
                    }
                });
            if let Some(action) = prefab_action {
                match crate::prefab::run_prefab_action(sys, &action) {
                    Ok(Some(path)) => {
                        t.state.assets.reveal(path);
                        t.state.layout.open(builtin::ASSETS, DockArea::Bottom);
                    }
                    Ok(None) => t.state.set_status("prefab: working..."),
                    Err(e) => t.state.set_status(format!("prefab: {e}")),
                }
            }
        }
        builtin::ASSETS => {
            let actions = t.state.assets.ui(ui);
            t.asset_actions(sys, actions);
        }
        builtin::CONSOLE => {
            if let Some(c) = sys.resources.get_mut::<Console>() {
                c.ui(ui);
            }
        }
        builtin::HISTORY => history_ui(ui, sys, t),
        builtin::PROJECT => {
            tab_info(ui, "");
            let action = egui::ScrollArea::vertical()
                .id_salt("space3d_project_scroll")
                .auto_shrink([false, true])
                .show(ui, |ui| project_ui(ui, &mut t.state.project, &mut t.state.project_path))
                .inner;
            match action {
                Some(ProjectAction::Save) => t.save_project(),
                Some(ProjectAction::Reload) => t.reload_project(),
                Some(ProjectAction::Changed) => {
                    t.state.project = t.state.project.clone().sanitized();
                    t.apply_project(sys);
                }
                None => {}
            }
        }
        other => {
            if let Some(panel) = panels.get_mut(other) {
                t.state.panel_rects.push(ui.max_rect());
                let mut status = None;
                let mut cx = PanelCtx {
                    world: sys.world,
                    resources: sys.resources,
                    selection: &mut t.state.selection,
                    history: t.history,
                    status: &mut status,
                };
                panel.ui(ui, &mut cx);
                t.state.selected = t.state.selection.primary();
                if let Some(s) = status {
                    t.state.set_status(s);
                }
            }
        }
    }
}

/// A tab's info line (counts), right-aligned; the tab header is its title.
fn tab_info(ui: &mut egui::Ui, info: &str) {
    if !info.is_empty() {
        // One row: a bare right-to-left layout would take the whole height of the tab.
        let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(egui::RichText::new(info).weak());
        });
    }
}

/// The undo history: click a step to undo or redo up to it.
fn history_ui(ui: &mut egui::Ui, sys: &mut SystemCtx, t: &mut Tools) {
    let done: Vec<String> = t.history.undo_labels().map(str::to_owned).collect();
    let undone: Vec<String> = t.history.redo_labels().map(str::to_owned).collect();
    tab_info(ui, &format!("{} steps", done.len()));
    let mut target: Option<usize> = None;
    egui::ScrollArea::vertical()
        .id_salt("space3d_history_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if ui.selectable_label(done.is_empty(), "(scene opened)").clicked() {
                target = Some(0);
            }
            for (i, label) in done.iter().enumerate() {
                if ui.selectable_label(i + 1 == done.len(), label).clicked() {
                    target = Some(i + 1);
                }
            }
            for (i, label) in undone.iter().enumerate() {
                let text = egui::RichText::new(label).weak();
                if ui.selectable_label(false, text).clicked() {
                    target = Some(done.len() + i + 1);
                }
            }
        });
    if let Some(n) = target {
        while t.history.undo_len() > n && t.undo(sys) {}
        while t.history.undo_len() < n && t.history.can_redo() {
            t.redo(sys);
        }
    }
}

/// One docked area as an egui side/bottom panel. Returns tab actions.
fn dock_area(
    ui: &mut egui::Ui,
    area: DockArea,
    sys: &mut SystemCtx,
    t: &mut Tools,
    panels: &mut EditorPanels,
) -> Vec<TabAction> {
    let tabs: Vec<(String, String)> = t
        .state
        .layout
        .area(area)
        .tabs
        .iter()
        .filter_map(|id| tab_title(id, sys, panels).map(|title| (id.clone(), title)))
        .collect();
    if tabs.is_empty() {
        return Vec::new();
    }
    let active = t
        .state
        .layout
        .active_tab(area, |id| tabs.iter().any(|(t, _)| t == id))
        .map(str::to_owned);
    let size = t.state.layout.area(area).size;
    let frame = crate::widgets::panel_frame(ui.style());
    let panel = match area {
        DockArea::Left => egui::Panel::left("space3d_editor_hierarchy").size_range(160.0..=480.0),
        DockArea::Right => egui::Panel::right("space3d_editor_inspector").size_range(220.0..=560.0),
        _ => egui::Panel::bottom("space3d_editor_bottom").size_range(80.0..=600.0),
    };
    let panel = if t.state.apply_sizes {
        panel.exact_size(size)
    } else {
        panel.default_size(size)
    };
    let mut actions = Vec::new();
    let response = panel.frame(frame).show(ui, |ui| {
        actions = tab_bar(ui, area, &tabs, active.as_deref());
        if let Some(id) = &active {
            tab_contents(ui, id, sys, t, panels);
        }
    });
    let rect = response.response.rect;
    let measured = if area == DockArea::Bottom {
        rect.height()
    } else {
        rect.width()
    };
    if (measured - size).abs() > 0.5 && !t.state.apply_sizes {
        t.state.layout.set_size(area, measured.round());
    }
    actions
}

/// Floating tabs, each in its own window.
fn floating_tabs(
    ctx: &egui::Context,
    sys: &mut SystemCtx,
    t: &mut Tools,
    panels: &mut EditorPanels,
    viewport: egui::Rect,
) {
    let ids = t.state.layout.area(DockArea::Floating).tabs.clone();
    for id in ids {
        let Some(title) = tab_title(&id, sys, panels) else {
            continue;
        };
        let mut open = true;
        let mut dock: Option<DockArea> = None;
        egui::Window::new(title)
            .id(egui::Id::unique(("space3d_dock_float", id.as_str())))
            .open(&mut open)
            .default_size(egui::vec2(420.0, 300.0))
            .default_pos(viewport.center() - egui::vec2(210.0, 150.0))
            .constrain_to(viewport)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("dock:").weak());
                    for area in DockArea::DOCKED {
                        if ui.small_button(area.label()).clicked() {
                            dock = Some(area);
                        }
                    }
                });
                ui.separator();
                tab_contents(ui, &id, sys, t, panels);
            });
        if !open {
            t.state.layout.close(&id);
        } else if let Some(area) = dock {
            t.state.layout.move_tab(&id, area, None);
        }
    }
}

fn apply_tab_actions(layout: &mut DockLayout, actions: Vec<TabAction>) {
    for a in actions {
        match a {
            TabAction::Activate(id) => layout.activate(&id),
            TabAction::Move(id, area, index) => layout.move_tab(&id, area, index),
            TabAction::Close(id) => layout.close(&id),
        }
    }
}

/// The 3D view: its camera, the gizmo, what is drawn over it, and what a click or a box selects.
fn view_system(ctx: &egui::Context, viewport: egui::Rect, sys: &mut SystemCtx, t: &mut Tools) {
    let aspect = screen_aspect(sys.resources);
    let paused = sys.resources.get::<SimControl>().is_none_or(|s| s.is_paused());
    // While the game runs in a page the mouse is the game's.
    let watching = t.state.hosted && t.state.is_playing();
    let ours = !watching || paused;
    if ours
        && let Some(camera) = sys.resources.get_mut::<EditorCamera>().filter(|c| c.enabled)
        && let Some(end) = axis_widget(ctx, viewport, camera)
    {
        camera.look_from_side(end.direction());
    }
    if t.state.gizmo.is_dragging()
        && let Some(camera) = sys.resources.get_mut::<EditorCamera>()
    {
        camera.leave_the_finger();
    }
    editor_camera_input(ctx, viewport, sys, t.state.selection.as_slice());
    // The first of two fingers may have come down on an arrow.
    if sys
        .resources
        .get::<EditorCamera>()
        .is_some_and(EditorCamera::has_two_fingers)
    {
        t.state.gizmo.put_back(sys.world);
    }
    let mut tools = std::mem::take(&mut t.state.view_tools);
    if ours && let Some(seen) = seen(ctx, viewport, sys, t.state, aspect) {
        tools.paint_under(&seen);
    }
    let camera = sys.resources.get::<EditorCamera>();
    let outcome = if watching {
        // Stop puts everything back: nothing is moved before that.
        match paused {
            true => Gizmo::click_only(ctx, viewport, camera),
            false => ViewportOutcome::default(),
        }
    } else {
        t.state.gizmo.interact(
            ctx,
            viewport,
            sys.world,
            t.history,
            t.state.selection.as_slice(),
            &mut t.state.gizmo_settings,
            camera,
            aspect,
        )
    };
    let busy = outcome.dragging || camera.is_some_and(EditorCamera::is_dragging);
    let taken = match seen(ctx, viewport, sys, t.state, aspect) {
        Some(seen) if ours => tools.take(&seen, outcome.pressed, busy),
        _ => {
            tools.forget();
            None
        }
    };
    t.state.view_tools = tools;
    let Some(taken) = taken else { return };
    let more = ctx.input(|i| i.modifiers.command || i.modifiers.ctrl || i.modifiers.shift);
    match (taken.by, more) {
        (By::Click, true) => {
            for e in taken.entities {
                t.state.selection.toggle(e);
            }
            t.state.selected = t.state.selection.primary();
        }
        (By::Box, true) => {
            let mut all = t.state.selection.as_slice().to_vec();
            let new = taken.entities.into_iter().filter(|e| !all.contains(e));
            let new: Vec<Entity> = new.collect();
            all.extend(new);
            t.state.select_all(all);
        }
        (_, false) => t.state.select_all(taken.entities),
    }
}

/// What the view shows now. `None` without a camera.
fn seen<'a>(
    ctx: &'a egui::Context,
    view: egui::Rect,
    sys: &'a SystemCtx,
    state: &'a EditorState,
    aspect: f32,
) -> Option<Seen<'a>> {
    let own = sys.resources.get::<EditorCamera>();
    Some(Seen {
        ctx,
        view,
        world: sys.world,
        assets: sys.resources.get::<RenderAssets>(),
        files: sys.resources.get::<LevelAssets>(),
        camera: shown_camera(sys.world, own, aspect)?,
        own_camera: own.is_some_and(|camera| camera.enabled),
        aspect,
        selected: state.selection.as_slice(),
        hosted: state.hosted,
    })
}

/// `Stage::Update`: the whole editor UI.
pub(crate) fn editor_ui_system(sys: &mut SystemCtx) {
    let Some(ctx) = EguiContext::active_context(sys) else {
        return;
    };
    let (Some(mut state), Some(mut history), Some(mut tex), Some(mut model)) = (
        sys.resources.remove::<EditorState>(),
        sys.resources.remove::<EditorHistory>(),
        sys.resources.remove::<TextureEditor>(),
        sys.resources.remove::<ModelEditor>(),
    ) else {
        return;
    };
    let mut panels = sys.resources.remove::<EditorPanels>().unwrap_or_default();
    {
        let mut t = Tools {
            state: &mut state,
            history: &mut history,
            tex: &mut tex,
            model: &mut model,
        };
        t.poll_io(sys);
        t.poll_assets(sys);
        // `selected` set from outside (games, tests) selects just that entity.
        if t.state.selected != t.state.selection.primary() {
            let e = t.state.selected;
            t.state.select(e);
        }
        t.state.selection.retain_alive(sys.world);
        t.state.selected = t.state.selection.primary();
        for p in &panels.panels {
            t.state.layout.ensure(p.id(), p.default_area());
        }
        // Background work of the added panels.
        for p in panels.panels.iter_mut() {
            let mut status = None;
            let mut cx = PanelCtx {
                world: sys.world,
                resources: sys.resources,
                selection: &mut t.state.selection,
                history: t.history,
                status: &mut status,
            };
            p.update(&mut cx);
            if let Some(s) = status {
                t.state.set_status(s);
            }
        }
        t.state.selected = t.state.selection.primary();
        t.state.view_tools.give_up(&ctx);
        t.state.gizmo.give_up(&ctx, sys.world);
        if t.state.hosted {
            leave_keys_to_the_game(&ctx, sys);
            if !t.state.bare && !ctx.egui_wants_keyboard_input() {
                panel_keys(&ctx, sys, &mut t, &panels);
            }
            let ours = !over_a_panel(&ctx, t.state);
            let pressed = read_keys(&ctx, sys, t.state.is_playing(), ours);
            t.state.pressed.extend(pressed);
        } else {
            shortcuts(&ctx, sys, &mut t, &panels);
        }
        t.state.panel_rects.clear();

        let mut viewport = ctx.content_rect();
        let show_panels = t.state.shows_panels();
        if show_panels {
            let mut actions = Vec::new();
            EguiContext::with_root_ui(sys, |ui, sys| {
                menu_bar(ui, sys, &mut t, &panels);
                toolbar(ui, sys, &mut t);
                for area in DockArea::DOCKED {
                    actions.extend(dock_area(ui, area, sys, &mut t, &mut panels));
                }
                viewport = ui.available_rect_before_wrap();
            });
            t.state.apply_sizes = false;
            apply_tab_actions(&mut t.state.layout, actions);
            floating_tabs(&ctx, sys, &mut t, &mut panels, viewport);
            if let Some(action) = viewport_drop_zones(&ctx, viewport, &t.state.layout) {
                apply_tab_actions(&mut t.state.layout, vec![action]);
            }
            // Over the viewport: never over the menu bar or the side panels.
            t.tex.show_in(&ctx, viewport);
            t.model.show_in(&ctx, viewport);
        } else {
            t.tex.poll_io();
            t.model.poll_io();
        }
        t.state.selected = t.state.selection.primary();
        if t.tex.apply_to_selection {
            t.texture_to_selection(sys);
        }
        if t.model.add_to_scene {
            t.model_to_scene(sys);
        }
        if t.model.open {
            t.model.sync_preview(sys.world, sys.resources, &ctx);
        } else {
            // Free the preview target and entities while the window is closed.
            t.model.destroy_preview(sys.world, sys.resources, &ctx);
        }

        // The engine tools (F3 / F4 / console) dock inside the viewport, clear of the menu bar
        // and the side panels (the whole screen while the editor UI is hidden).
        set_tool_dock_area(sys.resources, viewport);

        // Assets dropped on the viewport: meshes / prefabs where the pointer ray meets the
        // picked surface (or the ground plane), textures onto the entity under the pointer.
        if show_panels
            && ctx.input(|i| i.pointer.any_released())
            && let Some(p) = ctx.pointer_interact_pos().filter(|p| viewport.contains(*p))
            && ctx.layer_id_at(p).is_none_or(|l| l.order == egui::Order::Background)
            && let Some(drag) = egui::DragAndDrop::take_payload::<AssetDrag>(&ctx)
        {
            let aspect = screen_aspect(sys.resources);
            let screen = ctx.content_rect().size();
            let size = space3d_core::glam::Vec2::new(screen.x, screen.y);
            let cam = shown_camera(sys.world, sys.resources.get::<EditorCamera>(), aspect);
            let (at, target) = match cam {
                Some(cam) => {
                    let (o, d) = cam.ray(space3d_core::glam::Vec2::new(p.x, p.y), size);
                    let hit = crate::viewport::pick(sys.world, sys.resources.get::<RenderAssets>(), o, d);
                    let point = match hit {
                        Some((_, dist)) => o + d * dist,
                        None if d.y < -1e-4 => o + d * (-o.y / d.y),
                        None => o + d * 5.0,
                    };
                    (Transform::from_xyz(point.x, point.y, point.z), hit.map(|h| h.0))
                }
                None => (Transform::IDENTITY, None),
            };
            // A texture goes onto the entity under the pointer; meshes and prefabs are placed
            // at the hit point, not parented.
            let target = if drag.kind == AssetKind::Texture { target } else { None };
            t.drop_asset(sys, &drag, at, target);
        }

        // Viewport: camera, gizmo and selecting.
        if t.state.visible || t.state.bare {
            view_system(&ctx, viewport, sys, &mut t);
        } else {
            t.state.view_tools.forget();
        }
        sync_mesh_sources(
            sys.world,
            sys.resources.get_mut::<RenderAssets>(),
            &mut t.state.mesh_prints,
        );
        t.persist_layout(sys);
    }
    sys.resources.insert(state);
    sys.resources.insert(history);
    sys.resources.insert(tex);
    sys.resources.insert(model);
    // Panels added while the UI ran (by a panel) land in a fresh resource: keep both.
    if let Some(added) = sys.resources.remove::<EditorPanels>() {
        for p in added.panels {
            panels.panels.retain(|q| q.id() != p.id());
            panels.panels.push(p);
        }
    }
    sys.resources.insert(panels);
}

/// Look at `target` from `eye` (convenience for editor setups).
pub fn camera_transform(eye: Vec3, target: Vec3) -> Transform {
    Transform::from_xyz(eye.x, eye.y, eye.z).looking_at(target, Vec3::Y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_roots_skip_selected_descendants() {
        let mut w = World::new();
        let a = w.spawn(());
        let b = w.spawn((Parent(a),));
        let c = w.spawn((Parent(b),));
        let d = w.spawn(());
        assert_eq!(selection_roots(&w, &[c, a, d]), vec![a, d]);
        assert_eq!(selection_roots(&w, &[c, b]), vec![b]);
    }
}
