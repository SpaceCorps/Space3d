//! Folder navigation, asset tiles and drag interactions.

use super::*;

impl AssetBrowser {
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
