//! Texture window, adjustments and painting canvas.

use super::*;
use crate::widgets::{button_row, fill_drag, fill_slider, number_field, property, section, text_button_width};

impl TextureEditor {
    /// Show the editor window. It sits on egui's foreground layer, with the engine tools (F3 /
    /// F4 / console): clicking it brings it in front of them, clicking one of them brings that
    /// one in front.
    pub fn show(&mut self, ctx: &egui::Context) {
        self.show_window(ctx, None);
    }

    /// Show the editor window within `area` (screen points; e.g. the viewport left between an
    /// editor's panels): it opens at its top-left corner and stays inside it, 6 pt clear of its
    /// edges.
    pub fn show_in(&mut self, ctx: &egui::Context, area: egui::Rect) {
        self.show_window(ctx, Some(area));
    }

    fn show_window(&mut self, ctx: &egui::Context, area: Option<egui::Rect>) {
        self.poll_io();
        if !self.open {
            return;
        }
        if self.history.is_none() {
            self.new_image(self.new_size[0], self.new_size[1]);
        }
        self.set_max_texture_side(ctx.input(|i| i.max_texture_side));
        self.sync_texture(ctx);
        let mut open = self.open;
        // On the tools' layer (they are foreground windows so a game's windows never cover
        // them): the one clicked last is in front.
        let mut window = egui::Window::new("Texture editor")
            .id(egui::Id::unique("space3d_texture_editor"))
            .order(egui::Order::Foreground)
            .open(&mut open)
            .default_size([760.0, 620.0]);
        if let Some(area) = area {
            // 6 pt clear of the area's edges (the editor's panels), like the engine tools.
            let area = area.shrink(crate::widgets::WINDOW_GAP);
            window = window.default_pos(area.min + egui::vec2(2.0, 2.0)).constrain_to(area);
        }
        window.show(ctx, |ui| self.contents(ui));
        self.open = open;
    }

    fn contents(&mut self, ui: &mut egui::Ui) {
        let busy = self.is_busy();
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(!busy, |ui| self.toolbar(ui));
            if busy {
                ui.spinner();
            }
        });
        if !self.status.is_empty() {
            ui.label(egui::RichText::new(&self.status).weak());
        }
        ui.separator();
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(crate::widgets::tool_column_width(ui, 200.0));
                crate::widgets::visible_scroll_bars(ui);
                egui::ScrollArea::vertical().id_salt("tex_tools").show(ui, |ui| {
                    ui.add_enabled_ui(!busy, |ui| self.side_panel(ui));
                });
            });
            ui.separator();
            self.canvas(ui);
        });
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.add(egui::DragValue::new(&mut self.new_size[0]).range(1..=4096).prefix("w "));
            ui.add(egui::DragValue::new(&mut self.new_size[1]).range(1..=4096).prefix("h "));
            if ui.button("New").clicked() {
                self.new_image(self.new_size[0], self.new_size[1]);
            }
            ui.separator();
            ui.add(egui::TextEdit::singleline(&mut self.path).desired_width(140.0));
            if ui.button("Open").clicked() {
                self.load();
            }
            if ui.button("Save PNG").clicked() {
                self.save();
            }
            ui.separator();
            let (can_undo, can_redo) = self
                .history
                .as_ref()
                .map_or((false, false), |h| (h.can_undo(), h.can_redo()));
            if ui.add_enabled(can_undo, egui::Button::new("Undo")).clicked() {
                self.undo();
            }
            if ui.add_enabled(can_redo, egui::Button::new("Redo")).clicked() {
                self.redo();
            }
            ui.separator();
            if ui.button("Use on selection").clicked() {
                self.apply_to_selection = true;
            }
        });
    }

    fn side_panel(&mut self, ui: &mut egui::Ui) {
        // Tool toggles in equal cells, three per row; every other row lines up with the
        // property rows (value boxes in one column, actions in full-width rows of equal cells).
        for row in TextureTool::ALL.as_chunks::<3>().0 {
            let buttons = row.map(|t| egui::Button::selectable(self.tool == t, t.label()));
            if let Some(i) = button_row(ui, buttons) {
                self.tool = row[i];
            }
        }
        property(ui, "Color", |ui| {
            ui.color_edit_button_srgba_unmultiplied(&mut self.color)
        });
        property(ui, "Radius", |ui| {
            fill_slider(ui, egui::Slider::new(&mut self.brush.radius, 0.5..=64.0))
        });
        property(ui, "Opacity", |ui| {
            fill_slider(ui, egui::Slider::new(&mut self.brush.opacity, 0.0..=1.0))
        });
        property(ui, "Hardness", |ui| {
            fill_slider(ui, egui::Slider::new(&mut self.brush.hardness, 0.0..=1.0))
        });
        property(ui, "Fill tol.", |ui| {
            fill_slider(ui, egui::Slider::new(&mut self.fill_tolerance, 0..=255))
        });
        property(ui, "Rect", |ui| ui.checkbox(&mut self.rect_filled, "filled"));
        property(ui, "Zoom", |ui| {
            fill_slider(ui, egui::Slider::new(&mut self.zoom, 0.05..=32.0).logarithmic(true))
        });
        match button_row(ui, [egui::Button::new("Fit"), egui::Button::new("100 %")]) {
            Some(0) => {
                self.fit_pending = true;
                self.pan = egui::Vec2::ZERO;
            }
            Some(_) => {
                self.zoom = 1.0;
                self.pan = egui::Vec2::ZERO;
            }
            None => {}
        }
        let a = &mut self.adjust;
        let mut op: Option<EditorOp> = None;
        section(
            ui,
            "tex_color",
            "Color",
            true,
            |_| {},
            |ui| {
                property(ui, "Brightness", |ui| {
                    fill_slider(ui, egui::Slider::new(&mut a.brightness, -1.0..=1.0))
                });
                property(ui, "Contrast", |ui| {
                    fill_slider(ui, egui::Slider::new(&mut a.contrast, 0.0..=3.0))
                });
                if button_row(ui, [egui::Button::new("Apply brightness/contrast")]).is_some() {
                    let (b, c) = (a.brightness, a.contrast);
                    op = Some(Box::new(move |e| {
                        e.apply_async("Brightness/contrast", move |i| tex::brightness_contrast(i, b, c))
                    }));
                }
                property(ui, "Hue", |ui| {
                    fill_slider(ui, egui::Slider::new(&mut a.hue, -180.0..=180.0))
                });
                property(ui, "Saturation", |ui| {
                    fill_slider(ui, egui::Slider::new(&mut a.saturation, 0.0..=3.0))
                });
                property(ui, "Lightness", |ui| {
                    fill_slider(ui, egui::Slider::new(&mut a.lightness, -1.0..=1.0))
                });
                if button_row(ui, [egui::Button::new("Apply hue/saturation")]).is_some() {
                    let (h, s, l) = (a.hue, a.saturation, a.lightness);
                    op = Some(Box::new(move |e| {
                        e.apply_async("Hue/saturation", move |i| tex::hue_saturation(i, h, s, l))
                    }));
                }
                match button_row(ui, [egui::Button::new("Grayscale"), egui::Button::new("Invert")]) {
                    Some(0) => op = Some(Box::new(|e| e.apply_async("Grayscale", tex::grayscale))),
                    Some(_) => op = Some(Box::new(|e| e.apply_async("Invert", tex::invert))),
                    None => {}
                }
            },
        );
        section(
            ui,
            "tex_filter",
            "Filter / transform",
            true,
            |_| {},
            |ui| {
                property(ui, "Blur σ", |ui| {
                    fill_slider(ui, egui::Slider::new(&mut a.blur_sigma, 0.3..=16.0))
                });
                if button_row(ui, [egui::Button::new("Apply blur")]).is_some() {
                    let s = a.blur_sigma;
                    op = Some(Box::new(move |e| {
                        e.replace_async("Blur", move |i| tex::blur(i, Blur::Gaussian { sigma: s }))
                    }));
                }
                property(ui, "Resize", |ui| {
                    // Width and height fields share the line left of the button.
                    let apply = egui::Button::new("Apply");
                    let gap = ui.spacing().item_spacing.x;
                    let button = text_button_width(ui, "Apply");
                    let cell = ((ui.available_width() - button - 2.0 * gap) / 2.0).floor().max(24.0);
                    for v in &mut a.resize {
                        number_field(ui, cell, egui::DragValue::new(v).range(1..=8192), 0, None);
                    }
                    if ui
                        .add_sized([ui.available_width(), ui.spacing().interact_size.y], apply)
                        .clicked()
                    {
                        let [w, h] = a.resize;
                        op = Some(Box::new(move |e| {
                            e.replace_async("Resize", move |i| tex::resize(i, w, h, Filter::Bilinear))
                        }));
                    }
                });
                // Flips and rotations: full-width rows of equal cells (in the value column their
                // labels would not fit).
                match button_row(ui, [egui::Button::new("Flip H"), egui::Button::new("Flip V")]) {
                    Some(0) => op = Some(Box::new(|e| e.apply_async("Flip horizontal", tex::flip_horizontal))),
                    Some(_) => op = Some(Box::new(|e| e.apply_async("Flip vertical", tex::flip_vertical))),
                    None => {}
                }
                let rotate = [
                    egui::Button::new("90° ⟳"),
                    egui::Button::new("90° ⟲"),
                    egui::Button::new("180°"),
                ];
                match button_row(ui, rotate) {
                    Some(0) => op = Some(Box::new(|e| e.replace_async("Rotate", tex::rotate90_cw))),
                    Some(1) => op = Some(Box::new(|e| e.replace_async("Rotate", tex::rotate90_ccw))),
                    Some(_) => op = Some(Box::new(|e| e.replace_async("Rotate", tex::rotate180))),
                    None => {}
                }
            },
        );
        section(
            ui,
            "tex_generate",
            "Generate",
            false,
            |_| {},
            |ui| {
                property(ui, "Seed", |ui| fill_drag(ui, egui::DragValue::new(&mut a.noise_seed)));
                property(ui, "Scale", |ui| {
                    fill_slider(ui, egui::Slider::new(&mut a.noise_scale, 1.0..=256.0))
                });
                property(ui, "Octaves", |ui| {
                    fill_slider(ui, egui::Slider::new(&mut a.noise_octaves, 1..=8))
                });
                match button_row(ui, [egui::Button::new("Value noise"), egui::Button::new("Checker")]) {
                    Some(0) => {
                        let (seed, scale, oct) = (a.noise_seed, a.noise_scale, a.noise_octaves);
                        op = Some(Box::new(move |e| {
                            e.replace_async("Noise", move |i| tex::value_noise(i.width, i.height, seed, scale, oct));
                        }));
                    }
                    Some(_) => {
                        op = Some(Box::new(|e| {
                            e.replace_async("Checker", |i| {
                                tex::checker(
                                    i.width,
                                    i.height,
                                    (i.width / 8).max(1),
                                    [230, 230, 230, 255],
                                    [60, 60, 60, 255],
                                )
                            });
                        }));
                    }
                    None => {}
                }
                property(ui, "Strength", |ui| {
                    fill_slider(ui, egui::Slider::new(&mut a.normal_strength, 0.1..=10.0))
                });
                if button_row(ui, [egui::Button::new("Normal map from height")]).is_some() {
                    let s = a.normal_strength;
                    op = Some(Box::new(move |e| {
                        e.replace_async("Normal map", move |i| tex::normal_map_from_height(i, s))
                    }));
                }
            },
        );
        if let Some(op) = op {
            op(self);
        }
    }

    fn canvas(&mut self, ui: &mut egui::Ui) {
        let Some((iw, ih)) = self.image().map(|i| (i.width as f32, i.height as f32)) else {
            return;
        };
        let avail = ui.available_size().max(egui::vec2(64.0, 64.0));
        let (rect, response) = ui.allocate_exact_size(avail, egui::Sense::click_and_drag());
        // Fit once the canvas has its real size (the first layout pass can be tiny).
        if self.fit_pending && rect.width() > 96.0 && rect.height() > 96.0 {
            self.fit_pending = false;
            self.zoom = ((rect.width() - 16.0) / iw)
                .min((rect.height() - 16.0) / ih)
                .clamp(0.05, 32.0);
        }
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, egui::Color32::from_gray(28));
        let size = egui::vec2(iw, ih) * self.zoom;
        let img_rect = egui::Rect::from_center_size(rect.center() + self.pan, size);

        // Checkerboard behind transparent pixels.
        let cell = 8.0;
        let vis = img_rect.intersect(rect);
        if vis.is_positive() {
            let (nx, ny) = ((vis.width() / cell).ceil() as i32, (vis.height() / cell).ceil() as i32);
            if nx * ny < 40_000 {
                for y in 0..ny {
                    for x in 0..nx {
                        if (x + y) % 2 == 0 {
                            let r = egui::Rect::from_min_size(
                                vis.min + egui::vec2(x as f32, y as f32) * cell,
                                egui::vec2(cell, cell),
                            )
                            .intersect(vis);
                            painter.rect_filled(r, 0.0, egui::Color32::from_gray(90));
                        }
                    }
                }
            }
        }
        if let Some(t) = &self.texture {
            painter.image(
                t.id(),
                img_rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        }
        painter.rect_stroke(
            img_rect,
            0.0,
            egui::Stroke::new(1.0, egui::Color32::from_gray(120)),
            egui::StrokeKind::Outside,
        );

        // Zoom around the cursor, pan with middle/secondary drag.
        let (scroll, pointer, primary_pressed, primary_down) = ui.input(|i| {
            (
                i.smooth_scroll_delta.y,
                i.pointer.hover_pos(),
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
            )
        });
        if response.hovered() && scroll != 0.0 {
            let old = self.zoom;
            self.zoom = (self.zoom * (scroll * 0.005).exp()).clamp(0.05, 32.0);
            if let Some(p) = pointer {
                let from_center = p - (rect.center() + self.pan);
                self.pan -= from_center * (self.zoom / old - 1.0);
            }
        }
        if response.dragged_by(egui::PointerButton::Middle) || response.dragged_by(egui::PointerButton::Secondary) {
            self.pan += response.drag_delta();
        }

        let to_px = |p: egui::Pos2| -> (f32, f32) {
            let local = (p - img_rect.min) / self.zoom;
            (local.x - 0.5, local.y - 0.5)
        };
        let to_screen = |x: f32, y: f32| img_rect.min + egui::vec2(x + 0.5, y + 0.5) * self.zoom;
        let Some(p) = pointer else {
            if !primary_down {
                self.end_stroke();
                self.drag_start = None;
            }
            return;
        };
        let (px, py) = to_px(p);
        let inside = px >= -0.5 && py >= -0.5 && px < iw - 0.5 && py < ih - 0.5;

        // Brush preview.
        if response.hovered() && matches!(self.tool, TextureTool::Brush | TextureTool::Eraser) {
            painter.circle_stroke(
                p,
                self.brush.radius * self.zoom,
                egui::Stroke::new(1.0, egui::Color32::WHITE),
            );
        }
        if self.is_busy() {
            return;
        }
        let start = response.hovered() && primary_pressed;
        match self.tool {
            TextureTool::Brush | TextureTool::Eraser => {
                if start {
                    self.begin_stroke(px, py);
                } else if self.stroke_last.is_some() && primary_down {
                    self.continue_stroke(px, py);
                } else if !primary_down {
                    self.end_stroke();
                }
            }
            TextureTool::Fill => {
                if start && inside {
                    self.fill_at(px.round().max(0.0) as u32, py.round().max(0.0) as u32);
                }
            }
            TextureTool::Picker => {
                if start && inside {
                    self.pick(px.round().max(0.0) as u32, py.round().max(0.0) as u32);
                }
            }
            TextureTool::Line | TextureTool::Rect => {
                if start {
                    self.drag_start = Some((px.round(), py.round()));
                }
                if let Some((sx, sy)) = self.drag_start {
                    let (ex, ey) = (px.round(), py.round());
                    let c = egui::Color32::from_rgba_unmultiplied(
                        self.color[0],
                        self.color[1],
                        self.color[2],
                        self.color[3],
                    );
                    if self.tool == TextureTool::Line {
                        painter.line_segment([to_screen(sx, sy), to_screen(ex, ey)], egui::Stroke::new(1.5, c));
                    } else {
                        painter.rect_stroke(
                            egui::Rect::from_two_pos(to_screen(sx, sy), to_screen(ex, ey)),
                            0.0,
                            egui::Stroke::new(1.5, c),
                            egui::StrokeKind::Middle,
                        );
                    }
                    if !primary_down {
                        let (a, b) = ((sx as i32, sy as i32), (ex as i32, ey as i32));
                        if self.tool == TextureTool::Line {
                            self.line(a, b);
                        } else {
                            self.rect(a, b);
                        }
                        self.drag_start = None;
                    }
                }
            }
        }
        if response.hovered() && inside {
            response.on_hover_text_at_pointer(format!("{:.0}, {:.0}", px.round(), py.round()));
        }
    }
}
