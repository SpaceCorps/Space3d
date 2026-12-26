//! Graph editor panel: edits the visual script ([`space3d_graph::Script`]) of an entity.
//!
//! A canvas with pan (drag the background, middle mouse) and zoom (scroll wheel), an add-node
//! search menu (right-click, Space, or drop a wire on empty space), wires dragged between pins
//! with type checking, comment boxes that move the nodes inside them, undo/redo, and live
//! debugging while the game runs: the nodes that just ran glow, pins show their last value and
//! errors are shown on the node. A details strip edits the selected node's literal inputs and
//! lists the script's variables.

use egui::epaint::CubicBezierShape;
use egui::{Align2, Color32, CornerRadius, FontId, Key, Modifiers, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Vec2};
use space3d_core::hecs::{Entity, World};
use space3d_core::{Name, Resources};
use space3d_graph::{
    Comment, Graph, GraphDebug, Link, NodeDef, NodeId, NodeRegistry, PinRef, PinType, Script, ScriptState, Value,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

const NODE_W: f32 = 196.0;
const HEADER_H: f32 = 22.0;
const ROW_H: f32 = 18.0;
const PIN_R: f32 = 5.0;
/// Ticks over which the "just ran" glow fades.
const GLOW_TICKS: u64 = 20;
const UNDO_LIMIT: usize = 200;

/// Pan/zoom of the canvas: screen = canvas origin + `offset` + canvas position × `zoom`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GraphView {
    /// Pan, in screen points.
    pub offset: Vec2,
    /// Zoom factor.
    pub zoom: f32,
}

impl Default for GraphView {
    fn default() -> Self {
        Self {
            offset: Vec2::new(20.0, 20.0),
            zoom: 1.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct WireDrag {
    pin: PinRef,
    output: bool,
    ty: PinType,
}

#[derive(Clone, Debug)]
struct AddMenu {
    canvas_pos: Pos2,
    screen_pos: Pos2,
    query: String,
    from: Option<WireDrag>,
    focus: bool,
}

/// The graph editor (resource inserted by [`GraphEditorPlugin`]; also usable on its own with
/// [`GraphEditor::ui`]).
pub struct GraphEditor {
    /// Entity whose [`Script`] is edited.
    pub target: Option<Entity>,
    /// Switch to the selected entity when it has a script.
    pub follow_selection: bool,
    /// Pan/zoom.
    pub view: GraphView,
    /// Selected nodes.
    pub selected: BTreeSet<NodeId>,
    /// Selected comment (index into `Graph::comments`).
    pub selected_comment: Option<usize>,
    wire: Option<WireDrag>,
    menu: Option<AddMenu>,
    undo: Vec<Graph>,
    redo: Vec<Graph>,
    /// Coalesce consecutive edits of one literal into one undo step.
    last_edit: Option<(NodeId, String)>,
    status: String,
}

impl Default for GraphEditor {
    fn default() -> Self {
        Self {
            target: None,
            follow_selection: true,
            view: GraphView::default(),
            selected: BTreeSet::new(),
            selected_comment: None,
            wire: None,
            menu: None,
            undo: Vec::new(),
            redo: Vec::new(),
            last_edit: None,
            status: String::new(),
        }
    }
}

mod canvas;

fn node_size(def: Option<&NodeDef>) -> Vec2 {
    let rows = def.map_or(1, |d| {
        (d.exec_in.len() + d.inputs.len())
            .max(d.exec_out.len() + d.outputs.len())
            .max(1)
    });
    Vec2::new(NODE_W, HEADER_H + rows as f32 * ROW_H + 6.0)
}

/// Color of a pin/wire type.
pub fn pin_color(ty: PinType) -> Color32 {
    match ty {
        PinType::Exec => Color32::from_rgb(235, 235, 235),
        PinType::Bool => Color32::from_rgb(220, 70, 70),
        PinType::Int => Color32::from_rgb(40, 200, 170),
        PinType::Float => Color32::from_rgb(140, 220, 80),
        PinType::Vec3 => Color32::from_rgb(240, 200, 60),
        PinType::String => Color32::from_rgb(230, 110, 200),
        PinType::Entity => Color32::from_rgb(90, 160, 255),
        PinType::Any => Color32::from_rgb(170, 170, 170),
    }
}

/// Short text of a value on the canvas.
fn short(v: &Value) -> String {
    let s = match v {
        Value::Float(x) => {
            let t = format!("{x:.2}");
            t.trim_end_matches('0').trim_end_matches('.').to_owned()
        }
        other => other.to_string(),
    };
    if s.chars().count() > 18 {
        format!("{}…", s.chars().take(17).collect::<String>())
    } else {
        s
    }
}

/// Can a wire from `from` (output) go into `to` (input)?
fn compatible(from: PinType, to: PinType) -> bool {
    to.accepts(from)
}

impl GraphEditor {
    /// Editor showing `target`'s script.
    pub fn for_entity(target: Entity) -> Self {
        Self {
            target: Some(target),
            ..Default::default()
        }
    }

    /// Stable panel id (the editor panel API's `EditorPanel::id`, saved in layouts).
    pub const PANEL_ID: &'static str = "visual_script.graph";

    /// Panel title (`EditorPanel::title`).
    pub fn title(&self) -> String {
        "Script graph".into()
    }

    /// Last status message.
    pub fn status(&self) -> &str {
        &self.status
    }

    /// Undo steps available.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    fn push_undo(&mut self, g: &Graph) {
        self.undo.push(g.clone());
        if self.undo.len() > UNDO_LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.last_edit = None;
    }

    /// Undo the last edit of `graph`.
    pub fn undo(&mut self, graph: &mut Graph) {
        if let Some(prev) = self.undo.pop() {
            self.redo.push(std::mem::replace(graph, prev));
            self.status = "undo".into();
        }
        self.last_edit = None;
    }

    /// Redo.
    pub fn redo(&mut self, graph: &mut Graph) {
        if let Some(next) = self.redo.pop() {
            self.undo.push(std::mem::replace(graph, next));
            self.status = "redo".into();
        }
        self.last_edit = None;
    }

    /// Connect output `from` to input `to` if the types fit (replacing the link into a data
    /// input, or out of an exec output). Records undo. Returns whether it connected.
    pub fn connect(&mut self, graph: &mut Graph, registry: &NodeRegistry, from: PinRef, to: PinRef) -> bool {
        let ty = |p: &PinRef, input: bool| {
            graph
                .node_ref(p.node)
                .and_then(|n| registry.get(&n.kind))
                .and_then(|d| d.pin(&p.pin))
                .filter(|(_, i)| *i == input)
                .map(|(t, _)| t)
        };
        let (Some(ft), Some(tt)) = (ty(&from, false), ty(&to, true)) else {
            self.status = "not an output → input pair".into();
            return false;
        };
        if !compatible(ft, tt) {
            self.status = format!("type mismatch: {} → {}", ft.label(), tt.label());
            return false;
        }
        self.push_undo(graph);
        if tt == PinType::Exec {
            graph.links.retain(|l| l.from != from);
        } else {
            graph.links.retain(|l| l.to != to);
        }
        graph.links.push(Link { from, to });
        self.status = "connected".into();
        true
    }

    /// Delete the selected nodes and comment.
    pub fn delete_selected(&mut self, graph: &mut Graph) {
        if self.selected.is_empty() && self.selected_comment.is_none() {
            return;
        }
        self.push_undo(graph);
        for id in std::mem::take(&mut self.selected) {
            graph.remove_node(id);
        }
        if let Some(c) = self.selected_comment.take()
            && c < graph.comments.len()
        {
            graph.comments.remove(c);
        }
    }

    /// Add a comment around the selected nodes (or at `at`).
    pub fn add_comment(&mut self, graph: &mut Graph, registry: &NodeRegistry, at: Pos2) {
        self.push_undo(graph);
        let mut bounds = Rect::NOTHING;
        for n in graph.nodes.iter().filter(|n| self.selected.contains(&n.id)) {
            let def = registry.get(&n.kind).map(|d| &**d);
            bounds = bounds.union(Rect::from_min_size(Pos2::from(n.pos), node_size(def)));
        }
        let rect = if bounds.is_positive() {
            bounds.expand2(Vec2::new(16.0, 16.0)).with_min_y(bounds.min.y - 40.0)
        } else {
            Rect::from_min_size(at, Vec2::new(320.0, 180.0))
        };
        graph.comments.push(Comment {
            text: "Comment".into(),
            pos: rect.min.into(),
            size: rect.size().into(),
            color: [70, 90, 120],
        });
        self.selected_comment = Some(graph.comments.len() - 1);
    }

    /// Add a node of `kind` at canvas position `at` (records undo).
    pub fn add_node(&mut self, graph: &mut Graph, kind: &str, at: Pos2) -> NodeId {
        self.push_undo(graph);
        let id = graph.add_node(kind, at.into());
        self.selected = BTreeSet::from([id]);
        id
    }

    /// Show the editor in `ui`, editing the [`Script`] of [`Self::target`] in `world`.
    /// `selected` is the host's entity selection (followed when [`Self::follow_selection`]).
    pub fn ui(&mut self, ui: &mut egui::Ui, world: &mut World, resources: &Resources, selected: Option<Entity>) {
        self.edit(ui, world, resources, selected);
    }

    /// [`Self::ui`], answering whether it changed a script.
    fn edit(&mut self, ui: &mut egui::Ui, world: &mut World, resources: &Resources, selected: Option<Entity>) -> bool {
        let Some(registry) = resources.get::<NodeRegistry>() else {
            ui.label("Add space3d_graph::GraphPlugin to use visual scripts.");
            return false;
        };
        if self.follow_selection
            && let Some(sel) = selected
            && world.satisfies::<&Script>(sel)
            && self.target != Some(sel)
        {
            self.retarget(Some(sel));
        }
        if self.target.is_none_or(|t| !world.satisfies::<&Script>(t)) {
            let first = scripted_entities(world).first().map(|(e, _)| *e);
            self.retarget(first);
        }

        let mut graph = self
            .target
            .and_then(|e| world.get::<&Script>(e).ok().map(|s| s.graph.clone()));
        let (debug, vars) = self
            .target
            .and_then(|e| {
                world
                    .get::<&ScriptState>(e)
                    .ok()
                    .map(|s| (s.debug.clone(), s.vars.clone()))
            })
            .unwrap_or_default();
        let before = graph.clone();

        self.toolbar(ui, world, graph.as_mut(), registry);
        ui.separator();
        match graph.as_mut() {
            None => {
                ui.label("No entity has a Script. Add `space3d_graph::Script` to an entity.");
            }
            Some(g) => {
                egui::Panel::left("space3d_graph_details")
                    .default_size(230.0)
                    .size_range(180.0..=360.0)
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("space3d_graph_details_scroll")
                            .auto_shrink([false, false])
                            .show(ui, |ui| self.details(ui, g, registry, &debug, &vars));
                    });
                self.canvas(ui, g, registry, &debug);
            }
        }

        if graph != before
            && let (Some(e), Some(g)) = (self.target, graph)
            && let Ok(mut script) = world.get::<&mut Script>(e)
        {
            script.graph = g;
            return true;
        }
        false
    }

    fn retarget(&mut self, e: Option<Entity>) {
        if self.target != e {
            self.target = e;
            self.selected.clear();
            self.selected_comment = None;
            self.undo.clear();
            self.redo.clear();
            self.wire = None;
            self.menu = None;
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui, world: &World, graph: Option<&mut Graph>, registry: &NodeRegistry) {
        ui.horizontal(|ui| {
            let scripted = scripted_entities(world);
            let current = self
                .target
                .and_then(|t| scripted.iter().find(|(e, _)| *e == t))
                .map_or("—".to_owned(), |(_, n)| n.clone());
            let mut pick = None;
            egui::ComboBox::from_id_salt("space3d_graph_target")
                .selected_text(current)
                .width(140.0)
                .show_ui(ui, |ui| {
                    for (e, name) in &scripted {
                        if ui.selectable_label(self.target == Some(*e), name).clicked() {
                            pick = Some(*e);
                        }
                    }
                });
            if let Some(e) = pick {
                self.follow_selection = false;
                self.retarget(Some(e));
            }
            ui.checkbox(&mut self.follow_selection, "follow selection");
            if let Some(g) = graph {
                ui.separator();
                if ui
                    .add_enabled(!self.undo.is_empty(), egui::Button::new("Undo"))
                    .clicked()
                {
                    self.undo(g);
                }
                if ui
                    .add_enabled(!self.redo.is_empty(), egui::Button::new("Redo"))
                    .clicked()
                {
                    self.redo(g);
                }
                if ui.button("Add node").clicked() {
                    let at = Pos2::new(80.0, 80.0) - self.view.offset / self.view.zoom;
                    self.menu = Some(AddMenu {
                        canvas_pos: at,
                        screen_pos: ui.next_widget_position(),
                        query: String::new(),
                        from: None,
                        focus: true,
                    });
                }
                if ui.button("Comment").clicked() {
                    let at = Pos2::new(40.0, 40.0) - self.view.offset / self.view.zoom;
                    self.add_comment(g, registry, at);
                }
                if ui.button("Reset view").clicked() {
                    self.view = GraphView::default();
                }
                ui.label(
                    egui::RichText::new(format!("{} nodes · {:.0}%", g.nodes.len(), self.view.zoom * 100.0)).weak(),
                );
                if !self.status.is_empty() {
                    ui.label(egui::RichText::new(&self.status).weak());
                }
            }
        });
    }

    fn details(
        &mut self,
        ui: &mut egui::Ui,
        g: &mut Graph,
        registry: &NodeRegistry,
        debug: &GraphDebug,
        vars: &BTreeMap<String, Value>,
    ) {
        ui.strong(if g.name.is_empty() { "Graph" } else { g.name.as_str() });
        if debug.tick > 0 || debug.steps_last_tick > 0 {
            ui.label(egui::RichText::new(format!("tick {} · {} steps", debug.tick, debug.steps_last_tick)).weak());
        }
        ui.separator();
        if let Some(&id) = self.selected.iter().next()
            && self.selected.len() == 1
            && let Some(node) = g.node_ref(id).cloned()
        {
            match registry.get(&node.kind) {
                Some(def) => {
                    ui.strong(&def.title);
                    ui.label(egui::RichText::new(&def.kind).weak().monospace());
                    if !def.doc.is_empty() {
                        ui.label(&def.doc);
                    }
                    let linked: BTreeSet<&str> = g
                        .links
                        .iter()
                        .filter(|l| l.to.node == id)
                        .map(|l| l.to.pin.as_str())
                        .collect();
                    let mut edits = Vec::new();
                    egui::Grid::new("space3d_graph_inputs").num_columns(2).show(ui, |ui| {
                        for p in &def.inputs {
                            ui.label(&p.name);
                            if linked.contains(p.name.as_str()) {
                                ui.label(egui::RichText::new("(wired)").weak());
                            } else {
                                let mut v = node.inputs.get(&p.name).cloned().unwrap_or_else(|| p.default.clone());
                                if value_editor(ui, &mut v, p.ty) {
                                    edits.push((p.name.clone(), v));
                                }
                            }
                            ui.end_row();
                        }
                    });
                    for (pin, v) in edits {
                        let key = (id, pin.clone());
                        if self.last_edit.as_ref() != Some(&key) {
                            self.push_undo(g);
                            self.last_edit = Some(key);
                        }
                        if let Some(n) = g.node_mut(id) {
                            n.inputs.insert(pin, v);
                        }
                    }
                }
                None => {
                    ui.colored_label(Color32::LIGHT_RED, format!("unknown node `{}`", node.kind));
                }
            }
            if let Some(err) = debug.errors.get(&id) {
                ui.colored_label(Color32::from_rgb(255, 110, 100), err);
            }
            ui.separator();
        } else if let Some(ci) = self.selected_comment
            && ci < g.comments.len()
        {
            ui.strong("Comment");
            let mut text = g.comments[ci].text.clone();
            if ui.text_edit_multiline(&mut text).changed() {
                let key = (NodeId(u32::MAX), format!("comment{ci}"));
                if self.last_edit.as_ref() != Some(&key) {
                    self.push_undo(g);
                    self.last_edit = Some(key);
                }
                g.comments[ci].text = text;
            }
            ui.separator();
        } else {
            ui.label(egui::RichText::new("Select a node to edit its inputs.").weak());
            ui.separator();
        }

        ui.strong("Variables");
        egui::Grid::new("space3d_graph_vars").num_columns(2).show(ui, |ui| {
            let mut names: BTreeSet<&String> = g.variables.iter().map(|v| &v.name).collect();
            names.extend(vars.keys());
            for name in names {
                ui.label(name);
                let live = vars.get(name);
                let start = g.variables.iter().find(|v| &v.name == name).map(|v| &v.value);
                match (live, start) {
                    (Some(l), _) => ui.monospace(short(l)),
                    (None, Some(s)) => ui.label(egui::RichText::new(short(s)).weak()),
                    _ => ui.label(""),
                };
                ui.end_row();
            }
        });
        if !debug.errors.is_empty() {
            ui.separator();
            ui.colored_label(
                Color32::from_rgb(255, 110, 100),
                format!("{} error(s)", debug.errors.len()),
            );
            for (id, e) in &debug.errors {
                let title = g
                    .node_ref(*id)
                    .and_then(|n| registry.get(&n.kind).map(|d| d.title.clone()).or(Some(n.kind.clone())))
                    .unwrap_or_default();
                if ui
                    .link(format!("{title}: {e}"))
                    .on_hover_text("select the node")
                    .clicked()
                {
                    self.selected = BTreeSet::from([*id]);
                }
            }
        }
    }
}

/// Entities with a [`Script`], with display names, in entity order.
fn scripted_entities(world: &World) -> Vec<(Entity, String)> {
    let mut v: Vec<(Entity, String)> = world
        .query::<(Entity, &Script, Option<&Name>)>()
        .iter()
        .map(|(e, s, n)| {
            let name = n.map(|n| n.0.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| {
                if s.graph.name.is_empty() {
                    format!("entity {}", e.id())
                } else {
                    s.graph.name.clone()
                }
            });
            (e, name)
        })
        .collect();
    v.sort_by_key(|(e, _)| e.to_bits());
    v
}

/// Editor for a literal value of a pin of type `ty`. Returns whether it changed.
fn value_editor(ui: &mut egui::Ui, v: &mut Value, ty: PinType) -> bool {
    let ty = if ty == PinType::Any { v.pin_type() } else { ty };
    match ty {
        PinType::Bool => {
            let mut b = v.as_bool();
            let c = ui.checkbox(&mut b, "").changed();
            if c {
                *v = Value::Bool(b);
            }
            c
        }
        PinType::Int => {
            let mut i = v.as_i64();
            let c = ui.add(egui::DragValue::new(&mut i)).changed();
            if c {
                *v = Value::Int(i);
            }
            c
        }
        PinType::Float => {
            let mut x = v.as_f64();
            let c = ui.add(egui::DragValue::new(&mut x).speed(0.01)).changed();
            if c {
                *v = Value::Float(x);
            }
            c
        }
        PinType::Vec3 => {
            let mut a = v.as_vec3().to_array();
            let mut c = false;
            ui.horizontal(|ui| {
                for x in &mut a {
                    c |= ui.add(egui::DragValue::new(x).speed(0.01).max_decimals(2)).changed();
                }
            });
            if c {
                *v = Value::Vec3(a);
            }
            c
        }
        PinType::String => {
            let mut s = v.as_string();
            let c = ui
                .add(egui::TextEdit::singleline(&mut s).desired_width(110.0))
                .changed();
            if c {
                *v = Value::String(s);
            }
            c
        }
        PinType::Entity => {
            let mut is_self = matches!(v, Value::SelfEntity);
            let c = ui.checkbox(&mut is_self, "self").changed();
            if c {
                *v = if is_self { Value::SelfEntity } else { Value::None };
            }
            c
        }
        PinType::Any | PinType::Exec => {
            // Untyped and unset: pick a type.
            let mut changed = false;
            egui::ComboBox::from_id_salt(ui.next_auto_id())
                .selected_text("none")
                .width(70.0)
                .show_ui(ui, |ui| {
                    for (label, val) in [
                        ("int", Value::Int(0)),
                        ("float", Value::Float(0.0)),
                        ("bool", Value::Bool(false)),
                        ("text", Value::String(String::new())),
                        ("vec3", Value::Vec3([0.0; 3])),
                    ] {
                        if ui.selectable_label(false, label).clicked() {
                            *v = val;
                            changed = true;
                        }
                    }
                });
            changed
        }
    }
}

/// Adds the [`GraphEditor`] to the editor as a dock tab (an [`crate::EditorPanel`], id
/// [`GraphEditor::PANEL_ID`], bottom dock; Window menu or F6). It edits the script of the
/// selected entity (or the first entity with one).
#[derive(Clone, Copy, Debug, Default)]
pub struct GraphEditorPlugin;

impl space3d_core::Plugin for GraphEditorPlugin {
    fn build(&self, app: &mut space3d_core::App) {
        use crate::EditorAppExt;
        if !app.resources.contains::<NodeRegistry>() {
            app.insert_resource(NodeRegistry::with_builtins());
        }
        app.add_editor_panel(GraphEditor::default());
    }
}

impl crate::EditorPanel for GraphEditor {
    fn id(&self) -> &str {
        Self::PANEL_ID
    }

    fn title(&self) -> String {
        GraphEditor::title(self)
    }

    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut crate::PanelCtx) {
        if self.edit(ui, cx.world, cx.resources, cx.selection.primary()) {
            cx.history.touch();
        }
    }

    fn shortcut(&self) -> Option<egui::KeyboardShortcut> {
        Some(egui::KeyboardShortcut::new(Modifiers::NONE, Key::F6))
    }
}
