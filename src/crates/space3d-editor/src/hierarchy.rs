//! Scene hierarchy panel: `Name` / `Parent` tree with multi-selection (Ctrl-click toggles,
//! Shift-click selects a range), in-place rename (F2 / double-click), drag-and-drop reparenting
//! and context menus.

use crate::asset_browser::AssetDrag;
use crate::components::{EditorInternal, display_name};
use crate::panels::Selection;
use crate::scene_ops::{AddKind, subtree};
use space3d_core::Parent;
use space3d_core::hecs::{Entity, World};
use space3d_level_assets::ModelPart;
use std::collections::HashMap;

/// What the user did in the hierarchy.
#[derive(Clone, Debug, PartialEq)]
pub enum HierarchyAction {
    /// Select only this entity.
    Select(Entity),
    /// Add or remove an entity from the selection (Ctrl-click).
    ToggleSelect(Entity),
    /// Select these entities (Shift-click range; the last is the primary).
    SelectMany(Vec<Entity>),
    /// Rename (empty: remove the name).
    Rename(Entity, String),
    /// Change the parent (`None` = make root). Applies to the whole selection when `child` is
    /// selected.
    Reparent {
        /// Entity to move.
        child: Entity,
        /// New parent.
        parent: Option<Entity>,
    },
    /// Delete (with descendants; the whole selection when `Entity` is selected).
    Delete(Entity),
    /// Duplicate (with descendants; the whole selection when `Entity` is selected).
    Duplicate(Entity),
    /// Add a new entity, optionally as a child.
    Add(AddKind, Option<Entity>),
    /// Save the entity (with children) as a prefab file and make it an instance.
    CreatePrefab(Entity),
    /// An asset was dropped on an entity (`Some`: child / material target) or on the list.
    DropAsset(AssetDrag, Option<Entity>),
}

struct Tree {
    names: HashMap<Entity, String>,
    children: HashMap<Entity, Vec<Entity>>,
    roots: Vec<Entity>,
}

fn build_tree(world: &World) -> Tree {
    let mut entities: Vec<Entity> = world
        .iter()
        .map(|e| e.entity())
        .filter(|&e| is_listed(world, e))
        .collect();
    entities.sort_unstable_by_key(|e| (e.id(), e.to_bits()));
    let names = entities
        .iter()
        .map(|&e| (e, display_name(world, e)))
        .collect::<HashMap<_, _>>();
    let mut children: HashMap<Entity, Vec<Entity>> = HashMap::new();
    let mut roots = Vec::new();
    for &e in &entities {
        match world.get::<&Parent>(e).map(|p| p.0) {
            Ok(p) if names.contains_key(&p) && p != e => children.entry(p).or_default().push(e),
            _ => roots.push(e),
        }
    }
    Tree { names, children, roots }
}

impl Tree {
    /// Entities in drawing order (depth first), for Shift-click ranges.
    fn order(&self) -> Vec<Entity> {
        fn walk(t: &Tree, e: Entity, out: &mut Vec<Entity>) {
            out.push(e);
            for &k in t.children.get(&e).map(Vec::as_slice).unwrap_or(&[]) {
                walk(t, k, out);
            }
        }
        let mut out = Vec::new();
        for &r in &self.roots {
            walk(self, r, &mut out);
        }
        out
    }
}

/// The entities from `anchor` to `to` (inclusive) in drawing order, ending with `to`.
pub(crate) fn range_selection(world: &World, anchor: Option<Entity>, to: Entity) -> Vec<Entity> {
    let order = build_tree(world).order();
    let (Some(a), Some(b)) = (
        anchor.and_then(|a| order.iter().position(|&e| e == a)),
        order.iter().position(|&e| e == to),
    ) else {
        return vec![to];
    };
    if a <= b {
        order[a..=b].to_vec()
    } else {
        order[b..=a].iter().rev().copied().collect()
    }
}

/// Whether the hierarchy shows `e`: nothing of the editor's own, nor what draws a model from a file.
fn is_listed(world: &World, e: Entity) -> bool {
    !world.satisfies::<&EditorInternal>(e) && !world.satisfies::<&ModelPart>(e)
}

/// Entities the hierarchy lists.
pub(crate) fn entity_count(world: &World) -> usize {
    world.iter().filter(|e| is_listed(world, e.entity())).count()
}

/// Whether moving `child` under `parent` keeps the hierarchy acyclic.
pub fn can_reparent(world: &World, child: Entity, parent: Option<Entity>) -> bool {
    match parent {
        None => true,
        Some(p) => p != child && !subtree(world, child).contains(&p),
    }
}

/// In-place rename state of the hierarchy.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RenameState {
    /// Entity being renamed and the edited text.
    pub editing: Option<(Entity, String)>,
    focus: bool,
}

impl RenameState {
    /// Start renaming `e` (F2, double-click).
    pub fn start(&mut self, world: &World, e: Entity) {
        let name = world
            .get::<&space3d_core::Name>(e)
            .map(|n| n.0.clone())
            .unwrap_or_default();
        self.editing = Some((e, name));
        self.focus = true;
    }
}

struct Draw<'a> {
    world: &'a World,
    selection: &'a Selection,
    rename: &'a mut RenameState,
    actions: Vec<HierarchyAction>,
}

/// Draw the hierarchy; returns the requested actions.
pub fn hierarchy_ui(
    ui: &mut egui::Ui,
    world: &World,
    selection: &Selection,
    filter: &mut String,
    rename: &mut RenameState,
) -> Vec<HierarchyAction> {
    let mut d = Draw {
        world,
        selection,
        rename,
        actions: Vec::new(),
    };
    ui.horizontal(|ui| {
        // "+" at the right end, the search field fills the rest of the row.
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.menu_button("+", |ui| {
                for kind in AddKind::ALL {
                    if ui.button(kind.label()).clicked() {
                        d.actions.push(HierarchyAction::Add(kind, None));
                        ui.close();
                    }
                }
            });
            ui.add(
                egui::TextEdit::singleline(filter)
                    .hint_text("search")
                    .desired_width(ui.available_width()),
            );
        });
    });
    let tree = build_tree(world);
    let drop_height = ui.spacing().interact_size.y;
    egui::ScrollArea::vertical()
        .id_salt("space3d_hierarchy")
        .auto_shrink([false, false])
        .max_height(ui.available_height() - drop_height - ui.spacing().item_spacing.y)
        .show(ui, |ui| {
            let filter = filter.to_lowercase();
            if filter.is_empty() {
                for &r in &tree.roots {
                    node(ui, &tree, r, &mut d);
                }
            } else {
                let mut matches: Vec<(&Entity, &String)> = tree
                    .names
                    .iter()
                    .filter(|(_, n)| n.to_lowercase().contains(&filter))
                    .collect();
                matches.sort_by_key(|(e, _)| (e.id(), e.to_bits()));
                for (&e, name) in matches {
                    entity_label(ui, e, name, &mut d);
                }
            }
        });
    // Drop zone: make root.
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), drop_height), egui::Sense::hover());
    let hovering = response.dnd_hover_payload::<Entity>().is_some();
    ui.painter().rect_stroke(
        rect,
        2.0,
        egui::Stroke::new(
            1.0,
            if hovering {
                egui::Color32::LIGHT_BLUE
            } else {
                egui::Color32::from_gray(70)
            },
        ),
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "drop here to unparent",
        egui::TextStyle::Small.resolve(ui.style()),
        ui.visuals().text_color(),
    );
    if let Some(child) = response.dnd_release_payload::<Entity>() {
        d.actions.push(HierarchyAction::Reparent {
            child: *child,
            parent: None,
        });
    }
    if let Some(asset) = response.dnd_release_payload::<AssetDrag>() {
        d.actions.push(HierarchyAction::DropAsset((*asset).clone(), None));
    }
    d.actions
        .into_iter()
        .filter(|a| match *a {
            HierarchyAction::Reparent { child, parent } => can_reparent(world, child, parent),
            _ => true,
        })
        .collect()
}

fn node(ui: &mut egui::Ui, tree: &Tree, e: Entity, d: &mut Draw) {
    let name = &tree.names[&e];
    match tree.children.get(&e) {
        Some(kids) => {
            let id = ui.make_persistent_id(("space3d_hierarchy_node", e.to_bits()));
            egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true)
                .show_header(ui, |ui| entity_label(ui, e, name, d))
                .body(|ui| {
                    for &k in kids {
                        node(ui, tree, k, d);
                    }
                });
        }
        None => {
            ui.horizontal(|ui| {
                ui.add_space(ui.spacing().indent);
                entity_label(ui, e, name, d);
            });
        }
    }
}

fn entity_label(ui: &mut egui::Ui, e: Entity, name: &str, d: &mut Draw) {
    // In-place rename.
    if let Some((target, text)) = &mut d.rename.editing
        && *target == e
    {
        let r = ui.add(egui::TextEdit::singleline(text).desired_width(ui.available_width()));
        if d.rename.focus {
            r.request_focus();
            d.rename.focus = false;
        }
        let (enter, escape) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
        if escape {
            d.rename.editing = None;
        } else if enter || r.lost_focus() {
            let text = text.trim().to_owned();
            d.rename.editing = None;
            d.actions.push(HierarchyAction::Rename(e, text));
        }
        return;
    }
    let response = ui.add(
        egui::Button::selectable(d.selection.contains(e), name)
            .wrap_mode(egui::TextWrapMode::Truncate)
            .sense(egui::Sense::click_and_drag()),
    );
    if response.double_clicked() {
        d.rename.start(d.world, e);
    } else if response.clicked() {
        let m = ui.input(|i| i.modifiers);
        if m.shift {
            d.actions.push(HierarchyAction::SelectMany(range_selection(
                d.world,
                d.selection.primary(),
                e,
            )));
        } else if m.command {
            d.actions.push(HierarchyAction::ToggleSelect(e));
        } else {
            d.actions.push(HierarchyAction::Select(e));
        }
    } else if response.drag_started() && !d.selection.contains(e) {
        d.actions.push(HierarchyAction::Select(e));
    }
    if response.dragged() {
        response.dnd_set_drag_payload(e);
    }
    if let Some(child) = response.dnd_release_payload::<Entity>()
        && *child != e
    {
        d.actions.push(HierarchyAction::Reparent {
            child: *child,
            parent: Some(e),
        });
    }
    if let Some(asset) = response.dnd_release_payload::<AssetDrag>() {
        d.actions.push(HierarchyAction::DropAsset((*asset).clone(), Some(e)));
    }
    response.context_menu(|ui| {
        if ui.button("Rename (F2)").clicked() {
            d.rename.start(d.world, e);
            ui.close();
        }
        ui.menu_button("Add child", |ui| {
            for kind in AddKind::ALL {
                if ui.button(kind.label()).clicked() {
                    d.actions.push(HierarchyAction::Add(kind, Some(e)));
                    ui.close();
                }
            }
        });
        if ui.button("Create prefab").clicked() {
            d.actions.push(HierarchyAction::CreatePrefab(e));
            ui.close();
        }
        if ui.button("Duplicate").clicked() {
            d.actions.push(HierarchyAction::Duplicate(e));
            ui.close();
        }
        if ui.button("Unparent").clicked() {
            d.actions.push(HierarchyAction::Reparent { child: e, parent: None });
            ui.close();
        }
        if ui.button("Delete").clicked() {
            d.actions.push(HierarchyAction::Delete(e));
            ui.close();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use space3d_core::Name;

    #[test]
    fn tree_and_cycle_checks() {
        let mut w = World::new();
        let a = w.spawn((Name("a".into()),));
        let b = w.spawn((Name("b".into()), Parent(a)));
        let c = w.spawn((Name("c".into()), Parent(b)));
        w.spawn((EditorInternal, Name("hidden".into())));
        let t = build_tree(&w);
        assert_eq!(t.roots, vec![a]);
        assert_eq!(t.children[&a], vec![b]);
        assert_eq!(t.names.len(), 3);
        assert!(!can_reparent(&w, a, Some(c)), "no cycles");
        assert!(can_reparent(&w, c, Some(a)));
        assert!(!can_reparent(&w, a, Some(a)));
        // Ranges follow the drawing order (a, b, c) and end with the clicked entity.
        assert_eq!(range_selection(&w, Some(a), c), vec![a, b, c]);
        assert_eq!(range_selection(&w, Some(c), a), vec![c, b, a]);
        assert_eq!(range_selection(&w, None, b), vec![b]);
    }
}
