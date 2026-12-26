//! What the 3D view shows and takes besides the gizmo ([`ViewTools`]): what is selected and what is under
//! the pointer has an outline, lights, cameras and empty things have icons and lines, a click selects,
//! a drag selects what is in the box, and the small axes in the corner turn the camera.
//!
//! Icons, lines, outlines and axes are there while the editor's own camera looks.

use crate::camera::{EditorCamera, screen_aspect, shown_camera};
use crate::components::EditorInternal;
use crate::editor::EditorState;
use crate::picking::first_surface;
use crate::scene_ops::scene_ancestor;
use crate::viewport::{ViewCamera, pick};
use egui::{Color32, Pos2, Rect, Stroke};
use space3d_axis_widget::{AxisWidget, End};
use space3d_box_select::Marquee;
use space3d_core::glam::{Mat4, Vec2, Vec3};
use space3d_core::hecs::{Entity, World};
use space3d_core::{App, GlobalTransform, Parent, Stage, SystemCtx, Transform};
use space3d_level_assets::{LevelAssets, ModelPart};
use space3d_placement::Place;
use space3d_render::{Aabb, Camera3d, DirectionalLight, Mesh3d, PointLight, Projection, RenderAssets, Visibility};
use space3d_selection_outline::{Mark, Outline, Outlined};
use space3d_view_guides::{Line, camera_view, light_direction, light_range};
use space3d_view_icons::{Emphasis, Icon, REACH, paint};
use std::collections::{HashMap, HashSet};

/// The pointer went so far with the button down (in points) when it draws a box and does not click.
const DRAWS_A_BOX: f32 = 5.0;
/// So many meshes are outlined at most.
const MOST_OUTLINED: usize = 4096;
/// How long the lines of a sun and a camera are: this part of the way to them, so that they look the
/// same from everywhere.
const GUIDE_SIZE: f32 = 0.055;
const CAMERA_REACH: f32 = 12.0;

const SELECTED: Color32 = Color32::from_rgb(255, 140, 31);

/// The tools of the view (in `EditorState`).
#[derive(Debug, Default)]
pub(crate) struct ViewTools {
    /// The left button went down here, on no handle of the gizmo.
    press: Option<Press>,
    /// What is under the pointer or in the box that is drawn.
    hovered: Vec<Entity>,
    /// For which pointer and camera `hovered` is.
    looked: Option<(Vec2, ViewCamera)>,
    icons: Vec<IconAt>,
}

#[derive(Clone, Copy, Debug)]
struct Press {
    at: Vec2,
    draws: bool,
    /// By a finger, which draws no box: it turns the camera.
    finger: bool,
}

#[derive(Clone, Copy, Debug)]
struct IconAt {
    entity: Entity,
    icon: Icon,
    at: Vec2,
    tint: Color32,
}

/// What a click or a box selects.
#[derive(Debug, PartialEq)]
pub(crate) struct Taken {
    pub(crate) entities: Vec<Entity>,
    pub(crate) by: By,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum By {
    Click,
    Box,
}

/// The view in one frame.
pub(crate) struct Seen<'a> {
    pub(crate) ctx: &'a egui::Context,
    /// Where the 3D view is, in points.
    pub(crate) view: Rect,
    pub(crate) world: &'a World,
    pub(crate) assets: Option<&'a RenderAssets>,
    pub(crate) files: Option<&'a LevelAssets>,
    pub(crate) camera: ViewCamera,
    /// The editor's own camera looks.
    pub(crate) own_camera: bool,
    pub(crate) aspect: f32,
    pub(crate) selected: &'a [Entity],
    /// Only what is in the scene can be selected (a page around the editor knows nothing else).
    pub(crate) hosted: bool,
}

impl Seen<'_> {
    fn size(&self) -> Vec2 {
        let screen = self.ctx.content_rect();
        Vec2::new(screen.width(), screen.height())
    }

    fn painter(&self) -> egui::Painter {
        // (The gizmo's: what is painted first is under it.)
        let layer = egui::LayerId::new(egui::Order::Background, egui::Id::unique("space3d_gizmo"));
        self.ctx.layer_painter(layer).with_clip_rect(self.view)
    }

    /// Where the pointer is, when it is over the view and nothing else.
    fn pointer(&self) -> Option<Vec2> {
        let pos = self.ctx.input(|i| i.pointer.hover_pos())?;
        let free = self
            .ctx
            .layer_id_at(pos)
            .is_none_or(|layer| layer.order == egui::Order::Background);
        (self.view.contains(pos) && free).then_some(Vec2::new(pos.x, pos.y))
    }

    fn can_be_selected(&self, e: Entity) -> bool {
        !self.hosted || scene_ancestor(self.world, e) == Some(e)
    }

    fn icons(&self) -> Vec<IconAt> {
        if !self.own_camera {
            return Vec::new();
        }
        let world = self.world;
        let parents: HashSet<Entity> = world
            .query::<&Parent>()
            .without::<&ModelPart>()
            .iter()
            .map(|p| p.0)
            .collect();
        type Things<'a> = (
            Entity,
            &'a Transform,
            Option<&'a DirectionalLight>,
            Option<&'a PointLight>,
            Option<&'a Camera3d>,
            Option<&'a Visibility>,
        );
        let mut things = world
            .query::<Things>()
            .without::<&EditorInternal>()
            .without::<&ModelPart>()
            .without::<&Mesh3d>();
        let mut found: Vec<(f32, IconAt)> = Vec::new();
        for (entity, _, sun, bulb, camera, visibility) in things.iter() {
            let icon = match (sun, bulb, camera) {
                (Some(_), ..) => Icon::Sun,
                (_, Some(_), _) => Icon::Bulb,
                (.., Some(_)) => Icon::Camera,
                // (What only holds other things together would be in their way.)
                _ if parents.contains(&entity) => continue,
                _ => Icon::Empty,
            };
            if visibility == Some(&Visibility::Hidden) && !self.selected.contains(&entity) {
                continue;
            }
            let place = Place::of(world, entity).matrix.w_axis.truncate();
            let Some(at) = self.camera.project(place, self.size()) else {
                continue;
            };
            let near_the_view = self.view.expand(REACH).contains(Pos2::new(at.x, at.y));
            if !near_the_view || !self.can_be_selected(entity) {
                continue;
            }
            let tint = sun
                .map(|l| l.color)
                .or(bulb.map(|l| l.color))
                .map_or(Color32::from_rgb(214, 222, 236), tint);
            let away = place.distance_squared(self.camera.eye);
            found.push((away, IconAt { entity, icon, at, tint }));
        }
        // The nearest last: it is painted over the others.
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        found.into_iter().map(|(_, icon)| icon).collect()
    }

    /// The lines of what is selected.
    fn guides(&self) -> Vec<Line> {
        let mut lines = Vec::new();
        for &e in self.selected.iter().filter(|&&e| self.world.contains(e)) {
            let place = Place::of(self.world, e).matrix;
            let at = place.w_axis.truncate();
            if self.world.satisfies::<&DirectionalLight>(e) {
                let away = self.camera.eye.distance(at);
                lines.extend(light_direction(place, away * GUIDE_SIZE));
            }
            if let Ok(light) = self.world.get::<&PointLight>(e) {
                lines.extend(light_range(at, light.range));
            }
            if let Ok(camera) = self.world.get::<&Camera3d>(e) {
                lines.extend(camera_view(
                    place,
                    camera.projection,
                    self.aspect,
                    self.reach_of(&camera.projection),
                ));
            }
        }
        lines
    }

    fn reach_of(&self, projection: &Projection) -> f32 {
        match projection {
            Projection::Orthographic { height, .. } => CAMERA_REACH.max(height * 1.5),
            _ => CAMERA_REACH,
        }
    }

    fn paint(&self, icons: &[IconAt], hovered: &[Entity]) {
        let painter = self.painter();
        let size = self.size();
        for [a, b] in self.guides() {
            if let Some([a, b]) = self.camera.project_line(a, b, size) {
                painter.line_segment([Pos2::new(a.x, a.y), Pos2::new(b.x, b.y)], Stroke::new(1.7, SELECTED));
            }
        }
        for one in icons {
            let emphasis = if self.selected.contains(&one.entity) {
                Emphasis::Selected
            } else if hovered.contains(&one.entity) {
                Emphasis::Hovered
            } else {
                Emphasis::None
            };
            paint(&painter, one.icon, Pos2::new(one.at.x, one.at.y), one.tint, emphasis);
        }
    }

    /// What a click here selects: an icon, or what is seen.
    fn at(&self, icons: &[IconAt], pointer: Vec2) -> Option<Entity> {
        let icon = icons.iter().rev().find(|icon| icon.at.distance(pointer) <= REACH);
        if let Some(icon) = icon {
            return Some(icon.entity);
        }
        let (origin, dir) = self.camera.ray(pointer, self.size());
        let found = if self.own_camera {
            first_surface(self.world, self.assets, self.files, origin, dir).map(|met| met.entity)
        } else {
            // Without icons the lights and cameras are found by where they are.
            pick(self.world, self.assets, origin, dir).map(|(e, _)| e)
        };
        found.and_then(|e| match self.hosted {
            true => scene_ancestor(self.world, e),
            false => Some(e),
        })
    }

    /// What a box selects.
    fn within(&self, icons: &[IconAt], marquee: &Marquee) -> Vec<Entity> {
        let size = self.size();
        let mut found: Vec<Entity> = Vec::new();
        if let Some(assets) = self.assets {
            let mut meshes = self
                .world
                .query::<(Entity, &Mesh3d, Option<&Visibility>)>()
                .without::<&EditorInternal>()
                .without::<&ModelPart>();
            for (e, mesh, visibility) in meshes.iter() {
                let Some(aabb) = assets.mesh_aabb(mesh.0) else { continue };
                if visibility == Some(&Visibility::Hidden) || !self.can_be_selected(e) {
                    continue;
                }
                let on_screen = edges(&aabb, Place::of(self.world, e).matrix)
                    .filter_map(|[a, b]| self.camera.project_line(a, b, size))
                    .flatten();
                if marquee.takes(&on_screen.collect::<Vec<_>>()) {
                    found.push(e);
                }
            }
        }
        let icons = icons.iter().filter(|icon| marquee.contains(icon.at));
        found.extend(icons.map(|icon| icon.entity));
        found
    }
}

/// The colour of a light, as bright as it can be.
fn tint(color: Vec3) -> Color32 {
    let most = color.max_element();
    if !most.is_finite() || most <= 0.0 {
        return Color32::GRAY;
    }
    let [r, g, b] = (color / most).to_array().map(|v| v.max(0.0).powf(1.0 / 2.2));
    // (A little towards white, so that a deep blue one can be seen.)
    let light = |v: f32| ((v * 0.8 + 0.2) * 255.0) as u8;
    Color32::from_rgb(light(r), light(g), light(b))
}

/// The edges of a box, in the world.
fn edges(aabb: &Aabb, place: Mat4) -> impl Iterator<Item = Line> {
    let (min, max) = (aabb.min, aabb.max);
    let corners: [Vec3; 8] = std::array::from_fn(|i| {
        place.transform_point3(Vec3::new(
            if i & 1 == 0 { min.x } else { max.x },
            if i & 2 == 0 { min.y } else { max.y },
            if i & 4 == 0 { min.z } else { max.z },
        ))
    });
    (0..8usize).flat_map(move |i| {
        let ends = [1, 2, 4].into_iter().filter(move |bit| i & bit == 0);
        ends.map(move |bit| [corners[i], corners[i | bit]])
    })
}

impl ViewTools {
    /// Before the keys are read: while a box is drawn Escape gives it up, and does nothing else.
    pub(crate) fn give_up(&mut self, ctx: &egui::Context) {
        if self.press.is_some_and(|press| press.draws)
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.forget();
        }
    }

    /// Before the gizmo: what lies under it.
    pub(crate) fn paint_under(&mut self, seen: &Seen) {
        self.icons = seen.icons();
        seen.paint(&self.icons, &self.hovered);
    }

    /// After the gizmo. `pressed`: the left button went down on the view, on no handle; `busy`: the
    /// pointer moves something else. Returns what the person selects.
    pub(crate) fn take(&mut self, seen: &Seen, pressed: bool, busy: bool) -> Option<Taken> {
        let (pointer, down, finger) = seen.ctx.input(|i| {
            let pointer = i.pointer.latest_pos().map(|p| Vec2::new(p.x, p.y));
            (pointer, i.pointer.primary_down(), i.any_touches())
        });
        if pressed && let Some(at) = pointer {
            self.press = Some(Press {
                at,
                draws: false,
                finger,
            });
        }
        if busy {
            self.press = None;
        }
        let Some(press) = &mut self.press else {
            self.hover(seen, busy);
            return None;
        };
        let to = pointer.unwrap_or(press.at);
        press.draws |= !press.finger && press.at.distance(to) > DRAWS_A_BOX;
        let press = *press;
        if !press.draws {
            if down {
                return None;
            }
            self.press = None;
            self.looked = None;
            return Some(Taken {
                entities: seen.at(&self.icons, press.at).into_iter().collect(),
                by: By::Click,
            });
        }
        let edge = |p: Vec2| {
            Vec2::new(
                p.x.clamp(seen.view.left(), seen.view.right()),
                p.y.clamp(seen.view.top(), seen.view.bottom()),
            )
        };
        let marquee = Marquee::new(press.at, edge(to));
        let inside = seen.within(&self.icons, &marquee);
        if !down {
            self.forget();
            return Some(Taken {
                entities: inside,
                by: By::Box,
            });
        }
        let (min, max) = (marquee.min(), marquee.max());
        let shown = Rect::from_min_max(Pos2::new(min.x, min.y), Pos2::new(max.x, max.y));
        let line = Stroke::new(1.0, Color32::from_rgb(150, 190, 255));
        let fill = Color32::from_rgba_unmultiplied(110, 160, 255, 28);
        seen.painter().rect(shown, 0.0, fill, line, egui::StrokeKind::Inside);
        self.hovered = inside;
        self.looked = None;
        None
    }

    fn hover(&mut self, seen: &Seen, busy: bool) {
        let Some(pointer) = seen.pointer().filter(|_| !busy && seen.own_camera) else {
            self.hovered.clear();
            self.looked = None;
            return;
        };
        if self.looked == Some((pointer, seen.camera)) {
            self.hovered.retain(|&e| seen.world.contains(e));
            return;
        }
        self.looked = Some((pointer, seen.camera));
        self.hovered = seen.at(&self.icons, pointer).into_iter().collect();
    }

    /// Nothing is under the pointer, and no box is drawn.
    pub(crate) fn forget(&mut self) {
        self.press = None;
        self.hovered.clear();
        self.looked = None;
    }
}

/// The small axes in the corner of `view`: they are drawn, and the end that was clicked is returned.
pub(crate) fn axis_widget(ctx: &egui::Context, view: Rect, camera: &EditorCamera) -> Option<End> {
    let widget = AxisWidget::in_corner(view, camera.rotation())?;
    let around = widget.around();
    // An area over the view, so that nothing behind it is clicked or turned.
    let area = egui::Area::new(egui::Id::unique("space3d_axis_widget"))
        .order(egui::Order::Middle)
        .fixed_pos(around.min)
        .constrain(false)
        .sense(egui::Sense::hover());
    let shown = area.show(ctx, |ui| {
        // (Not by keys: Tab would take them from the editor.)
        let response = ui.allocate_rect(around, egui::Sense::CLICK);
        let pointer = response.hover_pos().filter(|_| !camera.is_dragging());
        widget.paint(ui.painter(), pointer);
        let end = pointer.and_then(|pos| widget.hit(pos));
        if end.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        end.filter(|_| response.clicked())
    });
    shown.inner
}

/// Outline what is selected and what is under the pointer, where it is in this frame.
pub(crate) fn add_outlines(app: &mut App) {
    let outline = Outline::add_to(app);
    app.add_system_ordered(Stage::PostUpdate, i32::MAX, "editor::outlines", move |sys| {
        show_outlines(sys, &outline);
    });
}

fn show_outlines(sys: &mut SystemCtx, outline: &Outline) {
    let Some(assets) = sys.resources.get::<RenderAssets>() else {
        return;
    };
    let state = sys.resources.get::<EditorState>();
    let camera = sys.resources.get::<EditorCamera>().filter(|camera| camera.enabled);
    let (Some(state), Some(camera)) = (state, camera) else {
        outline.show(assets, []);
        return;
    };
    let shown = shown_camera(sys.world, Some(camera), screen_aspect(sys.resources));
    let to_clip = shown.map_or(Mat4::IDENTITY, |camera| camera.view_proj());
    let marked = marked(sys.world, state.selection.as_slice(), &state.view_tools.hovered);
    let world = &*sys.world;
    let meshes = marked.into_iter().filter_map(|(e, mark)| {
        if world.get::<&Visibility>(e).is_ok_and(|v| *v == Visibility::Hidden) {
            return None;
        }
        let (mesh, place) = (
            world.get::<&Mesh3d>(e).ok()?.0,
            world.get::<&GlobalTransform>(e).ok()?.0,
        );
        Some(Outlined {
            mesh,
            to_clip: to_clip * place,
            mark,
        })
    });
    outline.show(assets, meshes.take(MOST_OUTLINED));
}

/// What has an outline: what is selected, what hangs under it, and what is under the pointer, with what
/// draws the models among them.
fn marked(world: &World, selected: &[Entity], hovered: &[Entity]) -> Vec<(Entity, Mark)> {
    if selected.is_empty() && hovered.is_empty() {
        return Vec::new();
    }
    let mut below: HashMap<Entity, Vec<(Entity, bool)>> = HashMap::new();
    let mut parts = HashSet::new();
    parts.extend(world.query::<Entity>().with::<&ModelPart>().iter());
    for (child, parent) in world.query::<(Entity, &Parent)>().iter() {
        below.entry(parent.0).or_default().push((child, parts.contains(&child)));
    }
    let mut seen: HashSet<Entity> = selected.iter().copied().collect();
    let mut found: Vec<(Entity, Mark)> = selected.iter().map(|&e| (e, Mark::Selected)).collect();
    let hovered = hovered.iter().filter(|&&e| seen.insert(e));
    found.extend(hovered.map(|&e| (e, Mark::Hovered)));
    let mut i = 0;
    while let Some(&(e, mark)) = found.get(i) {
        i += 1;
        for &(child, is_part) in below.get(&e).into_iter().flatten() {
            let mark = match (is_part, mark) {
                // What draws a model is the model.
                (true, mark) => mark,
                (false, Mark::Hovered) => continue,
                (false, _) => Mark::Child,
            };
            if seen.insert(child) {
                found.push((child, mark));
            }
        }
    }
    found
}
