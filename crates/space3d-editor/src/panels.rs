//! The editor shell's panels and docking: [`EditorPanel`] (the extension API), [`DockLayout`]
//! (which tab sits in which [`DockArea`], saved between runs) and the tab bars.
//!
//! Every panel is a tab. Built-in tabs (hierarchy, inspector, console...) and panels added with
//! [`EditorAppExt::add_editor_panel`] share the dock areas, the Window menu and the saved
//! layout. A tab is moved by dragging its header onto another area's tab bar (or onto an
//! edge of the viewport for an empty area, or onto the middle of the viewport to float it), or
//! with its context menu.
//!
//! **Stability:** this is the API other crates build panels on. [`PanelCtx`] only ever gains
//! fields; [`EditorPanel`] only gains methods with default bodies.

use crate::history::{EditCommand, EditorHistory};
use serde::{Deserialize, Serialize};
use space3d_core::hecs::{Entity, World};
use space3d_core::{App, Resources};
use space3d_scene::ComponentRegistry;

/// Where a tab is docked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DockArea {
    /// Left side panel (hierarchy by default).
    Left,
    /// Right side panel (inspector by default).
    Right,
    /// Bottom panel, between the side panels (console, assets by default).
    Bottom,
    /// Its own floating window over the viewport.
    Floating,
}

impl DockArea {
    /// The docked areas (with a tab bar).
    pub const DOCKED: [DockArea; 3] = [DockArea::Left, DockArea::Right, DockArea::Bottom];
    /// All areas.
    pub const ALL: [DockArea; 4] = [DockArea::Left, DockArea::Right, DockArea::Bottom, DockArea::Floating];

    /// Menu label.
    pub fn label(self) -> &'static str {
        match self {
            DockArea::Left => "Left",
            DockArea::Right => "Right",
            DockArea::Bottom => "Bottom",
            DockArea::Floating => "Floating window",
        }
    }

    /// Default size (width of a side panel, height of the bottom panel) in points.
    pub fn default_size(self) -> f32 {
        match self {
            DockArea::Left => 210.0,
            DockArea::Right => 280.0,
            DockArea::Bottom => 200.0,
            DockArea::Floating => 0.0,
        }
    }
}

/// One dock area's tabs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AreaLayout {
    /// The area.
    pub area: DockArea,
    /// Tab ids in order.
    pub tabs: Vec<String>,
    /// The shown tab (`None`: the first).
    pub active: Option<String>,
    /// Panel size in points (side panel width, bottom panel height; unused when floating).
    pub size: f32,
}

/// Which tab is where (saved to `editor_layout.json` by the editor).
///
/// Ids of panels that are not registered in this run (a crate that is not linked today) are
/// kept, so their place survives, but not drawn.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DockLayout {
    /// Format version.
    pub version: u32,
    /// The areas (each [`DockArea`] once).
    pub areas: Vec<AreaLayout>,
    /// Closed tabs (re-opened from the Window menu into their last area).
    pub closed: Vec<(String, DockArea)>,
}

impl Default for DockLayout {
    fn default() -> Self {
        Self {
            version: 1,
            areas: DockArea::ALL
                .iter()
                .map(|&area| AreaLayout {
                    area,
                    tabs: Vec::new(),
                    active: None,
                    size: area.default_size(),
                })
                .collect(),
            closed: Vec::new(),
        }
    }
}

impl DockLayout {
    /// The layout of `area`.
    pub fn area(&self, area: DockArea) -> &AreaLayout {
        self.areas.iter().find(|a| a.area == area).expect("every area exists")
    }

    fn area_mut(&mut self, area: DockArea) -> &mut AreaLayout {
        if !self.areas.iter().any(|a| a.area == area) {
            self.areas.push(AreaLayout {
                area,
                tabs: Vec::new(),
                active: None,
                size: area.default_size(),
            });
        }
        self.areas.iter_mut().find(|a| a.area == area).expect("just added")
    }

    /// Where tab `id` is docked (`None`: closed or unknown).
    pub fn find(&self, id: &str) -> Option<DockArea> {
        self.areas
            .iter()
            .find(|a| a.tabs.iter().any(|t| t == id))
            .map(|a| a.area)
    }

    /// Whether tab `id` is open.
    pub fn is_open(&self, id: &str) -> bool {
        self.find(id).is_some()
    }

    /// Make sure a known panel appears somewhere: open in `default` unless it is already placed
    /// or was closed by the user.
    pub fn ensure(&mut self, id: &str, default: DockArea) {
        if !self.is_open(id) && !self.closed.iter().any(|(c, _)| c == id) {
            self.area_mut(default).tabs.push(id.to_owned());
        }
    }

    /// Remove `id` from wherever it is.
    fn take(&mut self, id: &str) -> Option<DockArea> {
        let area = self.find(id)?;
        let a = self.area_mut(area);
        a.tabs.retain(|t| t != id);
        if a.active.as_deref() == Some(id) {
            a.active = None;
        }
        Some(area)
    }

    /// Move tab `id` to `area` (at `index`, or the end) and show it there.
    pub fn move_tab(&mut self, id: &str, area: DockArea, index: Option<usize>) {
        self.take(id);
        self.closed.retain(|(c, _)| c != id);
        let a = self.area_mut(area);
        let at = index.unwrap_or(a.tabs.len()).min(a.tabs.len());
        a.tabs.insert(at, id.to_owned());
        a.active = Some(id.to_owned());
    }

    /// Close tab `id` (remembering its area).
    pub fn close(&mut self, id: &str) {
        if let Some(area) = self.take(id) {
            self.closed.retain(|(c, _)| c != id);
            self.closed.push((id.to_owned(), area));
        }
    }

    /// Open tab `id` in its last area (or `default`) and show it.
    pub fn open(&mut self, id: &str, default: DockArea) {
        if let Some(area) = self.find(id) {
            self.area_mut(area).active = Some(id.to_owned());
            return;
        }
        let area = self.closed.iter().find(|(c, _)| c == id).map_or(default, |(_, a)| *a);
        self.move_tab(id, area, None);
    }

    /// Open or close tab `id`.
    pub fn set_open(&mut self, id: &str, open: bool, default: DockArea) {
        match (open, self.is_open(id)) {
            (true, false) => self.open(id, default),
            (false, true) => self.close(id),
            _ => {}
        }
    }

    /// Show tab `id` in its area.
    pub fn activate(&mut self, id: &str) {
        if let Some(area) = self.find(id) {
            self.area_mut(area).active = Some(id.to_owned());
        }
    }

    /// The tab shown in `area` among the `drawable` ones.
    pub fn active_tab(&self, area: DockArea, drawable: impl Fn(&str) -> bool) -> Option<&str> {
        let a = self.area(area);
        a.active
            .as_deref()
            .filter(|t| a.tabs.iter().any(|x| x == t) && drawable(t))
            .or_else(|| a.tabs.iter().map(String::as_str).find(|t| drawable(t)))
    }

    /// Set the size of `area`.
    pub fn set_size(&mut self, area: DockArea, size: f32) {
        self.area_mut(area).size = size;
    }

    /// Fix up a layout read from disk: every area once, no tab twice.
    pub fn sanitize(mut self) -> Self {
        let mut out = DockLayout {
            version: 1,
            closed: Vec::new(),
            ..DockLayout::default()
        };
        let mut seen = std::collections::HashSet::new();
        for area in DockArea::ALL {
            if let Some(a) = self.areas.iter_mut().find(|a| a.area == area) {
                let dst = out.area_mut(area);
                if a.size.is_finite() && a.size > 40.0 {
                    dst.size = a.size;
                }
                for t in a.tabs.drain(..) {
                    if seen.insert(t.clone()) {
                        dst.tabs.push(t);
                    }
                }
                dst.active = a.active.take();
            }
        }
        for (t, a) in self.closed {
            if seen.insert(t.clone()) {
                out.closed.push((t, a));
            }
        }
        out
    }
}

/// The selection: entities in the order they were picked; the last one is the *primary*
/// (the gizmo sits on it, the inspector shows it).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    entities: Vec<Entity>,
}

impl Selection {
    /// The primary (last picked) entity.
    pub fn primary(&self) -> Option<Entity> {
        self.entities.last().copied()
    }

    /// All selected entities (primary last).
    pub fn as_slice(&self) -> &[Entity] {
        &self.entities
    }

    /// Number of selected entities.
    pub fn len(&self) -> usize {
        self.entities.len()
    }

    /// Nothing selected.
    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    /// Whether `e` is selected.
    pub fn contains(&self, e: Entity) -> bool {
        self.entities.contains(&e)
    }

    /// Select only `e`.
    pub fn set_single(&mut self, e: Entity) {
        self.entities.clear();
        self.entities.push(e);
    }

    /// Replace the selection (the last entity becomes the primary).
    pub fn set(&mut self, entities: impl IntoIterator<Item = Entity>) {
        self.entities.clear();
        self.entities.extend(entities);
        // The last time one is named counts.
        let mut seen = std::collections::HashSet::new();
        self.entities.reverse();
        self.entities.retain(|e| seen.insert(*e));
        self.entities.reverse();
    }

    /// Add `e` (it becomes the primary).
    pub fn add(&mut self, e: Entity) {
        self.entities.retain(|x| *x != e);
        self.entities.push(e);
    }

    /// Add or remove `e` (Ctrl-click).
    pub fn toggle(&mut self, e: Entity) {
        if self.contains(e) {
            self.entities.retain(|x| *x != e);
        } else {
            self.entities.push(e);
        }
    }

    /// Deselect everything.
    pub fn clear(&mut self) {
        self.entities.clear();
    }

    /// Drop entities that no longer exist.
    pub fn retain_alive(&mut self, world: &World) {
        self.entities.retain(|e| world.contains(*e));
    }
}

/// What a panel gets each frame.
pub struct PanelCtx<'a> {
    /// The edited world.
    pub world: &'a mut World,
    /// The app's resources (the editor's own state is taken out while panels draw).
    pub resources: &'a mut Resources,
    /// The selection (change it to select).
    pub selection: &'a mut Selection,
    /// The undo history: record edits with [`PanelCtx::execute`] or `history.push`.
    pub history: &'a mut EditorHistory,
    pub(crate) status: &'a mut Option<String>,
}

impl PanelCtx<'_> {
    /// Show a message in the editor's status line.
    pub fn set_status(&mut self, msg: impl Into<String>) {
        *self.status = Some(msg.into());
    }

    /// The scene component registry.
    pub fn registry(&self) -> Option<&ComponentRegistry> {
        self.resources.get::<ComponentRegistry>()
    }

    /// Apply an undoable command and record it.
    pub fn execute(&mut self, cmd: EditCommand) {
        if let Some(registry) = self.resources.remove::<ComponentRegistry>() {
            self.history.execute(cmd, self.world, &registry);
            self.resources.insert(registry);
        }
    }
}

/// A dockable editor panel (a tab). See the [module docs](self).
pub trait EditorPanel: Send + Sync + 'static {
    /// Stable id (saved in the layout), e.g. `"my_crate.graph"`.
    fn id(&self) -> &str;
    /// Tab title.
    fn title(&self) -> String;
    /// Where the tab opens the first time.
    fn default_area(&self) -> DockArea {
        DockArea::Bottom
    }
    /// Draw the panel's contents.
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut PanelCtx);
    /// Called every frame, also while the tab is hidden or closed (background work).
    fn update(&mut self, _cx: &mut PanelCtx) {}
    /// Key that opens / closes the tab (also shown in the Window menu).
    fn shortcut(&self) -> Option<egui::KeyboardShortcut> {
        None
    }
}

/// Panels added with [`EditorAppExt::add_editor_panel`] (resource).
#[derive(Default)]
pub struct EditorPanels {
    pub(crate) panels: Vec<Box<dyn EditorPanel>>,
}

impl std::fmt::Debug for EditorPanels {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list()
            .entries(self.panels.iter().map(|p| p.id().to_owned()))
            .finish()
    }
}

impl EditorPanels {
    /// Add a panel (a panel with the same id is replaced).
    pub fn add(&mut self, panel: impl EditorPanel) {
        self.panels.retain(|p| p.id() != panel.id());
        self.panels.push(Box::new(panel));
    }

    /// Ids of the added panels.
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.panels.iter().map(|p| p.id())
    }

    /// The panel with `id`.
    pub fn get_mut(&mut self, id: &str) -> Option<&mut (dyn EditorPanel + 'static)> {
        self.panels.iter_mut().find(|p| p.id() == id).map(|p| &mut **p)
    }
}

/// `App` extension: add editor panels.
pub trait EditorAppExt {
    /// Add a dockable panel to the editor (before or after `EditorPlugin`).
    fn add_editor_panel(&mut self, panel: impl EditorPanel) -> &mut Self;
}

impl EditorAppExt for App {
    fn add_editor_panel(&mut self, panel: impl EditorPanel) -> &mut Self {
        self.resources.init::<EditorPanels>().add(panel);
        self
    }
}

/// Drag payload of a tab header.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TabDrag(pub String);

/// What the user did with a tab bar.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum TabAction {
    Activate(String),
    Move(String, DockArea, Option<usize>),
    Close(String),
}

/// Draw the tab bar of `area`: `tabs` are `(id, title)` of the drawable tabs. Returns actions.
pub(crate) fn tab_bar(
    ui: &mut egui::Ui,
    area: DockArea,
    tabs: &[(String, String)],
    active: Option<&str>,
) -> Vec<TabAction> {
    let mut actions = Vec::new();
    let bar = ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for (i, (id, title)) in tabs.iter().enumerate() {
            let on = active == Some(id.as_str());
            let text = if on {
                egui::RichText::new(title).strong()
            } else {
                egui::RichText::new(title)
            };
            let r = ui.add(egui::Button::selectable(on, text).sense(egui::Sense::click_and_drag()));
            if r.clicked() {
                actions.push(TabAction::Activate(id.clone()));
            }
            if r.dragged() {
                r.dnd_set_drag_payload(TabDrag(id.clone()));
            }
            if let Some(p) = r.dnd_release_payload::<TabDrag>()
                && p.0 != *id
            {
                actions.push(TabAction::Move(p.0.clone(), area, Some(i)));
            }
            r.context_menu(|ui| {
                for to in DockArea::ALL {
                    if to != area && ui.button(format!("Move to {}", to.label())).clicked() {
                        actions.push(TabAction::Move(id.clone(), to, None));
                        ui.close();
                    }
                }
                ui.separator();
                if ui.button("Close").clicked() {
                    actions.push(TabAction::Close(id.clone()));
                    ui.close();
                }
            });
        }
        // The rest of the row is a drop target too (append).
        let rest = ui.allocate_response(
            egui::vec2(ui.available_size_before_wrap().x.max(0.0), ui.spacing().interact_size.y),
            egui::Sense::hover(),
        );
        if let Some(p) = rest.dnd_release_payload::<TabDrag>() {
            actions.push(TabAction::Move(p.0.clone(), area, None));
        }
    });
    let _ = bar;
    ui.separator();
    actions
}

/// While a tab is dragged: drop zones on the viewport's edges for the empty docked areas and
/// its middle for a floating window. Returns the move when the tab is released over one.
pub(crate) fn viewport_drop_zones(ctx: &egui::Context, viewport: egui::Rect, layout: &DockLayout) -> Option<TabAction> {
    let payload = egui::DragAndDrop::payload::<TabDrag>(ctx)?;
    let edge = 48.0f32.min(viewport.width() / 4.0).min(viewport.height() / 4.0);
    let mut zones = Vec::new();
    for area in DockArea::DOCKED {
        if !layout.area(area).tabs.is_empty() {
            continue;
        }
        let r = viewport;
        let rect = match area {
            DockArea::Left => egui::Rect::from_min_max(r.min, egui::pos2(r.left() + edge, r.bottom())),
            DockArea::Right => egui::Rect::from_min_max(egui::pos2(r.right() - edge, r.top()), r.max),
            DockArea::Bottom => egui::Rect::from_min_max(egui::pos2(r.left(), r.bottom() - edge), r.max),
            DockArea::Floating => continue,
        };
        zones.push((area, rect));
    }
    zones.push((DockArea::Floating, viewport.shrink(edge)));
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("space3d_dock_zones"),
    ));
    let pointer = ctx.pointer_hover_pos();
    let mut hit = None;
    for (area, rect) in zones {
        let over = pointer.is_some_and(|p| rect.contains(p));
        if over {
            hit = Some(area);
        }
        let color = if over {
            egui::Color32::from_rgba_unmultiplied(90, 150, 255, 90)
        } else {
            egui::Color32::from_rgba_unmultiplied(90, 150, 255, 30)
        };
        if area != DockArea::Floating || over {
            painter.rect_filled(rect, 4.0, color);
        }
    }
    let released = ctx.input(|i| i.pointer.any_released());
    match (hit, released) {
        (Some(area), true) => {
            egui::DragAndDrop::clear_payload(ctx);
            Some(TabAction::Move(payload.0.clone(), area, None))
        }
        _ => None,
    }
}

/// Built-in tab ids.
pub mod builtin {
    /// Scene hierarchy.
    pub const HIERARCHY: &str = "editor.hierarchy";
    /// Inspector.
    pub const INSPECTOR: &str = "editor.inspector";
    /// Asset browser.
    pub const ASSETS: &str = "editor.assets";
    /// Console / log.
    pub const CONSOLE: &str = "editor.console";
    /// Undo history.
    pub const HISTORY: &str = "editor.history";
    /// Project settings.
    pub const PROJECT: &str = "editor.project";
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout() -> DockLayout {
        let mut l = DockLayout::default();
        l.ensure("a", DockArea::Left);
        l.ensure("b", DockArea::Left);
        l.ensure("c", DockArea::Bottom);
        l
    }

    #[test]
    fn move_close_open_keep_every_tab_once() {
        let mut l = layout();
        assert_eq!(l.find("a"), Some(DockArea::Left));
        assert_eq!(l.active_tab(DockArea::Left, |_| true), Some("a"));
        l.move_tab("a", DockArea::Right, None);
        assert_eq!(l.find("a"), Some(DockArea::Right));
        assert_eq!(l.area(DockArea::Left).tabs, vec!["b"]);
        assert_eq!(l.active_tab(DockArea::Right, |_| true), Some("a"));
        // Reorder inside an area.
        l.move_tab("c", DockArea::Left, Some(0));
        assert_eq!(l.area(DockArea::Left).tabs, vec!["c", "b"]);
        l.close("c");
        assert!(!l.is_open("c"));
        // ensure does not re-open what the user closed.
        l.ensure("c", DockArea::Bottom);
        assert!(!l.is_open("c"));
        // open goes back to the last area.
        l.open("c", DockArea::Bottom);
        assert_eq!(l.find("c"), Some(DockArea::Left));
        assert!(l.closed.is_empty());
        let all: usize = l.areas.iter().map(|a| a.tabs.len()).sum();
        assert_eq!(all, 3);
    }

    #[test]
    fn layout_round_trips_and_sanitizes() {
        let mut l = layout();
        l.set_size(DockArea::Left, 321.0);
        l.close("b");
        let json = serde_json::to_string(&l).unwrap();
        let back: DockLayout = serde_json::from_str(&json).unwrap();
        assert_eq!(back.clone().sanitize(), l);
        // Duplicates and a missing area are fixed.
        let mut broken = back;
        broken.areas.retain(|a| a.area != DockArea::Floating);
        broken.areas[0].tabs.push("c".into());
        broken.areas[0].size = f32::NAN;
        let fixed = broken.sanitize();
        assert_eq!(fixed.areas.len(), 4);
        let count = fixed.areas.iter().flat_map(|a| &a.tabs).filter(|t| *t == "c").count();
        assert_eq!(count, 1);
        assert_eq!(fixed.area(DockArea::Left).size, DockArea::Left.default_size());
    }

    #[test]
    fn active_tab_skips_undrawable_ones() {
        let mut l = layout();
        l.activate("b");
        assert_eq!(l.active_tab(DockArea::Left, |t| t != "b"), Some("a"));
        assert_eq!(l.active_tab(DockArea::Left, |_| false), None);
    }

    #[test]
    fn selection_primary_is_the_last_pick() {
        let mut w = World::new();
        let (a, b, c) = (w.spawn(()), w.spawn(()), w.spawn(()));
        let mut s = Selection::default();
        s.set_single(a);
        s.toggle(b);
        s.add(c);
        assert_eq!(s.as_slice(), &[a, b, c]);
        assert_eq!(s.primary(), Some(c));
        s.toggle(c);
        assert_eq!(s.primary(), Some(b));
        s.add(a);
        assert_eq!(s.as_slice(), &[b, a]);
        w.despawn(a).unwrap();
        s.retain_alive(&w);
        assert_eq!(s.as_slice(), &[b]);
    }
}
