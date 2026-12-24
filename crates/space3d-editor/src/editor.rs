//! [`EditorPlugin`], [`EditorState`] and the main editor UI system: the menu bar, the play
//! toolbar, the dock areas with their tabs ([`crate::panels`]) and the viewport.

use crate::asset_browser::{
    AssetAction, AssetBrowser, AssetDrag, AssetJobs, AssetKind, EditorAssetsPlugin, spawn_asset,
};
use crate::camera::{EditorCamera, add_editor_camera, editor_camera_input, shown_camera};
use crate::components::{MeshSource, ensure_stable_id, register_editor_components};
use crate::files::{IoJobs, read_file_with, write_file, write_file_with};
use crate::hierarchy::{HierarchyAction, RenameState, hierarchy_ui};
use crate::history::{EditCommand, EditorHistory};
use crate::inspector::{InspectorState, inspector_ui};
use crate::model_editor::ModelEditor;
use crate::panels::{
    DockArea, DockLayout, EditorPanels, PanelCtx, Selection, TabAction, builtin, tab_bar, viewport_drop_zones,
};
use crate::project::{ProjectAction, ProjectSettings, project_ui};
use crate::scene_ops::{self, AddKind};
use crate::sim::{SimControl, SimControlPlugin};
use crate::texture_editor::TextureEditor;
use crate::viewport::{Gizmo, GizmoSettings, gizmo_toolbar};
use space3d_core::glam::Vec3;
use space3d_core::hecs::{Entity, World};
use space3d_core::{App, Name, Parent, Plugin, Stage, SystemCtx, TickRate, Time, Transform};
use space3d_render::{Material, Mesh3d, RenderAssets, Renderer, TextureHandle};
use space3d_scene::{ComponentRegistry, Scene, SceneFormat, ScenePlugin, WorldSnapshot};
use space3d_ui::{Console, DebugOverlay, EguiContext, Profiler, UiPlugin, set_tool_dock_area};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

/// The world as it was when Play was pressed (Stop brings it back).
struct PlaySession {
    snapshot: WorldSnapshot,
    history_len: usize,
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
    gizmo: Gizmo,
    play: Option<PlaySession>,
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
    mesh_fingerprints: HashMap<Entity, u64>,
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
            play: None,
            scene_reads: IoJobs::default(),
            scene_writes: IoJobs::default(),
            layout_reads: IoJobs::default(),
            project_reads: IoJobs::default(),
            other_writes: IoJobs::default(),
            layout_save_at: None,
            apply_sizes: false,
            panel_rects: Vec::new(),
            mesh_fingerprints: HashMap::new(),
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

    /// Select only `e` (`None`: nothing).
    pub fn select(&mut self, e: Option<Entity>) {
        match e {
            Some(e) => self.selection.set_single(e),
            None => self.selection.clear(),
        }
        self.selected = e;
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

/// Rebuild GPU meshes whose [`MeshSource`] changed (edits, undo/redo).
fn sync_mesh_sources(world: &World, assets: Option<&mut RenderAssets>, prints: &mut HashMap<Entity, u64>) {
    let Some(assets) = assets else { return };
    let mut seen = HashMap::with_capacity(prints.len());
    for (e, source, mesh) in world.query::<(Entity, &MeshSource, &Mesh3d)>().iter() {
        let fp = fingerprint(source);
        if prints.get(&e).is_some_and(|&old| old != fp) {
            assets.update_mesh(mesh.0, source.mesh());
        }
        seen.insert(e, fp);
    }
    *prints = seen;
}

fn with_registry<R>(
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
    selection
        .iter()
        .copied()
        .filter(|&e| {
            let mut cur = world.get::<&Parent>(e).ok().map(|p| p.0);
            let mut guard = 0;
            while let Some(p) = cur {
                if set.contains(&p) {
                    return false;
                }
                guard += 1;
                if guard > 10_000 {
                    break;
                }
                cur = world.get::<&Parent>(p).ok().map(|p| p.0);
            }
            true
        })
        .collect()
}

struct Tools<'a> {
    state: &'a mut EditorState,
    history: &'a mut EditorHistory,
    tex: &'a mut TextureEditor,
    model: &'a mut ModelEditor,
}

mod actions;
mod controls;
mod docking;

use controls::{menu_bar, shortcuts, toolbar};
use docking::{apply_tab_actions, dock_area, floating_tabs};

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
        shortcuts(&ctx, sys, &mut t, &panels);
        t.state.panel_rects.clear();

        let mut viewport = ctx.content_rect();
        if t.state.visible {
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
        if t.state.visible
            && ctx.input(|i| i.pointer.any_released())
            && let Some(p) = ctx.pointer_interact_pos().filter(|p| viewport.contains(*p))
            && ctx.layer_id_at(p).is_none_or(|l| l.order == egui::Order::Background)
            && let Some(drag) = egui::DragAndDrop::take_payload::<AssetDrag>(&ctx)
        {
            let aspect = sys
                .resources
                .get::<Renderer>()
                .map(|r| r.size())
                .map_or(16.0 / 9.0, |(w, h)| w as f32 / h.max(1) as f32);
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

        // Viewport: gizmo + picking.
        if t.state.visible {
            let aspect = sys
                .resources
                .get::<Renderer>()
                .map(|r| r.size())
                .map_or(16.0 / 9.0, |(w, h)| w as f32 / h.max(1) as f32);
            editor_camera_input(&ctx, viewport, sys, t.state.selection.as_slice());
            let assets = sys.resources.get::<RenderAssets>();
            let camera = sys.resources.get::<EditorCamera>();
            let outcome = t.state.gizmo.interact(
                &ctx,
                viewport,
                sys.world,
                assets,
                t.history,
                t.state.selection.as_slice(),
                &mut t.state.gizmo_settings,
                camera,
                aspect,
            );
            if let Some(sel) = outcome.select {
                let toggle = ctx.input(|i| i.modifiers.command || i.modifiers.shift);
                match (sel, toggle) {
                    (Some(e), true) => t.state.selection.toggle(e),
                    (None, true) => {}
                    (e, false) => t.state.select(e),
                }
                t.state.selected = t.state.selection.primary();
            }
        }
        sync_mesh_sources(
            sys.world,
            sys.resources.get_mut::<RenderAssets>(),
            &mut t.state.mesh_fingerprints,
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
