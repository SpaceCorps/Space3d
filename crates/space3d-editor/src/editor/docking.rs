use super::*;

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
        while t.history.undo_len() > n && t.history.can_undo() {
            t.undo(sys);
        }
        while t.history.undo_len() < n && t.history.can_redo() {
            t.redo(sys);
        }
    }
}

/// One docked area as an egui side/bottom panel. Returns tab actions.
pub(super) fn dock_area(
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
pub(super) fn floating_tabs(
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

pub(super) fn apply_tab_actions(layout: &mut DockLayout, actions: Vec<TabAction>) {
    for a in actions {
        match a {
            TabAction::Activate(id) => layout.activate(&id),
            TabAction::Move(id, area, index) => layout.move_tab(&id, area, index),
            TabAction::Close(id) => layout.close(&id),
        }
    }
}
