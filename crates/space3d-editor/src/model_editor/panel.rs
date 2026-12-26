//! Model window, operation controls and the interactive preview.

use super::*;
use crate::widgets::{fill_slider, property, property_group, section, vec3_fields};

impl ModelEditor {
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
        let mut open = self.open;
        // On the tools' layer (they are foreground windows so a game's windows never cover
        // them): the one clicked last is in front.
        let mut window = egui::Window::new("Model editor")
            .id(egui::Id::unique("space3d_model_editor"))
            .order(egui::Order::Foreground)
            .open(&mut open)
            .default_size([820.0, 480.0]);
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
        let m = self.mesh();
        let yes_no = |n: usize| if n == m.positions.len() { "✔" } else { "–" };
        let info = format!(
            "{} verts · {} tris · normals {} · uvs {} · colors {} · {} faces selected",
            m.vertex_count(),
            m.triangle_count(),
            yes_no(m.normals.len()),
            yes_no(m.uvs.len()),
            yes_no(m.colors.len()),
            self.selected_faces.len(),
        );
        ui.horizontal(|ui| {
            ui.label(info);
            if !self.status.is_empty() {
                ui.separator();
                ui.label(egui::RichText::new(&self.status).weak());
            }
        });
        ui.separator();
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(crate::widgets::tool_column_width(ui, 230.0));
                crate::widgets::visible_scroll_bars(ui);
                egui::ScrollArea::vertical().id_salt("model_ops").show(ui, |ui| {
                    ui.add_enabled_ui(!busy, |ui| self.ops_panel(ui));
                });
            });
            ui.separator();
            self.viewport(ui);
        });
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui.button("Cube").clicked() {
                self.set_mesh(MeshData::cube(1.0));
            }
            if ui.button("Sphere").clicked() {
                self.set_mesh(MeshData::sphere(0.5, 24, 16));
            }
            if ui.button("Plane").clicked() {
                self.set_mesh(MeshData::plane(1.0));
            }
            ui.separator();
            ui.add(egui::TextEdit::singleline(&mut self.path).desired_width(120.0));
            if ui.button("Open").clicked() {
                self.open();
            }
            ui.separator();
            ui.add(egui::TextEdit::singleline(&mut self.export_path).desired_width(120.0));
            if ui.button("Export").clicked() {
                self.export();
            }
            ui.separator();
            if ui
                .add_enabled(self.history.can_undo(), egui::Button::new("Undo"))
                .clicked()
            {
                self.undo();
            }
            if ui
                .add_enabled(self.history.can_redo(), egui::Button::new("Redo"))
                .clicked()
            {
                self.redo();
            }
            if ui.button("Add to scene").clicked() {
                self.add_to_scene = true;
            }
        });
    }

    fn ops_panel(&mut self, ui: &mut egui::Ui) {
        let mut run: Option<&'static str> = None;
        // Some(Some(axis)): select faces facing axis; Some(None): clear the selection.
        let mut select: Option<Option<Axis>> = None;
        let selected = self.selected_faces.len();
        let p = &mut self.params;
        section(
            ui,
            "model_transform",
            "Transform",
            true,
            |_| {},
            |ui| {
                property(ui, "Move", |ui| vec3_fields(ui, &mut p.translate, 0.01));
                property(ui, "Rotate °", |ui| vec3_fields(ui, &mut p.rotate_deg, 1.0));
                property(ui, "Scale", |ui| vec3_fields(ui, &mut p.scale, 0.01));
                ui.horizontal(|ui| {
                    if ui.button("Apply").clicked() {
                        run = Some("transform");
                    }
                    if ui.button("Center").clicked() {
                        run = Some("center");
                    }
                });
            },
        );
        section(
            ui,
            "model_topology",
            "Topology",
            true,
            |_| {},
            |ui| {
                property_group(ui, "Normals", |ui| {
                    if ui.button("Smooth").clicked() {
                        run = Some("smooth_normals");
                    }
                    if ui.button("Flat").clicked() {
                        run = Some("flat_normals");
                    }
                    if ui.button("Flip").clicked() {
                        run = Some("flip_normals");
                    }
                });
                property_group(ui, "Weld ε", |ui| {
                    ui.add(egui::DragValue::new(&mut p.weld_epsilon).speed(0.0001).range(0.0..=1.0));
                    if ui.button("Weld").clicked() {
                        run = Some("weld");
                    }
                });
                property(ui, "Subdivide", |ui| {
                    if ui.button("Subdivide").clicked() {
                        run = Some("subdivide");
                    }
                });
                if ui
                    .checkbox(&mut self.select_mode, "select faces (click preview)")
                    .changed()
                    && self.select_mode
                {
                    self.paint_mode = false;
                }
                property_group(ui, "Facing", |ui| {
                    egui::ComboBox::from_id_salt("extrude_axis")
                        .selected_text(p.select_axis.label())
                        .width(44.0)
                        .show_ui(ui, |ui| {
                            for a in Axis::ALL {
                                ui.selectable_value(&mut p.select_axis, a, a.label());
                            }
                        });
                    if ui.button("Select").clicked() {
                        select = Some(Some(p.select_axis));
                    }
                    if ui.add_enabled(selected > 0, egui::Button::new("Clear")).clicked() {
                        select = Some(None);
                    }
                });
                property_group(ui, "Extrude", |ui| {
                    ui.add(egui::DragValue::new(&mut p.extrude_distance).speed(0.01));
                    let hint = if selected == 0 {
                        "No faces selected: extrudes the faces facing the axis".to_owned()
                    } else {
                        format!("Extrudes the {selected} selected faces")
                    };
                    if ui.button("Extrude").on_hover_text(hint).clicked() {
                        run = Some("extrude");
                    }
                });
                property_group(ui, "Decimate", |ui| {
                    ui.add(egui::DragValue::new(&mut p.decimate_resolution).range(1..=256));
                    if ui.button("Decimate").clicked() {
                        run = Some("decimate");
                    }
                });
            },
        );
        section(
            ui,
            "model_uvs",
            "UVs",
            false,
            |_| {},
            |ui| {
                property(ui, "Scale", |ui| {
                    fill_slider(ui, egui::Slider::new(&mut p.uv_scale, 0.01..=10.0).logarithmic(true))
                });
                property(ui, "Box", |ui| {
                    if ui.button("Project").clicked() {
                        run = Some("uv_box");
                    }
                });
                property_group(ui, "Planar", |ui| {
                    egui::ComboBox::from_id_salt("uv_axis")
                        .selected_text(p.uv_axis.label())
                        .width(44.0)
                        .show_ui(ui, |ui| {
                            for a in Axis::ALL {
                                ui.selectable_value(&mut p.uv_axis, a, a.label());
                            }
                        });
                    if ui.button("Project").clicked() {
                        run = Some("uv_planar");
                    }
                });
            },
        );
        section(
            ui,
            "model_paint",
            "Vertex paint",
            false,
            |_| {},
            |ui| {
                if ui.checkbox(&mut self.paint_mode, "paint on drag").changed() && self.paint_mode {
                    self.select_mode = false;
                }
                property_group(ui, "Color", |ui| {
                    let mut c = egui::Rgba::from_rgba_unmultiplied(
                        p.paint_color[0],
                        p.paint_color[1],
                        p.paint_color[2],
                        p.paint_color[3],
                    );
                    if egui::color_picker::color_edit_button_rgba(ui, &mut c, egui::color_picker::Alpha::OnlyBlend)
                        .changed()
                    {
                        p.paint_color = c.to_rgba_unmultiplied();
                    }
                    if ui.button("Fill all").clicked() {
                        run = Some("fill_colors");
                    }
                });
                property(ui, "Radius", |ui| {
                    fill_slider(ui, egui::Slider::new(&mut p.paint_radius, 0.01..=5.0).logarithmic(true))
                });
                property(ui, "Strength", |ui| {
                    fill_slider(ui, egui::Slider::new(&mut p.paint_strength, 0.0..=1.0))
                });
                property(ui, "Hardness", |ui| {
                    fill_slider(ui, egui::Slider::new(&mut p.paint_hardness, 0.0..=1.0))
                });
            },
        );
        section(
            ui,
            "model_preview",
            "Preview",
            false,
            |_| {},
            |ui| {
                ui.checkbox(&mut self.wireframe, "wireframe overlay");
                property(ui, "Material", |ui| {
                    let mut c =
                        egui::Rgba::from_rgba_unmultiplied(self.color[0], self.color[1], self.color[2], self.color[3]);
                    if egui::color_picker::color_edit_button_rgba(ui, &mut c, egui::color_picker::Alpha::OnlyBlend)
                        .changed()
                    {
                        self.color = c.to_rgba_unmultiplied();
                    }
                });
            },
        );
        match select {
            Some(Some(axis)) => self.select_facing(axis),
            Some(None) => self.clear_selection(),
            None => {}
        }
        if let Some(op) = run {
            self.run_op_async(op);
        }
    }

    fn viewport(&mut self, ui: &mut egui::Ui) {
        let avail = ui.available_size().max(egui::vec2(120.0, 90.0));
        let aspect = PREVIEW_SIZE.0 as f32 / PREVIEW_SIZE.1 as f32;
        let size = if avail.x / avail.y > aspect {
            egui::vec2(avail.y * aspect, avail.y)
        } else {
            egui::vec2(avail.x, avail.x / aspect)
        };
        // Centered in the space left of the window (no gutter on one side only).
        ui.add_space(((ui.available_width() - size.x) / 2.0).floor().max(0.0));
        let response = match self.preview_texture() {
            Some(id) => {
                ui.add(egui::Image::new(egui::load::SizedTexture::new(id, size)).sense(egui::Sense::click_and_drag()))
            }
            None => {
                let (rect, r) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
                ui.painter().rect_filled(rect, 0.0, egui::Color32::from_gray(30));
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "no renderer",
                    egui::FontId::proportional(14.0),
                    egui::Color32::GRAY,
                );
                r
            }
        };
        let rect = response.rect;
        let to_uv = |pos: egui::Pos2| {
            [
                (pos.x - rect.left()) / rect.width().max(1.0),
                (pos.y - rect.top()) / rect.height().max(1.0),
            ]
        };

        // Orbit / zoom / paint / select.
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if response.hovered() && scroll != 0.0 {
            self.zoom = (self.zoom * (-scroll * 0.004).exp()).clamp(0.3, 50.0);
        }
        let busy = self.is_busy();
        if self.select_mode
            && !busy
            && response.clicked()
            && let Some(pos) = response.interact_pointer_pos()
            && let Some(face) = self.pick_face(to_uv(pos))
        {
            let on = self.toggle_face(face);
            self.status = format!(
                "face {face} {} · {} selected",
                if on { "selected" } else { "deselected" },
                self.selected_faces.len()
            );
        }
        let paint = self.paint_mode && !busy && response.dragged_by(egui::PointerButton::Primary);
        if paint {
            if let Some(pos) = response.interact_pointer_pos() {
                let (eye, dir) = self.preview_ray(to_uv(pos));
                if let Some(t) = raycast_mesh(self.mesh(), eye, dir) {
                    self.paint_at(eye + dir * t);
                }
            }
        } else {
            if self.painting {
                self.end_paint();
            }
            if response.dragged() {
                let d = response.drag_delta();
                self.yaw -= d.x * 0.01;
                self.pitch = (self.pitch + d.y * 0.01).clamp(-1.5, 1.5);
            }
        }

        // Wireframe overlay and selected faces.
        let (eye, _, view_proj) = self.camera();
        let mesh = self.history.current();
        let painter = ui.painter_at(rect);
        let project = |v: [f32; 3]| -> Option<egui::Pos2> {
            let clip = view_proj * Vec3::from(v).extend(1.0);
            if clip.w <= 1e-4 {
                return None;
            }
            let n = clip.truncate() / clip.w;
            Some(egui::pos2(
                rect.left() + (n.x * 0.5 + 0.5) * rect.width(),
                rect.top() + (0.5 - n.y * 0.5) * rect.height(),
            ))
        };
        if !self.selected_faces.is_empty() {
            let front = egui::Color32::from_rgba_unmultiplied(255, 140, 0, 150);
            let back = egui::Color32::from_rgba_unmultiplied(255, 140, 0, 40);
            let edge = egui::Stroke::new(1.0, egui::Color32::from_rgb(255, 170, 60));
            for &f in self.selected_faces.iter().take(20_000) {
                let Some(tri) = mesh.indices.get(f * 3..f * 3 + 3) else {
                    continue;
                };
                let [a, b, c] = [0, 1, 2].map(|k| mesh.positions[tri[k] as usize]);
                let (Some(pa), Some(pb), Some(pc)) = (project(a), project(b), project(c)) else {
                    continue;
                };
                let (a, b, c) = (Vec3::from(a), Vec3::from(b), Vec3::from(c));
                let facing = (b - a).cross(c - a).dot(eye - a) > 0.0;
                painter.add(egui::Shape::convex_polygon(
                    vec![pa, pb, pc],
                    if facing { front } else { back },
                    edge,
                ));
            }
        }
        if self.wireframe && mesh.triangle_count() <= 4000 {
            let stroke = egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(255, 255, 255, 60));
            for tri in mesh.indices.as_chunks::<3>().0 {
                let pts = tri.map(|i| project(mesh.positions[i as usize]));
                for k in 0..3 {
                    if let (Some(a), Some(b)) = (pts[k], pts[(k + 1) % 3]) {
                        painter.line_segment([a, b], stroke);
                    }
                }
            }
        }
        response.on_hover_text(if self.select_mode {
            "click: select/deselect face · drag: orbit · scroll: zoom"
        } else {
            "drag: orbit (or paint) · scroll: zoom"
        });
    }
}
