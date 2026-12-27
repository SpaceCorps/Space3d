use super::*;

pub(super) fn menu_bar(ui: &mut egui::Ui, sys: &mut SystemCtx, t: &mut Tools, panels: &EditorPanels) {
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
pub(super) fn toolbar(ui: &mut egui::Ui, sys: &mut SystemCtx, t: &mut Tools) {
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
pub(super) fn panel_keys(ctx: &egui::Context, sys: &SystemCtx, t: &mut Tools, panels: &EditorPanels) {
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
pub(super) fn over_a_panel(ctx: &egui::Context, state: &EditorState) -> bool {
    ctx.pointer_hover_pos()
        .is_some_and(|p| state.panel_rects.iter().any(|r| r.contains(p)))
}

pub(super) fn shortcuts(ctx: &egui::Context, sys: &mut SystemCtx, t: &mut Tools, panels: &EditorPanels) {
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
pub(super) fn leave_keys_to_the_game(ctx: &egui::Context, sys: &SystemCtx) {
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
