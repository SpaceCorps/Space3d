//! Graph editor panel: edits the visual script ([`space3d_graph::Script`]) of an entity.
//!
//! A canvas with pan (drag the background, middle mouse) and zoom (scroll wheel), an add-node
//! search menu (right-click, Space, or drop a wire on empty space), wires dragged between pins
//! with type checking, comment boxes that move the nodes inside them, undo/redo, and live
//! debugging while the game runs: the nodes that just ran glow, pins show their last value and
//! errors are shown on the node. A details strip edits the selected node's literal inputs and
//! lists the script's variables.

use egui::epaint::CubicBezierShape;
use egui::{
    Align2, Color32, CornerRadius, FontId, Id, Key, Modifiers, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Vec2,
};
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
    /// Show the window (Window menu, F6).
    pub open: bool,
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
            open: false,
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

/// Pin of a node as laid out: name, type, direction and row.
#[derive(Clone, Debug)]
struct PinSlot {
    name: String,
    ty: PinType,
    input: bool,
    row: usize,
}

fn slots(def: &NodeDef) -> Vec<PinSlot> {
    let mut v = Vec::new();
    let mut row = 0;
    for p in &def.exec_in {
        v.push(PinSlot {
            name: p.clone(),
            ty: PinType::Exec,
            input: true,
            row,
        });
        row += 1;
    }
    for p in &def.inputs {
        v.push(PinSlot {
            name: p.name.clone(),
            ty: p.ty,
            input: true,
            row,
        });
        row += 1;
    }
    let mut row = 0;
    for p in &def.exec_out {
        v.push(PinSlot {
            name: p.clone(),
            ty: PinType::Exec,
            input: false,
            row,
        });
        row += 1;
    }
    for p in &def.outputs {
        v.push(PinSlot {
            name: p.name.clone(),
            ty: p.ty,
            input: false,
            row,
        });
        row += 1;
    }
    v
}

fn node_size(def: Option<&NodeDef>) -> Vec2 {
    let rows = def.map_or(1, |d| {
        (d.exec_in.len() + d.inputs.len())
            .max(d.exec_out.len() + d.outputs.len())
            .max(1)
    });
    Vec2::new(NODE_W, HEADER_H + rows as f32 * ROW_H + 6.0)
}

fn pin_offset(slot: &PinSlot) -> Vec2 {
    let y = HEADER_H + 3.0 + slot.row as f32 * ROW_H + ROW_H * 0.5;
    Vec2::new(if slot.input { 0.0 } else { NODE_W }, y)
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

fn header_color(category: &str) -> Color32 {
    match category {
        "Events" => Color32::from_rgb(140, 40, 40),
        "Flow" => Color32::from_rgb(78, 78, 90),
        "Math" => Color32::from_rgb(45, 105, 60),
        "Logic" => Color32::from_rgb(115, 75, 35),
        "Variables" => Color32::from_rgb(95, 60, 130),
        "Transform" => Color32::from_rgb(40, 80, 140),
        "Entity" => Color32::from_rgb(30, 105, 115),
        "Audio" | "Utility" | "Input" | "Time" => Color32::from_rgb(85, 85, 55),
        _ => Color32::from_rgb(150, 90, 30),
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

struct Frame<'a> {
    origin: Pos2,
    view: GraphView,
    registry: &'a NodeRegistry,
}

impl Frame<'_> {
    fn to_screen(&self, p: Pos2) -> Pos2 {
        self.origin + self.view.offset + p.to_vec2() * self.view.zoom
    }
    fn to_canvas(&self, s: Pos2) -> Pos2 {
        ((s - self.origin - self.view.offset) / self.view.zoom).to_pos2()
    }
    fn node_rect(&self, n: &space3d_graph::Node) -> Rect {
        let def = self.registry.get(&n.kind).map(|d| &**d);
        Rect::from_min_size(self.to_screen(Pos2::from(n.pos)), node_size(def) * self.view.zoom)
    }
    fn pin_screen(&self, graph: &Graph, pin: &PinRef, input: bool) -> Option<(Pos2, PinType)> {
        let n = graph.node_ref(pin.node)?;
        let def = self.registry.get(&n.kind)?;
        let slot = slots(def).into_iter().find(|s| s.name == pin.pin && s.input == input)?;
        Some((self.to_screen(Pos2::from(n.pos) + pin_offset(&slot)), slot.ty))
    }
}

fn wire(painter: &egui::Painter, a: Pos2, b: Pos2, color: Color32, width: f32) {
    let dx = ((b.x - a.x).abs() * 0.5).max(30.0);
    let shape = CubicBezierShape::from_points_stroke(
        [a, a + Vec2::new(dx, 0.0), b - Vec2::new(dx, 0.0), b],
        false,
        Color32::TRANSPARENT,
        Stroke::new(width, color),
    );
    painter.add(shape);
}

fn pin_shape(painter: &egui::Painter, at: Pos2, ty: PinType, connected: bool, r: f32, dim: bool) {
    let mut c = pin_color(ty);
    if dim {
        c = c.gamma_multiply(0.25);
    }
    if ty == PinType::Exec {
        let pts = vec![
            at + Vec2::new(-r, -r),
            at + Vec2::new(r * 0.4, -r),
            at + Vec2::new(r * 1.2, 0.0),
            at + Vec2::new(r * 0.4, r),
            at + Vec2::new(-r, r),
        ];
        let fill = if connected { c } else { Color32::TRANSPARENT };
        painter.add(Shape::convex_polygon(pts, fill, Stroke::new(1.5, c)));
    } else if connected {
        painter.circle_filled(at, r, c);
    } else {
        painter.circle_stroke(at, r, Stroke::new(1.5, c));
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
            open: true,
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
        let Some(registry) = resources.get::<NodeRegistry>() else {
            ui.label("Add space3d_graph::GraphPlugin to use visual scripts.");
            return;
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
        }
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

    fn canvas(&mut self, ui: &mut egui::Ui, g: &mut Graph, registry: &NodeRegistry, debug: &GraphDebug) {
        let rect = ui.available_rect_before_wrap();
        let bg = ui.allocate_rect(rect, Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        let id_base = ui.id().with("space3d_graph_canvas");
        painter.rect_filled(rect, CornerRadius::ZERO, Color32::from_rgb(24, 26, 30));

        // Zoom about the pointer; pan with the background or the middle button.
        let pointer = ui.input(|i| i.pointer.hover_pos());
        if bg.hovered()
            && let Some(p) = pointer
        {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            let pinch = ui.input(|i| i.zoom_delta());
            let factor = pinch * (scroll * 0.002).exp();
            if (factor - 1.0).abs() > 1e-4 {
                let before = self.frame(rect.min, registry).to_canvas(p);
                self.view.zoom = (self.view.zoom * factor).clamp(0.3, 2.5);
                let after = self.frame(rect.min, registry).to_screen(before);
                self.view.offset += p - after;
            }
        }
        if bg.dragged() && self.wire.is_none() {
            self.view.offset += bg.drag_delta();
        }
        if bg.clicked() {
            self.selected.clear();
            self.selected_comment = None;
            self.menu = None;
        }
        if bg.secondary_clicked()
            && let Some(p) = pointer
        {
            self.open_menu(rect.min, registry, p, None);
        }

        // Grid.
        let f = self.frame(rect.min, registry);
        let step = 32.0 * self.view.zoom;
        if step > 6.0 {
            let grid = Color32::from_rgb(34, 37, 43);
            let start = rect.min + Vec2::new(self.view.offset.x.rem_euclid(step), self.view.offset.y.rem_euclid(step));
            let mut x = start.x;
            while x < rect.max.x {
                painter.line_segment(
                    [Pos2::new(x, rect.min.y), Pos2::new(x, rect.max.y)],
                    Stroke::new(1.0, grid),
                );
                x += step;
            }
            let mut y = start.y;
            while y < rect.max.y {
                painter.line_segment(
                    [Pos2::new(rect.min.x, y), Pos2::new(rect.max.x, y)],
                    Stroke::new(1.0, grid),
                );
                y += step;
            }
        }
        let z = self.view.zoom;
        let font = |s: f32| FontId::proportional(s * z);

        // Comments (groups): drag the header to move the box and the nodes inside it.
        let mut comment_move: Option<(usize, Vec2)> = None;
        let mut comment_resize: Option<(usize, Vec2)> = None;
        for (ci, c) in g.comments.iter().enumerate() {
            let r = Rect::from_min_size(f.to_screen(Pos2::from(c.pos)), Vec2::from(c.size) * z);
            let [cr, cg, cb] = c.color;
            let col = Color32::from_rgb(cr, cg, cb);
            painter.rect_filled(r, CornerRadius::same(4), col.gamma_multiply(0.25));
            let head = Rect::from_min_size(r.min, Vec2::new(r.width(), 24.0 * z));
            painter.rect_filled(head, CornerRadius::same(4), col.gamma_multiply(0.7));
            if self.selected_comment == Some(ci) {
                painter.rect_stroke(
                    r,
                    CornerRadius::same(4),
                    Stroke::new(1.5, Color32::from_rgb(255, 210, 80)),
                    StrokeKind::Outside,
                );
            }
            painter.text(
                head.left_center() + Vec2::new(6.0 * z, 0.0),
                Align2::LEFT_CENTER,
                &c.text,
                font(14.0),
                Color32::WHITE,
            );
            let resp = ui.interact(head, id_base.with(("comment", ci)), Sense::click_and_drag());
            if resp.clicked() || resp.drag_started() {
                self.selected.clear();
                self.selected_comment = Some(ci);
            }
            if resp.drag_started() {
                comment_move = Some((ci, Vec2::ZERO));
            }
            if resp.dragged() {
                comment_move = Some((ci, resp.drag_delta() / z));
            }
            let grip = Rect::from_center_size(r.max - Vec2::splat(6.0), Vec2::splat(12.0));
            let gr = ui.interact(grip, id_base.with(("comment_grip", ci)), Sense::drag());
            painter.line_segment([grip.left_bottom(), grip.right_top()], Stroke::new(1.0, Color32::GRAY));
            if gr.drag_started() {
                comment_resize = Some((ci, Vec2::ZERO));
            }
            if gr.dragged() {
                comment_resize = Some((ci, gr.drag_delta() / z));
            }
        }
        if let Some((ci, d)) = comment_move {
            if d == Vec2::ZERO {
                self.push_undo(g);
            } else {
                let c = &g.comments[ci];
                let area = Rect::from_min_size(Pos2::from(c.pos), Vec2::from(c.size));
                for n in &mut g.nodes {
                    if area.contains(Pos2::from(n.pos)) {
                        n.pos = (Pos2::from(n.pos) + d).into();
                    }
                }
                let c = &mut g.comments[ci];
                c.pos = (Pos2::from(c.pos) + d).into();
            }
        }
        if let Some((ci, d)) = comment_resize {
            if d == Vec2::ZERO {
                self.push_undo(g);
            } else {
                let c = &mut g.comments[ci];
                c.size = (Vec2::from(c.size) + d).max(Vec2::new(80.0, 40.0)).into();
            }
        }

        // Links.
        let f = self.frame(rect.min, registry);
        for l in &g.links {
            let (Some((a, ty)), Some((b, _))) = (f.pin_screen(g, &l.from, false), f.pin_screen(g, &l.to, true)) else {
                continue;
            };
            let hot = debug
                .last_run
                .get(&l.to.node)
                .is_some_and(|t| *t == debug.tick && debug.tick > 0);
            let width = if ty == PinType::Exec { 2.5 } else { 2.0 } * z.max(0.5);
            let mut color = pin_color(ty);
            if ty == PinType::Exec && !hot {
                color = color.gamma_multiply(0.6);
            }
            wire(&painter, a, b, color, if hot { width + 1.0 } else { width });
        }

        // Nodes.
        let connected: BTreeSet<(NodeId, &str, bool)> = g
            .links
            .iter()
            .flat_map(|l| {
                [
                    (l.from.node, l.from.pin.as_str(), false),
                    (l.to.node, l.to.pin.as_str(), true),
                ]
            })
            .collect();
        let mut node_drag: Option<(NodeId, Vec2, bool)> = None;
        let mut pin_hit: Vec<(PinRef, bool, PinType, Pos2)> = Vec::new();
        let mut wire_start: Option<WireDrag> = None;
        let mut disconnect: Option<(PinRef, bool)> = None;
        let shift = ui.input(|i| i.modifiers.shift);
        for n in &g.nodes {
            let def = registry.get(&n.kind).cloned();
            let r = f.node_rect(n);
            if !r.intersects(rect) {
                // Off screen: still register its pins for wire drops? No: only visible pins.
                continue;
            }
            let selected = self.selected.contains(&n.id);
            let err = debug.errors.get(&n.id);
            let glow = debug
                .last_run
                .get(&n.id)
                .filter(|_| debug.tick > 0)
                .map(|t| 1.0 - (debug.tick.saturating_sub(*t)) as f32 / GLOW_TICKS as f32)
                .filter(|a| *a > 0.0);
            if let Some(a) = glow {
                painter.rect_filled(
                    r.expand(4.0 * z),
                    CornerRadius::same(8),
                    Color32::from_rgb(90, 255, 140).gamma_multiply(0.35 * a),
                );
            }
            painter.rect_filled(
                r,
                CornerRadius::same(5),
                Color32::from_rgba_unmultiplied(38, 40, 46, 240),
            );
            let head = Rect::from_min_size(r.min, Vec2::new(r.width(), HEADER_H * z));
            let hc = def.as_ref().map_or(Color32::DARK_GRAY, |d| header_color(&d.category));
            painter.rect_filled(
                head,
                CornerRadius {
                    nw: 5,
                    ne: 5,
                    sw: 0,
                    se: 0,
                },
                hc,
            );
            let title = def.as_ref().map_or(n.kind.clone(), |d| d.title.clone());
            painter.text(
                head.left_center() + Vec2::new(8.0 * z, 0.0),
                Align2::LEFT_CENTER,
                title,
                font(13.0),
                Color32::WHITE,
            );
            let border = if err.is_some() {
                Stroke::new(2.0, Color32::from_rgb(255, 80, 70))
            } else if selected {
                Stroke::new(2.0, Color32::from_rgb(255, 210, 80))
            } else if glow.is_some() {
                Stroke::new(
                    2.0,
                    Color32::from_rgb(90, 255, 140).gamma_multiply(glow.unwrap_or(0.0).max(0.3)),
                )
            } else {
                Stroke::new(1.0, Color32::from_rgb(70, 74, 84))
            };
            painter.rect_stroke(r, CornerRadius::same(5), border, StrokeKind::Outside);

            let resp = ui.interact(r, id_base.with(("node", n.id)), Sense::click_and_drag());
            if resp.clicked() || resp.drag_started() {
                self.selected_comment = None;
                if shift {
                    if !self.selected.insert(n.id) && resp.clicked() {
                        self.selected.remove(&n.id);
                    }
                } else if !selected || resp.clicked() {
                    self.selected = BTreeSet::from([n.id]);
                }
            }
            if resp.drag_started() {
                node_drag = Some((n.id, Vec2::ZERO, true));
            } else if resp.dragged() {
                node_drag = Some((n.id, resp.drag_delta() / z, false));
            }
            if let Some(d) = &def {
                resp.on_hover_text(if d.doc.is_empty() {
                    d.kind.clone()
                } else {
                    format!("{}\n{}", d.doc, d.kind)
                });
            }

            let Some(def) = def else {
                if let Some(e) = err {
                    paint_error(&painter, r, e, z);
                }
                continue;
            };
            for s in slots(&def) {
                let at = f.to_screen(Pos2::from(n.pos) + pin_offset(&s));
                let is_conn = connected.contains(&(n.id, s.name.as_str(), s.input));
                // While a wire is dragged, pins it cannot attach to are dimmed.
                let dim = self.wire.as_ref().is_some_and(|w| {
                    if w.output != s.input {
                        true
                    } else if w.output {
                        !compatible(w.ty, s.ty)
                    } else {
                        !compatible(s.ty, w.ty)
                    }
                });
                pin_shape(&painter, at, s.ty, is_conn, PIN_R * z, dim);
                if z >= 0.45 {
                    let (anchor, dx) = if s.input {
                        (Align2::LEFT_CENTER, 10.0)
                    } else {
                        (Align2::RIGHT_CENTER, -10.0)
                    };
                    let label = if s.ty == PinType::Exec && (s.name == "in" || s.name == "then") {
                        String::new()
                    } else {
                        s.name.clone()
                    };
                    let lr = painter.text(
                        at + Vec2::new(dx * z, 0.0),
                        anchor,
                        &label,
                        font(11.5),
                        Color32::from_gray(210),
                    );
                    // Value: literal of an unconnected input, or the live value seen on the pin.
                    let live = debug.pin_values.get(&(n.id, s.name.clone()));
                    let literal = (s.input && !is_conn && s.ty != PinType::Exec)
                        .then(|| {
                            n.inputs
                                .get(&s.name)
                                .cloned()
                                .or_else(|| def.inputs.iter().find(|p| p.name == s.name).map(|p| p.default.clone()))
                        })
                        .flatten();
                    let (text, color) = match (live, literal) {
                        (Some(v), _) if debug.tick > 0 => (short(v), Color32::from_rgb(120, 230, 255)),
                        (_, Some(v)) => (short(&v), Color32::from_gray(140)),
                        _ => (String::new(), Color32::GRAY),
                    };
                    // Each side keeps to its half of the node, so input and output values of
                    // one row never overlap.
                    let room = if s.input {
                        r.center().x - (lr.max.x + 6.0 * z)
                    } else {
                        (lr.min.x - 6.0 * z) - r.center().x
                    };
                    let fit = (room / (6.4 * z)).floor().max(0.0) as usize;
                    let text = if text.chars().count() > fit {
                        if fit < 2 {
                            String::new()
                        } else {
                            format!("{}…", text.chars().take(fit - 1).collect::<String>())
                        }
                    } else {
                        text
                    };
                    if !text.is_empty() {
                        let (pos, align) = if s.input {
                            (Pos2::new(lr.max.x + 6.0 * z, at.y), Align2::LEFT_CENTER)
                        } else {
                            (Pos2::new(lr.min.x - 6.0 * z, at.y), Align2::RIGHT_CENTER)
                        };
                        painter.text(pos, align, text, FontId::monospace(10.5 * z), color);
                    }
                }
                let hit = Rect::from_center_size(at, Vec2::splat((PIN_R * 2.0 + 6.0) * z));
                let pr = ui.interact(
                    hit,
                    id_base.with(("pin", n.id, &s.name, s.input)),
                    Sense::click_and_drag(),
                );
                let pin = PinRef::new(n.id, &s.name);
                if pr.drag_started() {
                    wire_start = Some(WireDrag {
                        pin: pin.clone(),
                        output: !s.input,
                        ty: s.ty,
                    });
                }
                if pr.secondary_clicked() || (pr.clicked() && ui.input(|i| i.modifiers.alt)) {
                    disconnect = Some((pin.clone(), s.input));
                }
                pin_hit.push((pin, s.input, s.ty, at));
            }
            if let Some(e) = err {
                paint_error(&painter, r, e, z);
            }
        }

        if let Some((id, d, start)) = node_drag {
            if start {
                self.push_undo(g);
            } else {
                let moving: BTreeSet<NodeId> = if self.selected.contains(&id) {
                    self.selected.clone()
                } else {
                    BTreeSet::from([id])
                };
                for n in g.nodes.iter_mut().filter(|n| moving.contains(&n.id)) {
                    n.pos = (Pos2::from(n.pos) + d).into();
                }
            }
        }
        if let Some((pin, input)) = disconnect {
            self.push_undo(g);
            g.links.retain(|l| if input { l.to != pin } else { l.from != pin });
            self.status = "disconnected".into();
        }
        if let Some(w) = wire_start {
            self.wire = Some(w);
        }

        // Wire being dragged.
        if let Some(w) = self.wire.clone() {
            if let (Some(p), Some((a, _))) = (pointer, f.pin_screen(g, &w.pin, !w.output)) {
                let (s, e) = if w.output { (a, p) } else { (p, a) };
                wire(&painter, s, e, pin_color(w.ty), 2.0 * z.max(0.5));
            }
            if ui.input(|i| i.pointer.any_released()) {
                self.wire = None;
                let target = pointer.and_then(|p| {
                    pin_hit
                        .iter()
                        .filter(|(_, input, _, at)| *input == w.output && at.distance(p) < (PIN_R + 8.0) * z)
                        .min_by(|a, b| a.3.distance(p).total_cmp(&b.3.distance(p)))
                        .cloned()
                });
                match (target, pointer) {
                    (Some((pin, _, _, _)), _) => {
                        let (from, to) = if w.output {
                            (w.pin.clone(), pin)
                        } else {
                            (pin, w.pin.clone())
                        };
                        self.connect(g, registry, from, to);
                    }
                    (None, Some(p)) if rect.contains(p) => self.open_menu(rect.min, registry, p, Some(w)),
                    _ => {}
                }
            }
        }

        // Keyboard, while the pointer is over the canvas.
        if bg.contains_pointer() && !ui.ctx().egui_wants_keyboard_input() && self.menu.is_none() {
            let (del, undo, redo, space) = ui.input_mut(|i| {
                (
                    i.consume_key(Modifiers::NONE, Key::Delete) || i.consume_key(Modifiers::NONE, Key::Backspace),
                    i.consume_key(Modifiers::COMMAND, Key::Z),
                    i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
                        || i.consume_key(Modifiers::COMMAND, Key::Y),
                    i.consume_key(Modifiers::NONE, Key::Space),
                )
            });
            if del {
                self.delete_selected(g);
            }
            if redo {
                self.redo(g);
            } else if undo {
                self.undo(g);
            }
            if space && let Some(p) = pointer {
                self.open_menu(rect.min, registry, p, None);
            }
        }

        self.add_menu(ui, g, registry);
    }

    fn frame<'a>(&self, origin: Pos2, registry: &'a NodeRegistry) -> Frame<'a> {
        Frame {
            origin,
            view: self.view,
            registry,
        }
    }

    fn open_menu(&mut self, origin: Pos2, registry: &NodeRegistry, screen: Pos2, from: Option<WireDrag>) {
        let canvas_pos = self.frame(origin, registry).to_canvas(screen);
        self.menu = Some(AddMenu {
            canvas_pos,
            screen_pos: screen,
            query: String::new(),
            from,
            focus: true,
        });
    }

    /// Node kinds matching `query` (title, category or key) that can connect to `from`.
    fn matches(registry: &NodeRegistry, query: &str, from: Option<&WireDrag>) -> Vec<Arc<NodeDef>> {
        let q = query.to_lowercase();
        let mut v: Vec<Arc<NodeDef>> = registry
            .iter()
            .filter(|d| {
                q.is_empty()
                    || d.title.to_lowercase().contains(&q)
                    || d.category.to_lowercase().contains(&q)
                    || d.kind.to_lowercase().contains(&q)
            })
            .filter(|d| from.is_none_or(|w| first_compatible(d, w).is_some()))
            .cloned()
            .collect();
        v.sort_by(|a, b| (a.category.as_str(), a.title.as_str()).cmp(&(b.category.as_str(), b.title.as_str())));
        v
    }

    fn add_menu(&mut self, ui: &mut egui::Ui, g: &mut Graph, registry: &NodeRegistry) {
        let Some(mut menu) = self.menu.take() else { return };
        let mut pick: Option<Arc<NodeDef>> = None;
        let mut close = false;
        let area = egui::Area::new(ui.id().with("space3d_graph_add_menu"))
            .fixed_pos(menu.screen_pos)
            .order(egui::Order::Foreground)
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_width(220.0);
                    let te = ui.add(egui::TextEdit::singleline(&mut menu.query).hint_text("search nodes…"));
                    if menu.focus {
                        te.request_focus();
                        menu.focus = false;
                    }
                    let found = Self::matches(registry, &menu.query, menu.from.as_ref());
                    if ui.input(|i| i.key_pressed(Key::Enter)) {
                        pick = found.first().cloned();
                    }
                    if ui.input(|i| i.key_pressed(Key::Escape)) {
                        close = true;
                    }
                    egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                        let mut last_cat = "";
                        for d in &found {
                            if d.category != last_cat {
                                ui.label(egui::RichText::new(&d.category).small().weak());
                                last_cat = &d.category;
                            }
                            if ui.selectable_label(false, &d.title).on_hover_text(&d.doc).clicked() {
                                pick = Some(d.clone());
                            }
                        }
                        if found.is_empty() {
                            ui.label(egui::RichText::new("no matching node").weak());
                        }
                    });
                });
            });
        let clicked_outside = ui.input(|i| i.pointer.any_pressed())
            && !area.response.contains_pointer()
            && !area
                .response
                .rect
                .contains(ui.input(|i| i.pointer.press_origin()).unwrap_or(Pos2::ZERO));
        if let Some(def) = pick {
            let id = self.add_node(g, &def.kind, menu.canvas_pos);
            if let Some(w) = &menu.from
                && let Some(pin) = first_compatible(&def, w)
            {
                let other = PinRef::new(id, pin);
                let (from, to) = if w.output {
                    (w.pin.clone(), other)
                } else {
                    (other, w.pin.clone())
                };
                // One undo step for "add + connect".
                let saved = self.undo.pop();
                self.connect(g, registry, from, to);
                if let Some(s) = saved {
                    self.undo.pop();
                    self.undo.push(s);
                }
            }
            self.status = format!("added {}", def.title);
        } else if !close && !clicked_outside {
            self.menu = Some(menu);
        }
    }
}

/// The error box under a node.
fn paint_error(painter: &egui::Painter, node: Rect, e: &str, z: f32) {
    let at = node.left_bottom() + Vec2::new(0.0, 6.0 * z);
    let galley = painter.layout_no_wrap(
        e.to_owned(),
        FontId::proportional(11.0 * z),
        Color32::from_rgb(255, 160, 150),
    );
    let bg = Rect::from_min_size(at, galley.size()).expand(3.0);
    painter.rect_filled(
        bg,
        CornerRadius::same(3),
        Color32::from_rgba_unmultiplied(80, 10, 10, 220),
    );
    painter.galley(at, galley, Color32::from_rgb(255, 160, 150));
}

/// Pin of `def` a wire `w` can attach to.
fn first_compatible(def: &NodeDef, w: &WireDrag) -> Option<String> {
    slots(def)
        .into_iter()
        .find(|s| {
            s.input == w.output
                && if w.output {
                    compatible(w.ty, s.ty)
                } else {
                    compatible(s.ty, w.ty)
                }
        })
        .map(|s| s.name)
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

/// Adds the [`GraphEditor`] window to the editor (Window → Graph editor, F6). It edits the
/// script of the selected entity (or the first entity with one) inside the editor's viewport.
///
/// Temporary host: once the editor's panel API (`EditorPanel` / `add_editor_panel`, editor lane)
/// is on main, this becomes an `EditorPanel` (id [`GraphEditor::PANEL_ID`], default area
/// Bottom) whose `ui` calls [`GraphEditor::ui`] with `PanelCtx`'s world, resources and primary
/// selection, and this window goes away. No docking of its own.
#[derive(Clone, Copy, Debug, Default)]
pub struct GraphEditorPlugin {
    /// Open at startup.
    pub open: bool,
}

impl space3d_core::Plugin for GraphEditorPlugin {
    fn build(&self, app: &mut space3d_core::App) {
        if !app.resources.contains::<NodeRegistry>() {
            app.insert_resource(NodeRegistry::with_builtins());
        }
        app.insert_resource(GraphEditor {
            open: self.open,
            ..Default::default()
        });
        // Before the editor's own UI (order 0), so the canvas gets Delete / Ctrl+Z first.
        app.add_system_ordered(
            space3d_core::Stage::Update,
            -1,
            "editor::graph_editor",
            graph_editor_system,
        );
    }
}

/// `Stage::Update`: the graph editor window.
pub fn graph_editor_system(sys: &mut space3d_core::SystemCtx) {
    let Some(ctx) = space3d_ui::EguiContext::active_context(sys) else {
        return;
    };
    let Some(mut ed) = sys.resources.remove::<GraphEditor>() else {
        return;
    };
    if !ctx.egui_wants_keyboard_input() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F6)) {
        ed.open = !ed.open;
    }
    let visible = sys.resources.get::<crate::EditorState>().is_none_or(|s| s.visible);
    if ed.open && visible {
        let area = sys
            .resources
            .get::<space3d_ui::ToolDockArea>()
            .map_or(ctx.content_rect(), |a| a.0);
        let selected = sys.resources.get::<crate::EditorState>().and_then(|s| s.selected);
        let mut open = ed.open;
        let default = Rect::from_min_size(
            area.min + Vec2::new(8.0, area.height() * 0.38),
            Vec2::new((area.width() - 16.0).max(300.0), (area.height() * 0.6).max(240.0)),
        );
        egui::Window::new("Graph editor")
            .id(Id::new("space3d_graph_editor"))
            .open(&mut open)
            .default_rect(default)
            .constrain_to(area)
            .min_size(Vec2::new(360.0, 220.0))
            .show(&ctx, |ui| {
                ed.ui(ui, sys.world, sys.resources, selected);
            });
        ed.open = open;
    }
    sys.resources.insert(ed);
}
