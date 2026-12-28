//! Viewport interaction: ray picking against mesh AABBs and a translate / rotate / scale gizmo
//! drawn with egui over the 3D view ([`Gizmo`], [`GizmoSettings`], [`gizmo_toolbar`]).

use crate::camera::EditorCamera;
pub use crate::camera::shown_camera;
use space3d_core::glam::{Mat4, Quat, Vec2, Vec3, Vec4};
use space3d_core::hecs::{Entity, World};
use space3d_core::{GlobalTransform, Parent, Transform};
use space3d_editor_scene::components::{EditorInternal, ensure_stable_id, names_of};
use space3d_editor_scene::history::{EditCommand, EditorHistory};
use space3d_level_assets::ModelPart;
use space3d_placement::Place;
use space3d_render::{Camera3d, DirectionalLight, Mesh3d, PointLight, RenderAssets, RenderTarget, Visibility};
use space3d_scene::StableId;

/// View + projection of the camera the viewport shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewCamera {
    /// World → view.
    pub view: Mat4,
    /// View → clip (wgpu depth 0..1).
    pub proj: Mat4,
    /// Camera position.
    pub eye: Vec3,
}

impl ViewCamera {
    /// World → clip.
    pub fn view_proj(&self) -> Mat4 {
        self.proj * self.view
    }

    /// Project a world point to screen coordinates in a `size` screen (y down). `None` behind
    /// the camera.
    pub fn project(&self, p: Vec3, size: Vec2) -> Option<Vec2> {
        let clip = self.view_proj() * p.extend(1.0);
        if clip.w <= 1e-5 {
            return None;
        }
        let n = clip.truncate() / clip.w;
        let on_screen = Vec2::new((n.x * 0.5 + 0.5) * size.x, (0.5 - n.y * 0.5) * size.y);
        on_screen.is_finite().then_some(on_screen)
    }

    /// The part of a line in the world that is in front of the camera, on a `size` screen (see
    /// [`Self::project`]).
    pub fn project_line(&self, a: Vec3, b: Vec3, size: Vec2) -> Option<[Vec2; 2]> {
        let to_clip = self.view_proj();
        let (a, b) = (to_clip * a.extend(1.0), to_clip * b.extend(1.0));
        // In front of the near plane (`z >= 0` in clip space).
        let (from, to) = (a.z.min(a.w), b.z.min(b.w));
        if from < 0.0 && to < 0.0 {
            return None;
        }
        let cut = |start: Vec4, end: Vec4, s: f32, e: f32| if s < 0.0 { start.lerp(end, s / (s - e)) } else { start };
        let ends = [cut(a, b, from, to), cut(b, a, to, from)].map(|clip| {
            let n = clip.truncate() / clip.w.max(1e-6);
            Vec2::new((n.x * 0.5 + 0.5) * size.x, (0.5 - n.y * 0.5) * size.y)
        });
        ends.iter().all(|end| end.is_finite()).then_some(ends)
    }

    /// World-space ray through screen position `pos` of a `size` screen.
    pub fn ray(&self, pos: Vec2, size: Vec2) -> (Vec3, Vec3) {
        let ndc = Vec2::new(pos.x / size.x * 2.0 - 1.0, 1.0 - pos.y / size.y * 2.0);
        // (Not `view_proj().inverse()` in f32: it is off by units far from the origin.)
        space3d_render::unproject_ray(self.view, self.proj, ndc)
    }
}

/// The active primary-target camera with the lowest order (editor-internal cameras ignored).
pub fn primary_camera(world: &World, aspect: f32) -> Option<ViewCamera> {
    world
        .query::<(&Camera3d, &GlobalTransform)>()
        .without::<&EditorInternal>()
        .iter()
        .filter(|(c, _)| c.active && c.target == RenderTarget::Primary)
        .min_by_key(|(c, _)| c.order)
        .map(|(c, g)| ViewCamera {
            view: g.0.inverse(),
            proj: c.projection.matrix(aspect),
            eye: g.0.w_axis.truncate(),
        })
}

/// Slab test; distance along `dir` to the box, if hit.
pub fn ray_aabb(origin: Vec3, dir: Vec3, min: Vec3, max: Vec3) -> Option<f32> {
    let inv = dir.recip();
    let t0 = (min - origin) * inv;
    let t1 = (max - origin) * inv;
    let tmin = t0.min(t1).max_element();
    let tmax = t0.max(t1).min_element();
    (tmax >= tmin.max(0.0)).then_some(tmin.max(0.0))
}

/// Nearest entity under the ray: meshes by their transformed AABB, lights and cameras by a
/// small sphere around their position.
pub fn pick(world: &World, assets: Option<&RenderAssets>, origin: Vec3, dir: Vec3) -> Option<(Entity, f32)> {
    let mut best: Option<(Entity, f32)> = None;
    let mut consider = |e: Entity, d: f32| {
        // (Something without a size, or endlessly far away, has no distance.)
        if d.is_finite() && best.is_none_or(|(_, b)| d < b) {
            best = Some((e, d));
        }
    };
    if let Some(assets) = assets {
        for (e, g, mesh, vis) in world
            .query::<(Entity, &GlobalTransform, &Mesh3d, Option<&Visibility>)>()
            .without::<&EditorInternal>()
            // (Its model has a mesh with the bounds of all of it.)
            .without::<&ModelPart>()
            .iter()
        {
            if vis == Some(&Visibility::Hidden) {
                continue;
            }
            let Some(aabb) = assets.mesh_aabb(mesh.0) else { continue };
            let inv = g.0.inverse();
            let lo = inv.transform_point3(origin);
            let ld = inv.transform_vector3(dir);
            if let Some(t) = ray_aabb(lo, ld, aabb.min, aabb.max) {
                let hit = g.0.transform_point3(lo + ld * t);
                consider(e, (hit - origin).length());
            }
        }
    }
    for (e, g, _, _, _) in world
        .query::<(
            Entity,
            &GlobalTransform,
            Option<&PointLight>,
            Option<&DirectionalLight>,
            Option<&Camera3d>,
        )>()
        .without::<&EditorInternal>()
        .without::<&Mesh3d>()
        .iter()
        .filter(|(_, _, p, d, c)| p.is_some() || d.is_some() || c.is_some())
    {
        let center = g.0.w_axis.truncate();
        let to = center - origin;
        let along = to.dot(dir);
        if along > 0.0 && (to - dir * along).length() < 0.3 {
            consider(e, along);
        }
    }
    best
}

/// What a gizmo drag changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GizmoMode {
    /// Move along an axis (W).
    #[default]
    Translate,
    /// Rotate around an axis ring (E).
    Rotate,
    /// Scale along an axis, or uniformly from the center handle (R).
    Scale,
}

/// Axes of the gizmo (X toggles). Scale handles always follow the entity's own axes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GizmoSpace {
    /// World axes.
    #[default]
    World,
    /// The active entity's global rotation.
    Local,
}

impl GizmoSpace {
    /// The other space.
    pub fn toggled(self) -> Self {
        match self {
            GizmoSpace::World => GizmoSpace::Local,
            GizmoSpace::Local => GizmoSpace::World,
        }
    }
}

/// Gizmo mode, space and snapping (in `EditorState::gizmo_settings`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GizmoSettings {
    /// Translate / rotate / scale.
    pub mode: GizmoMode,
    /// World or local axes.
    pub space: GizmoSpace,
    /// Snap while dragging (holding Ctrl inverts it).
    pub snap: bool,
    /// Translate snap step (world units).
    pub translate_step: f32,
    /// Rotate snap step (degrees).
    pub rotate_step_deg: f32,
    /// Scale snap step.
    pub scale_step: f32,
}

impl Default for GizmoSettings {
    fn default() -> Self {
        Self {
            mode: GizmoMode::Translate,
            space: GizmoSpace::World,
            snap: false,
            translate_step: 0.5,
            rotate_step_deg: 15.0,
            scale_step: 0.1,
        }
    }
}

/// Round `value` to a multiple of `step` (unchanged for `step <= 0`).
pub fn snap_to(value: f32, step: f32) -> f32 {
    if step > 0.0 {
        (value / step).round() * step
    } else {
        value
    }
}

/// Signed angle from screen vector `a` to `b` (screen y down): positive is counter-clockwise
/// as seen on screen.
pub fn screen_angle(a: Vec2, b: Vec2) -> f32 {
    let (a, b) = (Vec2::new(a.x, -a.y), Vec2::new(b.x, -b.y));
    f32::atan2(a.perp_dot(b), a.dot(b))
}

/// World rotation angle for an on-screen ring drag of `screen` radians (counter-clockwise
/// positive): counter-clockwise turns around an axis pointing at the viewer are positive.
pub fn ring_rotation_angle(screen: f32, axis: Vec3, to_eye: Vec3) -> f32 {
    if axis.dot(to_eye) >= 0.0 { screen } else { -screen }
}

/// Distance along a gizmo axis for a pointer drag `press → current`, where the axis runs
/// from `o` to `end` on screen and is `len` world units long.
pub fn axis_drag_amount(press: Vec2, current: Vec2, o: Vec2, end: Vec2, len: f32) -> f32 {
    let axis = end - o;
    let l = axis.length().max(1.0);
    (current - press).dot(axis / l) / l * len
}

/// Points of the circle around `axis` (radius `radius`, `n` segments, closed: the first point
/// repeats at the end).
pub fn ring_points(center: Vec3, axis: Vec3, radius: f32, n: usize) -> Vec<Vec3> {
    let axis = axis.normalize_or(Vec3::Y);
    let (u, v) = axis.any_orthonormal_pair();
    (0..=n)
        .map(|i| {
            let a = i as f32 / n as f32 * std::f32::consts::TAU;
            center + (u * a.cos() + v * a.sin()) * radius
        })
        .collect()
}

/// Distance from `p` to a polyline; `None` points (behind the camera) break it.
pub fn dist_to_polyline(p: Vec2, points: &[Option<Vec2>]) -> f32 {
    points
        .windows(2)
        .filter_map(|w| Some(dist_to_segment(p, w[0]?, w[1]?)))
        .fold(f32::INFINITY, f32::min)
}

/// Scale of one axis after a drag by `factor`, snapped to `step` when given (never below one
/// step; never below 0.001 of the start).
pub fn scaled(start: f32, factor: f32, step: Option<f32>) -> f32 {
    let v = start * factor.max(0.001);
    match step {
        Some(s) if s > 0.0 => snap_to(v, s).max(s),
        _ => v,
    }
}

/// A grabbed gizmo part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Handle {
    Axis(usize),
    /// Uniform scale.
    Center,
}

#[derive(Clone, Copy, Debug)]
struct DragTarget {
    entity: Entity,
    id: StableId,
    start: Transform,
    /// Parent's world matrix at the start (`None` for roots).
    parent: Option<Mat4>,
}

#[derive(Clone, Debug)]
struct GizmoDrag {
    mode: GizmoMode,
    handle: Handle,
    press: Vec2,
    /// Gizmo center and axis tip on screen, axis length and direction in world, at the press.
    o: Vec2,
    end: Vec2,
    len: f32,
    axis: Vec3,
    to_eye: Vec3,
    /// Rotate: previous pointer and accumulated on-screen angle.
    prev: Vec2,
    angle: f32,
    targets: Vec<DragTarget>,
}

/// Transform-gizmo state (translate / rotate / scale; see [`GizmoSettings`]).
#[derive(Clone, Debug, Default)]
pub struct Gizmo {
    drag: Option<GizmoDrag>,
}

const AXIS_COLORS: [egui::Color32; 3] = [
    egui::Color32::from_rgb(230, 70, 70),
    egui::Color32::from_rgb(90, 210, 90),
    egui::Color32::from_rgb(80, 130, 240),
];
const HOT: egui::Color32 = egui::Color32::from_rgb(255, 220, 60);
const GRAB_PX: f32 = 8.0;
const RING_SEGMENTS: usize = 64;

fn dist_to_segment(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_squared().max(1e-6)).clamp(0.0, 1.0);
    (a + ab * t - p).length()
}

/// Result of one viewport interaction frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ViewportOutcome {
    /// The left button went down on the view, and not on the gizmo.
    pub pressed: bool,
    /// A gizmo drag is in progress.
    pub dragging: bool,
}

/// The gizmo of one frame, on screen.
struct GizmoFrame {
    origin: Vec3,
    o: Vec2,
    len: f32,
    axes: [Vec3; 3],
    ends: [Option<Vec2>; 3],
    rings: [Vec<Option<Vec2>>; 3],
}

impl GizmoFrame {
    fn new(world: &World, cam: &ViewCamera, size: Vec2, e: Entity, mode: GizmoMode, space: GizmoSpace) -> Option<Self> {
        // (Its `GlobalTransform` is as old as the last frame.)
        let place = match world.satisfies::<&Transform>(e) {
            true => Place::of(world, e).matrix,
            false => world.get::<&GlobalTransform>(e).ok()?.0,
        };
        let (_, rotation, origin) = place.to_scale_rotation_translation();
        let o = cam.project(origin, size)?;
        let len = (origin - cam.eye).length() * 0.15;
        let local = space == GizmoSpace::Local || mode == GizmoMode::Scale;
        let turned = |a: Vec3| (rotation * a).try_normalize().unwrap_or(a);
        let axes = [Vec3::X, Vec3::Y, Vec3::Z].map(|a| if local { turned(a) } else { a });
        let ends = axes.map(|a| cam.project(origin + a * len, size));
        let rings = if mode == GizmoMode::Rotate {
            axes.map(|a| {
                ring_points(origin, a, len, RING_SEGMENTS)
                    .into_iter()
                    .map(|p| cam.project(p, size))
                    .collect()
            })
        } else {
            Default::default()
        };
        Some(Self {
            origin,
            o,
            len,
            axes,
            ends,
            rings,
        })
    }

    /// The handle under `p`, if any.
    fn hit(&self, mode: GizmoMode, p: Vec2) -> Option<Handle> {
        if mode == GizmoMode::Scale && (p - self.o).length() < GRAB_PX {
            return Some(Handle::Center);
        }
        (0..3)
            .filter_map(|i| {
                let d = match mode {
                    GizmoMode::Rotate => dist_to_polyline(p, &self.rings[i]),
                    _ => dist_to_segment(p, self.o, self.ends[i]?),
                };
                (d < GRAB_PX).then_some((i, d))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| Handle::Axis(i))
    }

    fn draw(&self, painter: &egui::Painter, mode: GizmoMode, hot: Option<Handle>) {
        let pos = |v: Vec2| egui::pos2(v.x, v.y);
        let is_hot = |i: usize| hot == Some(Handle::Axis(i));
        let color = |i: usize| if is_hot(i) { HOT } else { AXIS_COLORS[i] };
        let width = |i: usize| if is_hot(i) { 4.0 } else { 2.5 };
        match mode {
            GizmoMode::Translate | GizmoMode::Scale => {
                for (i, end) in self.ends.iter().enumerate() {
                    let Some(end) = end else { continue };
                    painter.line_segment([pos(self.o), pos(*end)], egui::Stroke::new(width(i), color(i)));
                    if mode == GizmoMode::Translate {
                        painter.circle_filled(pos(*end), 5.0, color(i));
                    } else {
                        let r = egui::Rect::from_center_size(pos(*end), egui::vec2(9.0, 9.0));
                        painter.rect_filled(r, 1.0, color(i));
                    }
                }
                if mode == GizmoMode::Scale {
                    let c = if hot == Some(Handle::Center) {
                        HOT
                    } else {
                        egui::Color32::WHITE
                    };
                    let r = egui::Rect::from_center_size(pos(self.o), egui::vec2(10.0, 10.0));
                    painter.rect_filled(r, 1.0, c);
                } else {
                    painter.circle_filled(pos(self.o), 3.5, egui::Color32::WHITE);
                }
            }
            GizmoMode::Rotate => {
                for (i, ring) in self.rings.iter().enumerate() {
                    let stroke = egui::Stroke::new(width(i), color(i));
                    for w in ring.windows(2) {
                        if let (Some(a), Some(b)) = (w[0], w[1]) {
                            painter.line_segment([pos(a), pos(b)], stroke);
                        }
                    }
                }
                painter.circle_filled(pos(self.o), 3.5, egui::Color32::WHITE);
            }
        }
    }
}

/// Selected entities a drag moves: existing, not editor-internal, and without a selected
/// ancestor (that one carries them along).
fn drag_roots(world: &World, selected: &[Entity]) -> Vec<Entity> {
    let ok = |e: Entity| world.contains(e) && !world.satisfies::<&EditorInternal>(e);
    let mut out: Vec<Entity> = Vec::new();
    for &e in selected.iter().filter(|&&e| ok(e)) {
        if out.contains(&e) {
            continue;
        }
        let mut cur = e;
        let mut under_selected = false;
        for _ in 0..256 {
            let Some(p) = world.get::<&Parent>(cur).ok().map(|p| p.0) else {
                break;
            };
            if selected.contains(&p) {
                under_selected = true;
                break;
            }
            cur = p;
        }
        if !under_selected {
            out.push(e);
        }
    }
    out
}

/// Mode / space keys (W / E / R, X).
fn gizmo_keys(ctx: &egui::Context, settings: &mut GizmoSettings) {
    use egui::{Key, Modifiers};
    ctx.input_mut(|i| {
        if i.consume_key(Modifiers::NONE, Key::W) {
            settings.mode = GizmoMode::Translate;
        }
        if i.consume_key(Modifiers::NONE, Key::E) {
            settings.mode = GizmoMode::Rotate;
        }
        if i.consume_key(Modifiers::NONE, Key::R) {
            settings.mode = GizmoMode::Scale;
        }
        if i.consume_key(Modifiers::NONE, Key::X) {
            settings.space = settings.space.toggled();
        }
    });
}

/// Compact gizmo + camera toolbar (for the editor menu bar): mode buttons, local/world, snap
/// and its step, editor camera toggle and fly speed.
pub fn gizmo_toolbar(ui: &mut egui::Ui, settings: &mut GizmoSettings, camera: &mut EditorCamera) {
    for (mode, label, tip) in [
        (GizmoMode::Translate, "Move", "Translate (W)"),
        (GizmoMode::Rotate, "Rotate", "Rotate (E)"),
        (GizmoMode::Scale, "Scale", "Scale (R)"),
    ] {
        ui.selectable_value(&mut settings.mode, mode, label).on_hover_text(tip);
    }
    let space = match settings.space {
        GizmoSpace::World => "World",
        GizmoSpace::Local => "Local",
    };
    if ui
        .button(space)
        .on_hover_text("Gizmo axes: world / local (X)")
        .clicked()
    {
        settings.space = settings.space.toggled();
    }
    ui.toggle_value(&mut settings.snap, "Snap")
        .on_hover_text("Snap while dragging (hold Ctrl to invert)");
    let step = match settings.mode {
        GizmoMode::Translate => egui::DragValue::new(&mut settings.translate_step)
            .speed(0.05)
            .range(0.001..=1000.0),
        GizmoMode::Rotate => egui::DragValue::new(&mut settings.rotate_step_deg)
            .speed(0.5)
            .range(0.1..=180.0)
            .suffix("°"),
        GizmoMode::Scale => egui::DragValue::new(&mut settings.scale_step)
            .speed(0.01)
            .range(0.001..=100.0),
    };
    ui.add(step).on_hover_text("Snap step");
    ui.separator();
    ui.toggle_value(&mut camera.enabled, "Editor cam").on_hover_text(
        "Look through the editor camera: Alt+drag / middle drag orbit, Shift+middle pan, scroll zoom, \
         hold right button + WASD/QE fly, F focus",
    );
    if camera.enabled {
        ui.add(
            egui::DragValue::new(&mut camera.fly_speed)
                .speed(0.1)
                .range(0.1..=1000.0)
                .suffix(" u/s"),
        )
        .on_hover_text("Fly speed");
    }
}

impl Gizmo {
    /// Whether a drag is in progress.
    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// End the drag in progress, if there is one, with everything where it is now: one undo step.
    #[doc(hidden)]
    pub fn finish(&mut self, world: &World, history: &mut EditorHistory) {
        let Some(d) = self.drag.take() else { return };
        let (moved, changes): (Vec<Entity>, Vec<_>) = d
            .targets
            .iter()
            .filter_map(|t| {
                let now = *world.get::<&Transform>(t.entity).ok()?;
                (now != t.start).then_some((t.entity, (t.id, Some(t.start), Some(now))))
            })
            .unzip();
        if moved.is_empty() {
            return;
        }
        let verb = match d.mode {
            GizmoMode::Translate => "Move",
            GizmoMode::Rotate => "Rotate",
            GizmoMode::Scale => "Scale",
        };
        let label = format!("{verb} {}", names_of(world, &moved));
        history.push(EditCommand::set_many(label, changes));
    }

    /// Whether the drag in progress has moved something.
    #[doc(hidden)]
    pub fn has_moved(&self, world: &World) -> bool {
        self.drag.as_ref().is_some_and(|d| {
            let moved = |t: &DragTarget| world.get::<&Transform>(t.entity).is_ok_and(|now| *now != t.start);
            d.targets.iter().any(moved)
        })
    }

    /// Before the keys are read: Escape gives up the drag in progress, with everything back where it
    /// was, and does nothing else.
    #[doc(hidden)]
    pub fn give_up(&mut self, ctx: &egui::Context, world: &mut World) {
        if self.drag.is_some() && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.put_back(world);
        }
    }

    /// Give up the drag in progress, with everything back where it was.
    #[doc(hidden)]
    pub fn put_back(&mut self, world: &mut World) {
        for t in self.drag.take().into_iter().flat_map(|d| d.targets) {
            if world.satisfies::<&Transform>(t.entity) {
                set_transform(world, t.entity, t.start);
            }
        }
    }

    /// Forget the drag in progress: what it moved is gone.
    #[doc(hidden)]
    pub fn forget(&mut self) {
        self.drag = None;
    }

    /// The viewport without a gizmo: what is there can be selected, and that is all.
    #[doc(hidden)]
    pub fn click_only(ctx: &egui::Context, viewport: egui::Rect, camera: Option<&EditorCamera>) -> ViewportOutcome {
        let (pos, pressed, alt) = ctx.input(|i| (i.pointer.hover_pos(), i.pointer.primary_pressed(), i.modifiers.alt));
        let busy = camera.is_some_and(EditorCamera::is_dragging) || alt;
        let in_view = |pos: &egui::Pos2| {
            viewport.contains(*pos) && ctx.layer_id_at(*pos).is_none_or(|l| l.order == egui::Order::Background)
        };
        ViewportOutcome {
            pressed: pressed && !busy && pos.is_some_and(|pos| in_view(&pos)),
            dragging: false,
        }
    }

    /// Draw the gizmo on the active (last) entity of `selected` and handle drags of it inside
    /// `viewport` (points). A drag changes every selected entity by the same delta and records
    /// one undo step. The gizmo is where the camera the viewport shows sees it
    /// ([`shown_camera`]); W / E / R / X switch mode and space.
    #[allow(clippy::too_many_arguments)]
    pub fn interact(
        &mut self,
        ctx: &egui::Context,
        viewport: egui::Rect,
        world: &mut World,
        history: &mut EditorHistory,
        selected: &[Entity],
        settings: &mut GizmoSettings,
        camera: Option<&EditorCamera>,
        aspect: f32,
    ) -> ViewportOutcome {
        let mut out = ViewportOutcome::default();
        let screen = ctx.content_rect();
        let size = Vec2::new(screen.width(), screen.height());
        let camera_busy = camera.is_some_and(EditorCamera::is_dragging);
        if self.drag.is_none() && !camera_busy && !ctx.egui_wants_keyboard_input() {
            gizmo_keys(ctx, settings);
        }
        let Some(cam) = shown_camera(world, camera, aspect) else {
            self.finish(world, history);
            return out;
        };
        let (pointer, pressed, down, mods) = ctx.input(|i| {
            (
                i.pointer.hover_pos().map(|p| Vec2::new(p.x, p.y)),
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.modifiers,
            )
        });
        let in_view = pointer.is_some_and(|p| {
            let pos = egui::pos2(p.x, p.y);
            viewport.contains(pos) && ctx.layer_id_at(pos).is_none_or(|l| l.order == egui::Order::Background)
        });

        let roots = drag_roots(world, selected);
        let active = selected
            .iter()
            .rev()
            .copied()
            .find(|e| roots.contains(e))
            .or(roots.last().copied());
        let mode = self.drag.as_ref().map_or(settings.mode, |d| d.mode);
        let frame = active.and_then(|e| GizmoFrame::new(world, &cam, size, e, mode, settings.space));
        let hot = match (&self.drag, &frame, pointer) {
            (Some(d), _, _) => Some(d.handle),
            (None, Some(f), Some(p)) if in_view && !camera_busy => f.hit(mode, p),
            _ => None,
        };
        if let Some(f) = &frame {
            let painter = ctx
                .layer_painter(egui::LayerId::new(
                    egui::Order::Background,
                    egui::Id::unique("space3d_gizmo"),
                ))
                .with_clip_rect(viewport);
            f.draw(&painter, mode, hot);
        }
        if hot.is_some() {
            ctx.set_cursor_icon(match self.drag {
                Some(_) => egui::CursorIcon::Grabbing,
                None => egui::CursorIcon::Grab,
            });
        }

        // Continue / finish a drag.
        if let Some(mut d) = self.drag.take() {
            d.targets.retain(|t| world.contains(t.entity));
            if d.targets.is_empty() {
                return out;
            }
            out.dragging = true;
            if down {
                if let Some(p) = pointer {
                    let snapping = settings.snap != (mods.ctrl || mods.command);
                    apply_drag(&mut d, world, p, snapping.then_some(*settings));
                }
                self.drag = Some(d);
            } else {
                self.drag = Some(d);
                self.finish(world, history);
            }
            return out;
        }

        if !(pressed && in_view) || camera_busy || mods.alt {
            return out;
        }
        let p = pointer.expect("in_view implies a pointer");
        // Start a gizmo drag?
        if let (Some(f), Some(handle)) = (&frame, hot) {
            let targets: Vec<DragTarget> = roots
                .iter()
                .filter_map(|&e| {
                    let id = ensure_stable_id(world, e)?;
                    let start = world.get::<&Transform>(e).map(|t| *t).unwrap_or_default();
                    let parent = world
                        .get::<&Parent>(e)
                        .ok()
                        .and_then(|p| world.get::<&GlobalTransform>(p.0).ok().map(|g| g.0));
                    Some(DragTarget {
                        entity: e,
                        id,
                        start,
                        parent,
                    })
                })
                .collect();
            if !targets.is_empty() {
                let i = match handle {
                    Handle::Axis(i) => i,
                    Handle::Center => 0,
                };
                self.drag = Some(GizmoDrag {
                    mode,
                    handle,
                    press: p,
                    o: f.o,
                    end: f.ends[i].unwrap_or(f.o + Vec2::X),
                    len: f.len,
                    axis: f.axes[i],
                    to_eye: cam.eye - f.origin,
                    prev: p,
                    angle: 0.0,
                    targets,
                });
                out.dragging = true;
                return out;
            }
        }
        out.pressed = true;
        out
    }
}

/// Set every target's transform for the pointer at `p` (`snap`: the settings to snap with).
fn apply_drag(d: &mut GizmoDrag, world: &mut World, p: Vec2, snap: Option<GizmoSettings>) {
    match d.mode {
        GizmoMode::Translate => {
            let mut amount = axis_drag_amount(d.press, p, d.o, d.end, d.len);
            if let Some(s) = snap {
                amount = snap_to(amount, s.translate_step);
            }
            let delta = d.axis * amount;
            for t in &d.targets {
                let local = t.parent.map_or(delta, |m| m.inverse().transform_vector3(delta));
                let mut next = t.start;
                next.translation += local;
                set_transform(world, t.entity, next);
            }
        }
        GizmoMode::Rotate => {
            let (a, b) = (d.prev - d.o, p - d.o);
            if a.length() > 1.0 && b.length() > 1.0 {
                d.angle += screen_angle(a, b);
                d.prev = p;
            }
            let mut angle = ring_rotation_angle(d.angle, d.axis, d.to_eye);
            if let Some(s) = snap {
                angle = snap_to(angle, s.rotate_step_deg.to_radians());
            }
            let q = Quat::from_axis_angle(d.axis, angle);
            for t in &d.targets {
                let pr = t.parent.map_or(Quat::IDENTITY, |m| m.to_scale_rotation_translation().1);
                let mut next = t.start;
                next.rotation = (pr.inverse() * q * pr * t.start.rotation).normalize();
                set_transform(world, t.entity, next);
            }
        }
        GizmoMode::Scale => {
            let factor = match d.handle {
                Handle::Axis(_) => 1.0 + axis_drag_amount(d.press, p, d.o, d.end, d.len) / d.len.max(1e-6),
                Handle::Center => 1.0 + ((p.x - d.press.x) - (p.y - d.press.y)) / 100.0,
            };
            let step = snap.map(|s| s.scale_step);
            for t in &d.targets {
                let mut next = t.start;
                let axes = match d.handle {
                    Handle::Axis(i) => i..i + 1,
                    Handle::Center => 0..3,
                };
                for i in axes {
                    next.scale[i] = scaled(t.start.scale[i], factor, step);
                }
                set_transform(world, t.entity, next);
            }
        }
    }
}

fn set_transform(world: &mut World, e: Entity, t: Transform) {
    if world.get::<&Transform>(e).map(|c| *c).ok() != Some(t) {
        let _ = world.insert_one(e, t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use space3d_core::{App, MeshData};

    #[test]
    fn ray_box_and_picking() {
        assert_eq!(
            ray_aabb(Vec3::new(0.0, 0.0, 5.0), Vec3::NEG_Z, Vec3::splat(-1.0), Vec3::ONE),
            Some(4.0)
        );
        assert_eq!(
            ray_aabb(Vec3::new(3.0, 0.0, 5.0), Vec3::NEG_Z, Vec3::splat(-1.0), Vec3::ONE),
            None
        );

        let mut app = App::new();
        let mut assets = RenderAssets::default();
        let cube = assets.add_mesh(MeshData::cube(1.0));
        let near = app.world.spawn((Transform::from_xyz(0.0, 0.0, 1.0), Mesh3d(cube)));
        let far = app.world.spawn((Transform::from_xyz(0.0, 0.0, -3.0), Mesh3d(cube)));
        let _hidden = app
            .world
            .spawn((Transform::from_xyz(0.0, 0.0, 3.0), Mesh3d(cube), Visibility::Hidden));
        let light = app
            .world
            .spawn((Transform::from_xyz(4.0, 0.0, 0.0), PointLight::default()));
        app.world
            .spawn((Transform::from_xyz(0.0, 0.0, 10.0), Camera3d::default()));
        app.step_ticks(1);
        let cam = primary_camera(&app.world, 1.0).unwrap();
        let (o, d) = cam.ray(Vec2::new(50.0, 50.0), Vec2::new(100.0, 100.0));
        assert!((d - Vec3::NEG_Z).length() < 1e-4);
        assert_eq!(pick(&app.world, Some(&assets), o, d).map(|p| p.0), Some(near));
        let _ = far;
        let (o, d) = (Vec3::new(4.0, 0.0, 10.0), Vec3::NEG_Z);
        assert_eq!(pick(&app.world, Some(&assets), o, d).map(|p| p.0), Some(light));
        let center = cam.project(Vec3::ZERO, Vec2::new(100.0, 100.0)).unwrap();
        assert!((center - Vec2::new(50.0, 50.0)).length() < 1e-3);
    }

    /// A viewport ray far from the origin: the direction is exact (the `f32` inverse of
    /// `proj * view` was off by degrees at 85 000 units) and the origin sits on the near plane.
    #[test]
    fn ray_far_from_the_origin() {
        let eye = Vec3::new(85_000.0, 0.0, 85_000.0);
        let rotation = space3d_core::glam::Quat::from_rotation_y(0.4);
        let cam = ViewCamera {
            view: Mat4::from_rotation_translation(rotation, eye).inverse(),
            proj: space3d_render::Projection::Perspective {
                fov_y: 1.0,
                near: 2.0,
                far: 300_000.0,
            }
            .matrix(1.0),
            eye,
        };
        let size = Vec2::new(100.0, 100.0);
        let (o, d) = cam.ray(Vec2::new(50.0, 50.0), size);
        assert!((d - rotation * Vec3::NEG_Z).length() < 1e-6, "{d}");
        assert!((o - (eye + d * 2.0)).length() < 0.05, "{o}");
        // A pixel off the axis: ndc (-0.8, 0.6), through tan(fov_y / 2).
        let (_, d) = cam.ray(Vec2::new(10.0, 20.0), size);
        let t = 0.5f32.tan();
        let expected = (rotation * Vec3::new(-0.8 * t, 0.6 * t, -1.0)).normalize();
        assert!((d - expected).length() < 1e-6, "{d} vs {expected}");
    }

    #[test]
    fn snapping() {
        assert_eq!(snap_to(0.74, 0.5), 0.5);
        assert_eq!(snap_to(0.76, 0.5), 1.0);
        assert_eq!(snap_to(-1.3, 0.5), -1.5);
        assert_eq!(snap_to(0.123, 0.0), 0.123);
        let deg = snap_to(22.0f32.to_radians(), 15f32.to_radians()).to_degrees();
        assert!((deg - 15.0).abs() < 1e-4, "{deg}");
        // Scale snaps the resulting value, never to zero.
        assert!((scaled(1.0, 1.37, Some(0.1)) - 1.4).abs() < 1e-6);
        assert!((scaled(1.0, 0.01, Some(0.1)) - 0.1).abs() < 1e-6);
        assert!((scaled(2.0, 1.5, None) - 3.0).abs() < 1e-6);
        assert!(scaled(1.0, -3.0, None) > 0.0);
    }

    #[test]
    fn screen_angles_and_ring_direction() {
        // Screen y is down: right → up is a counter-clockwise quarter turn.
        let a = screen_angle(Vec2::X, Vec2::new(0.0, -1.0));
        assert!((a - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        assert!((screen_angle(Vec2::X, Vec2::new(0.0, 1.0)) + std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        // Axis toward the viewer: screen CCW is a positive turn; away: negative.
        assert_eq!(ring_rotation_angle(0.5, Vec3::Z, Vec3::Z * 5.0), 0.5);
        assert_eq!(ring_rotation_angle(0.5, Vec3::Z, Vec3::NEG_Z), -0.5);
        // And that matches the right-hand rule on screen: +Z toward a camera looking down -Z,
        // rotating +X by a positive angle about +Z moves it up (counter-clockwise).
        let cam = ViewCamera {
            view: space3d_core::glam::camera::rh::view::look_at_mat4(Vec3::Z * 5.0, Vec3::ZERO, Vec3::Y),
            proj: space3d_render::Projection::Perspective {
                fov_y: 1.0,
                near: 0.1,
                far: 100.0,
            }
            .matrix(1.0),
            eye: Vec3::Z * 5.0,
        };
        let size = Vec2::splat(100.0);
        let o = cam.project(Vec3::ZERO, size).unwrap();
        let from = cam.project(Vec3::X, size).unwrap() - o;
        let to = cam.project(Quat::from_rotation_z(0.3) * Vec3::X, size).unwrap() - o;
        assert!((screen_angle(from, to) - 0.3).abs() < 1e-4);
    }

    #[test]
    fn axis_and_ring_hit_tests() {
        let (o, end) = (Vec2::new(50.0, 50.0), Vec2::new(90.0, 50.0));
        // 20 px along a 40 px axis of length 2 → 1 world unit; sideways motion ignored.
        let amount = axis_drag_amount(Vec2::new(60.0, 50.0), Vec2::new(80.0, 70.0), o, end, 2.0);
        assert!((amount - 1.0).abs() < 1e-5);
        assert!(dist_to_segment(Vec2::new(70.0, 53.0), o, end) < 3.5);
        let ring = ring_points(Vec3::ZERO, Vec3::Z, 2.0, 32);
        assert_eq!(ring.len(), 33);
        assert!(ring.iter().all(|p| (p.length() - 2.0).abs() < 1e-5 && p.z.abs() < 1e-6));
        let flat: Vec<Option<Vec2>> = ring.iter().map(|p| Some(p.truncate())).collect();
        assert!(dist_to_polyline(Vec2::new(0.0, 2.05), &flat) < 0.1);
        assert!(dist_to_polyline(Vec2::ZERO, &flat) > 1.9);
        // Points behind the camera break the line.
        assert_eq!(dist_to_polyline(Vec2::ZERO, &[Some(Vec2::ZERO), None]), f32::INFINITY);
    }

    #[test]
    fn selected_children_follow_their_selected_parent() {
        let mut w = World::new();
        let p = w.spawn((Transform::IDENTITY,));
        let c = w.spawn((Transform::IDENTITY, Parent(p)));
        let other = w.spawn((Transform::IDENTITY,));
        let internal = w.spawn((Transform::IDENTITY, EditorInternal));
        assert_eq!(drag_roots(&w, &[c, p, other, internal]), vec![p, other]);
        assert_eq!(drag_roots(&w, &[c]), vec![c]);
    }
}
