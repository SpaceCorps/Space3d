//! The editor's own orbit / fly camera ([`EditorCamera`]).
//!
//! While [`EditorCamera::enabled`], one [`EditorInternal`] camera entity renders the primary
//! target instead of the game's cameras: in `Stage::PostUpdate` (after transforms) every other
//! active primary-target camera is switched off, and `Stage::Last` switches them back on, so the
//! scene data (inspector, save) never sees the change.

use crate::viewport::{ViewCamera, primary_camera};
use space3d_core::glam::{EulerRot, Mat4, Quat, Vec2, Vec3};
use space3d_core::hecs::{Entity, World};
use space3d_core::{App, GlobalTransform, Resources, Stage, SystemCtx, Transform};
use space3d_editor_scene::components::EditorInternal;
use space3d_placement::Place;
use space3d_render::{Camera3d, Mesh3d, Projection, RenderAssets, RenderTarget, Renderer};
use std::f32::consts::FRAC_PI_2;

/// Render order of the editor camera: above game cameras, so it also wins in a frame rendered
/// outside the schedule (`render_to_image`), where the game cameras are still active.
pub const EDITOR_CAMERA_ORDER: i32 = 1_000_000;

/// Radians per point of mouse movement (orbit and fly look).
const LOOK_SPEED: f32 = 0.008;
const MAX_PITCH: f32 = 89f32.to_radians();
/// As near as zooming comes to the pivot; from there on it takes the pivot along.
const LEAST_DISTANCE: f32 = 0.2;
/// A finger that went so far (in points) turns the camera and does not tap.
const FINGER_TURNS: f32 = 6.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum CamDrag {
    Orbit,
    Pan,
    Fly,
}

/// The fingers on a touch screen, from the first that goes down to the last that is lifted.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Fingers {
    /// There are none, or what they do is not for the camera.
    #[default]
    None,
    /// One, that went down here.
    One { press: Vec2, turns: bool },
    /// There were two at a time. (The one that is left does nothing any more.)
    Two,
}

/// Editor camera state (resource inserted by `EditorPlugin`).
///
/// The view looks at `target` from `distance` away; `yaw` turns around +Y (0 looks along
/// -Z) and `pitch` up/down. Controls (inside the viewport, not over an egui window):
/// orbit = Alt + left drag or middle drag, pan = Shift + middle drag, zoom = scroll or pinch,
/// towards what is under the pointer, fly = hold the right button + WASD / QE (Shift = faster,
/// scroll = change the speed) and look with the mouse, `F` = frame the selection. On a touch screen
/// one finger orbits, two pan and zoom.
#[derive(Clone, Debug)]
pub struct EditorCamera {
    /// Render through the editor camera (`false`: the game's own camera).
    pub enabled: bool,
    /// Orbit pivot.
    pub target: Vec3,
    /// Rotation around +Y, radians.
    pub yaw: f32,
    /// Rotation up (+) / down (-), radians.
    pub pitch: f32,
    /// Distance from the eye to `target`.
    pub distance: f32,
    /// Fly speed, units per second.
    pub fly_speed: f32,
    /// Projection (copied from the game camera when first enabled).
    pub projection: Projection,
    /// Clear color (copied from the game camera when first enabled).
    pub clear_color: Option<space3d_core::glam::Vec4>,
    initialized: bool,
    entity: Option<Entity>,
    drag: Option<CamDrag>,
    fingers: Fingers,
    /// Game cameras switched off for this frame (restored in `Stage::Last`).
    switched_off: Vec<Entity>,
}

impl Default for EditorCamera {
    fn default() -> Self {
        Self {
            enabled: false,
            target: Vec3::ZERO,
            yaw: 0.0,
            pitch: -0.4,
            distance: 10.0,
            fly_speed: 5.0,
            projection: Projection::default(),
            clear_color: Camera3d::default().clear_color,
            initialized: false,
            entity: None,
            drag: None,
            fingers: Fingers::None,
            switched_off: Vec::new(),
        }
    }
}

/// View rotation for `yaw` / `pitch` (no roll).
pub fn orbit_rotation(yaw: f32, pitch: f32) -> Quat {
    Quat::from_euler(EulerRot::YXZ, yaw, pitch, 0.0)
}

/// `(yaw, pitch)` of a view direction (inverse of [`orbit_rotation`] for roll-free views).
pub fn yaw_pitch_of(forward: Vec3) -> (f32, f32) {
    let f = forward.normalize_or(Vec3::NEG_Z);
    (f32::atan2(-f.x, -f.z), f.y.clamp(-1.0, 1.0).asin())
}

/// Orbit distance that fits a sphere of `radius` in a vertical field of view `fov_y`.
pub fn frame_distance(radius: f32, fov_y: f32) -> f32 {
    radius.max(0.05) / (fov_y * 0.5).sin().max(1e-3) * 1.1
}

impl EditorCamera {
    /// View rotation.
    pub fn rotation(&self) -> Quat {
        orbit_rotation(self.yaw, self.pitch)
    }

    /// View direction.
    pub fn forward(&self) -> Vec3 {
        self.rotation() * Vec3::NEG_Z
    }

    /// Eye position.
    pub fn eye(&self) -> Vec3 {
        self.target - self.forward() * self.distance
    }

    /// The camera's transform.
    pub fn transform(&self) -> Transform {
        Transform {
            translation: self.eye(),
            rotation: self.rotation(),
            scale: Vec3::ONE,
        }
    }

    /// View + projection for an `aspect` screen.
    pub fn view_camera(&self, aspect: f32) -> ViewCamera {
        let eye = self.eye();
        ViewCamera {
            view: Mat4::from_rotation_translation(self.rotation(), eye).inverse(),
            proj: self.projection.matrix(aspect),
            eye,
        }
    }

    /// Whether a fly gesture (right button held) is in progress: WASD / QE belong to the camera.
    pub fn is_flying(&self) -> bool {
        self.drag == Some(CamDrag::Fly)
    }

    /// Whether a camera gesture (orbit / pan / fly, or fingers that move it) is in progress.
    pub fn is_dragging(&self) -> bool {
        self.drag.is_some() || self.has_two_fingers() || matches!(self.fingers, Fingers::One { turns: true, .. })
    }

    /// Whether two fingers move the camera, or did and one of them is still down.
    #[doc(hidden)]
    pub fn has_two_fingers(&self) -> bool {
        self.fingers == Fingers::Two
    }

    /// The finger that went down moves something else.
    #[doc(hidden)]
    pub fn leave_the_finger(&mut self) {
        if !self.has_two_fingers() {
            self.fingers = Fingers::None;
        }
    }

    /// The editor camera entity, once spawned.
    pub fn entity(&self) -> Option<Entity> {
        self.entity
    }

    /// Point the view from `eye` along `forward`, keeping the orbit pivot `distance` ahead.
    pub fn look_from(&mut self, eye: Vec3, forward: Vec3, distance: f32) {
        let (yaw, pitch) = yaw_pitch_of(forward);
        self.yaw = yaw;
        self.pitch = pitch.clamp(-MAX_PITCH, MAX_PITCH);
        self.distance = distance.max(0.05);
        self.target = eye + self.forward() * self.distance;
    }

    /// Take the game camera's view (once), so enabling the editor camera does not jump.
    pub fn init_from_world(&mut self, world: &World) {
        if self.initialized {
            return;
        }
        self.initialized = true;
        let game = world
            .query::<(&Camera3d, &GlobalTransform)>()
            .without::<&EditorInternal>()
            .iter()
            .filter(|(c, _)| c.active && c.target == RenderTarget::Primary)
            .min_by_key(|(c, _)| c.order)
            .map(|(c, g)| (*c, g.0));
        let Some((cam, m)) = game else { return };
        let (_, rotation, eye) = m.to_scale_rotation_translation();
        let forward = rotation * Vec3::NEG_Z;
        // Pivot where the view passes the world origin (a typical look-at), else 5 ahead.
        let along = (-eye).dot(forward);
        self.look_from(eye, forward, if along > 0.5 { along } else { 5.0 });
        self.projection = cam.projection;
        self.clear_color = cam.clear_color;
    }

    /// The camera is placed by someone else: enabling it does not take the game camera's view.
    #[doc(hidden)]
    pub fn keep_view(&mut self) {
        self.initialized = true;
    }

    /// Frame `center` / `radius` (keeps the view direction). Nothing happens when they are not
    /// finite.
    pub fn focus(&mut self, center: Vec3, radius: f32) {
        if !center.is_finite() || !radius.is_finite() {
            return;
        }
        self.target = center;
        match &mut self.projection {
            Projection::Perspective { fov_y, .. } => self.distance = frame_distance(radius, *fov_y),
            Projection::Orthographic { height, .. } => {
                *height = radius.max(0.05) * 2.2;
                self.distance = self.distance.max(radius * 2.0);
            }
            // XR eye frusta: frame by the vertical field of view.
            Projection::Asymmetric { up, down, .. } => self.distance = frame_distance(radius, (*up - *down).abs()),
        }
    }

    /// World units per screen point at the pivot (pan follows the pointer).
    fn units_per_point(&self, view_height: f32) -> f32 {
        let h = match self.projection {
            Projection::Perspective { fov_y, .. } => 2.0 * (fov_y * 0.5).tan() * self.distance,
            Projection::Orthographic { height, .. } => height,
            Projection::Asymmetric { up, down, .. } => (up.tan() - down.tan()) * self.distance,
        };
        h / view_height.max(1.0)
    }

    /// Look at the pivot from the side that `out` (an axis) points to.
    #[doc(hidden)]
    pub fn look_from_side(&mut self, out: Vec3) {
        (self.yaw, self.pitch) = if out.y.abs() > 0.5 {
            (0.0, -out.y.signum() * FRAC_PI_2)
        } else {
            (f32::atan2(out.x, out.z), 0.0)
        };
    }

    /// Everything is `factor` times as far away, and what is at `pointer` (in points of a `screen`)
    /// stays there.
    fn zoom(&mut self, factor: f32, pointer: Vec2, screen: Vec2) {
        let (_, dir) = self.view_camera(screen.x / screen.y.max(1.0)).ray(pointer, screen);
        let (eye, forward) = (self.eye(), self.forward());
        let before = self.distance;
        self.distance = (before * factor).clamp(LEAST_DISTANCE.min(before), 1.0e5);
        let (fixed, factor) = match &mut self.projection {
            Projection::Orthographic { height, .. } => {
                let was = *height;
                *height = (was * factor).clamp(0.01, 1.0e5);
                let per_point = was / screen.y.max(1.0);
                let off = (pointer - screen * 0.5) * per_point;
                let turned = orbit_rotation(self.yaw, self.pitch);
                (self.target + turned * Vec3::new(off.x, -off.y, 0.0), *height / was)
            }
            _ => {
                let along = dir.dot(forward);
                if !dir.is_finite() || along < 0.05 {
                    return;
                }
                (eye + dir * (before / along), self.distance / before)
            }
        };
        self.target = fixed + (self.target - fixed) * factor;
        if factor >= 1.0 - 1e-6 && self.distance < before * 1.0001 && self.distance <= LEAST_DISTANCE {
            // As near as it gets: go on through.
            self.target += forward * LEAST_DISTANCE;
        }
    }

    /// What fingers do in this frame. `in_view`: whether a point is on the view and nothing over it.
    fn follow_fingers(&mut self, ctx: &egui::Context, view_height: f32, in_view: impl Fn(Option<egui::Pos2>) -> bool) {
        let (touching, two, pressed, at, delta) = ctx.input(|i| {
            (
                i.any_touches(),
                i.multi_touch(),
                i.pointer.primary_pressed(),
                i.pointer.latest_pos(),
                i.pointer.delta(),
            )
        });
        let point = |at: egui::Pos2| Vec2::new(at.x, at.y);
        if !touching {
            self.fingers = Fingers::None;
        } else if let Some(two) = two {
            if !self.has_two_fingers() && !in_view(Some(two.center_pos)) {
                return;
            }
            self.fingers = Fingers::Two;
            self.drag = None;
            self.pan(Vec2::new(two.translation_delta.x, two.translation_delta.y), view_height);
            if two.zoom_delta > 0.0 && two.zoom_delta.is_finite() && two.zoom_delta != 1.0 {
                let screen = ctx.content_rect().size();
                self.zoom(
                    two.zoom_delta.recip(),
                    point(two.center_pos),
                    Vec2::new(screen.x, screen.y),
                );
            }
        } else if pressed && in_view(at) {
            if let Some(at) = at {
                self.fingers = Fingers::One {
                    press: point(at),
                    turns: false,
                };
            }
        } else if let (Fingers::One { press, turns }, Some(at)) = (self.fingers, at) {
            let turns = turns || press.distance(point(at)) > FINGER_TURNS;
            self.fingers = Fingers::One { press, turns };
            if turns {
                self.turn(Vec2::new(delta.x, delta.y));
            }
        }
    }

    /// Slide the view by `delta` points: what is at the pivot follows the pointer.
    fn pan(&mut self, delta: Vec2, view_height: f32) {
        let k = self.units_per_point(view_height);
        let r = self.rotation();
        self.target += (r * Vec3::NEG_X * delta.x + r * Vec3::Y * delta.y) * k;
    }

    fn turn(&mut self, delta: Vec2) {
        self.yaw -= delta.x * LOOK_SPEED;
        self.pitch = (self.pitch - delta.y * LOOK_SPEED).clamp(-MAX_PITCH, MAX_PITCH);
    }

    /// Orbit / pan / zoom / fly / focus input for this frame (`Stage::Update`, the editor UI
    /// system). `viewport` is the 3D view's rect in points; `selected` the selection.
    pub fn handle_input(
        &mut self,
        ctx: &egui::Context,
        viewport: egui::Rect,
        world: &World,
        assets: Option<&RenderAssets>,
        selected: &[Entity],
    ) {
        if !self.enabled {
            self.drag = None;
            self.fingers = Fingers::None;
            return;
        }
        self.init_from_world(world);
        let in_view = |pos: Option<egui::Pos2>| {
            pos.is_some_and(|pos| {
                viewport.contains(pos) && ctx.layer_id_at(pos).is_none_or(|l| l.order == egui::Order::Background)
            })
        };
        self.follow_fingers(ctx, viewport.height(), in_view);
        let input = ctx.input(|i| {
            (
                i.pointer.hover_pos(),
                i.pointer.delta(),
                i.pointer.button_pressed(egui::PointerButton::Primary),
                i.pointer.button_pressed(egui::PointerButton::Middle),
                i.pointer.button_pressed(egui::PointerButton::Secondary),
                i.pointer.primary_down(),
                i.pointer.middle_down(),
                i.pointer.secondary_down(),
                i.modifiers,
                Wheel::of(&i.events),
                i.stable_dt.clamp(0.0, 0.1),
            )
        });
        let (hover, delta, p_pressed, m_pressed, s_pressed, p_down, m_down, s_down, mods, wheel, dt) = input;
        let delta = Vec2::new(delta.x, delta.y);
        let over = in_view(hover);

        // Start / end gestures.
        if self.drag.is_none() && over {
            if s_pressed {
                self.drag = Some(CamDrag::Fly);
            } else if m_pressed {
                self.drag = Some(if mods.shift { CamDrag::Pan } else { CamDrag::Orbit });
            } else if p_pressed && mods.alt {
                self.drag = Some(CamDrag::Orbit);
            }
        }
        let held = match self.drag {
            Some(CamDrag::Fly) => s_down,
            Some(CamDrag::Pan) => m_down,
            Some(CamDrag::Orbit) => m_down || p_down,
            None => false,
        };
        if !held {
            self.drag = None;
        }

        match self.drag {
            Some(CamDrag::Orbit) => self.turn(delta),
            Some(CamDrag::Pan) => self.pan(delta, viewport.height()),
            Some(CamDrag::Fly) => {
                let eye = self.eye();
                self.turn(delta);
                let r = self.rotation();
                let keys = ctx.input(|i| {
                    use egui::Key;
                    let k = |key| if i.key_down(key) { 1.0 } else { 0.0 };
                    Vec3::new(k(Key::D) - k(Key::A), k(Key::E) - k(Key::Q), k(Key::S) - k(Key::W))
                });
                let speed = self.fly_speed * if mods.shift { 3.0 } else { 1.0 };
                let step = r * Vec3::new(keys.x, 0.0, keys.z) + Vec3::Y * keys.y;
                let eye = eye + step.normalize_or_zero() * speed * dt;
                self.target = eye + self.forward() * self.distance;
            }
            None => {}
        }

        // Zoom, or the speed of flying.
        if self.is_flying() {
            self.fly_speed = (self.fly_speed * wheel.0.exp()).clamp(0.05, 1.0e4);
        } else if let Some(pos) = hover.filter(|_| over && wheel.0 != 0.0) {
            let screen = ctx.content_rect().size();
            self.zoom((-wheel.0).exp(), Vec2::new(pos.x, pos.y), Vec2::new(screen.x, screen.y));
        }
        if matches!(self.drag, Some(CamDrag::Orbit | CamDrag::Pan)) {
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        }

        // Focus.
        if !self.is_flying()
            && !ctx.egui_wants_keyboard_input()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F))
            && let Some((center, radius)) = selection_bounds(world, assets, selected)
        {
            self.focus(center, radius);
        }
    }
}

/// How much nearer the wheel, or two fingers on a trackpad, want to be in this frame: the logarithm of
/// the factor.
struct Wheel(f32);

impl Wheel {
    /// For each point that the wheel or two fingers scroll (a line is 40 points).
    const SCROLL: f32 = 0.002;
    /// The same for two fingers that spread: a browser tells that as a wheel with Ctrl, in small
    /// steps.
    const PINCH: f32 = 0.01;
    /// One event does not do more than this (Ctrl with a real wheel comes in large steps).
    const MOST: f32 = 0.3;

    fn of(events: &[egui::Event]) -> Self {
        let each = events.iter().filter_map(|e| match e {
            egui::Event::MouseWheel {
                unit, delta, modifiers, ..
            } => {
                let points = match unit {
                    egui::MouseWheelUnit::Point => delta.y,
                    egui::MouseWheelUnit::Line => delta.y * 40.0,
                    egui::MouseWheelUnit::Page => delta.y * 400.0,
                };
                let speed = if modifiers.ctrl { Self::PINCH } else { Self::SCROLL };
                Some((points * speed).clamp(-Self::MOST, Self::MOST))
            }
            egui::Event::Zoom(factor) if *factor > 0.0 => Some(factor.ln()),
            _ => None,
        });
        Self(each.filter(|nearer| nearer.is_finite()).sum())
    }
}

/// World-space bounding sphere of `selected`: mesh AABBs, or a 1-unit sphere around entities
/// without a mesh. What is nowhere (positions that are not finite) does not count.
pub fn selection_bounds(world: &World, assets: Option<&RenderAssets>, selected: &[Entity]) -> Option<(Vec3, f32)> {
    let mut lo = Vec3::splat(f32::INFINITY);
    let mut hi = Vec3::splat(f32::NEG_INFINITY);
    let mut take = |min: Vec3, max: Vec3| {
        if min.is_finite() && max.is_finite() {
            lo = lo.min(min);
            hi = hi.max(max);
        }
    };
    for &e in selected {
        // (Its `GlobalTransform` is as old as the last frame, and what is new has none.)
        let g = if world.satisfies::<&Transform>(e) {
            Place::of(world, e).matrix
        } else if let Ok(g) = world.get::<&GlobalTransform>(e) {
            g.0
        } else {
            continue;
        };
        let aabb = world
            .get::<&Mesh3d>(e)
            .ok()
            .and_then(|m| assets.and_then(|a| a.mesh_aabb(m.0)));
        match aabb {
            Some(b) => {
                for i in 0..8 {
                    let c = Vec3::new(
                        if i & 1 == 0 { b.min.x } else { b.max.x },
                        if i & 2 == 0 { b.min.y } else { b.max.y },
                        if i & 4 == 0 { b.min.z } else { b.max.z },
                    );
                    let p = g.transform_point3(c);
                    take(p, p);
                }
            }
            None => {
                let p = g.w_axis.truncate();
                take(p - Vec3::ONE, p + Vec3::ONE);
            }
        }
    }
    (lo.x <= hi.x).then(|| ((lo + hi) * 0.5, ((hi - lo) * 0.5).length()))
}

/// Width by height of what is drawn to.
#[doc(hidden)]
pub fn screen_aspect(resources: &Resources) -> f32 {
    let size = resources.get::<Renderer>().map(Renderer::size);
    size.map_or(16.0 / 9.0, |(w, h)| w as f32 / h.max(1) as f32)
}

/// The camera the viewport shows: the editor camera while enabled, else [`primary_camera`].
pub fn shown_camera(world: &World, editor: Option<&EditorCamera>, aspect: f32) -> Option<ViewCamera> {
    match editor {
        Some(c) if c.enabled => Some(c.view_camera(aspect)),
        _ => primary_camera(world, aspect),
    }
}

/// Spawn the editor camera entity if needed; returns it.
fn ensure_entity(cam: &mut EditorCamera, world: &mut World) -> Entity {
    if let Some(e) = cam.entity.filter(|&e| world.contains(e)) {
        // Lost when a game cleared the world and Stop brought it back.
        if !world.satisfies::<&EditorInternal>(e) {
            let _ = world.insert_one(e, EditorInternal);
        }
        return e;
    }
    let e = world.spawn((
        EditorInternal,
        Transform::IDENTITY,
        GlobalTransform::default(),
        Camera3d {
            order: EDITOR_CAMERA_ORDER,
            active: false,
            ..Default::default()
        },
    ));
    cam.entity = Some(e);
    e
}

/// `Stage::PostUpdate`: place the editor camera and switch the game cameras off for the frame.
fn editor_camera_post_update(sys: &mut SystemCtx) {
    let Some(cam) = sys.resources.get_mut::<EditorCamera>() else {
        return;
    };
    let world = &mut *sys.world;
    let e = ensure_entity(cam, world);
    if cam.enabled {
        cam.init_from_world(world);
        let t = cam.transform();
        let _ = world.insert(e, (t, GlobalTransform(t.matrix())));
        if let Ok(mut c) = world.get::<&mut Camera3d>(e) {
            c.active = true;
            c.projection = cam.projection;
            c.clear_color = cam.clear_color;
            c.target = RenderTarget::Primary;
            c.order = EDITOR_CAMERA_ORDER;
        }
        cam.switched_off.clear();
        for (other, c) in world
            .query_mut::<(Entity, &mut Camera3d)>()
            .without::<&EditorInternal>()
        {
            if c.active && c.target == RenderTarget::Primary {
                c.active = false;
                cam.switched_off.push(other);
            }
        }
    } else if let Ok(mut c) = world.get::<&mut Camera3d>(e) {
        c.active = false;
    }
}

/// `Stage::Last`: switch the game cameras back on.
fn editor_camera_last(sys: &mut SystemCtx) {
    let Some(cam) = sys.resources.get_mut::<EditorCamera>() else {
        return;
    };
    for e in cam.switched_off.drain(..) {
        if let Ok(mut c) = sys.world.get::<&mut Camera3d>(e) {
            c.active = true;
        }
    }
}

/// Camera input from the editor UI system (needs the world, render assets and the camera).
#[doc(hidden)]
pub fn editor_camera_input(ctx: &egui::Context, viewport: egui::Rect, sys: &mut SystemCtx, selected: &[Entity]) {
    let Some(mut cam) = sys.resources.remove::<EditorCamera>() else {
        return;
    };
    cam.handle_input(ctx, viewport, sys.world, sys.resources.get::<RenderAssets>(), selected);
    sys.resources.insert(cam);
}

/// Insert [`EditorCamera`] and register its systems.
pub(crate) fn add_editor_camera(app: &mut App) {
    app.init_resource::<EditorCamera>();
    app.add_system_named(Stage::PostUpdate, "editor::camera", editor_camera_post_update);
    app.add_system_named(Stage::Last, "editor::camera_restore", editor_camera_last);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yaw_pitch_round_trip() {
        for (yaw, pitch) in [(0.0, 0.0), (1.0, -0.5), (-2.5, 1.2), (3.0, 0.3)] {
            let f = orbit_rotation(yaw, pitch) * Vec3::NEG_Z;
            let (y, p) = yaw_pitch_of(f);
            assert!(
                (orbit_rotation(y, p) * Vec3::NEG_Z - f).length() < 1e-5,
                "{yaw} {pitch}"
            );
        }
        assert!((orbit_rotation(0.0, 0.0) * Vec3::NEG_Z - Vec3::NEG_Z).length() < 1e-6);
    }

    #[test]
    fn init_keeps_the_game_view() {
        let mut world = World::new();
        let t = Transform::from_xyz(3.0, 2.0, 6.0).looking_at(Vec3::ZERO, Vec3::Y);
        world.spawn((t, GlobalTransform(t.matrix()), Camera3d::default()));
        let mut cam = EditorCamera::default();
        cam.init_from_world(&world);
        assert!((cam.eye() - t.translation).length() < 1e-4, "{}", cam.eye());
        assert!(
            cam.target.length() < 1e-4,
            "pivot at the looked-at origin: {}",
            cam.target
        );
        let game = primary_camera(&world, 1.5).unwrap();
        let ours = cam.view_camera(1.5);
        assert!(game.view_proj().abs_diff_eq(ours.view_proj(), 1e-4));
    }

    #[test]
    fn focus_fits_the_sphere() {
        let mut cam = EditorCamera::default();
        cam.focus(Vec3::new(1.0, 2.0, 3.0), 2.0);
        assert_eq!(cam.target, Vec3::new(1.0, 2.0, 3.0));
        let fov = 60f32.to_radians();
        // The sphere's silhouette fits the vertical field of view.
        assert!((2.0 / cam.distance).asin() < fov * 0.5);
        assert!((cam.distance - frame_distance(2.0, fov)).abs() < 1e-5);
    }

    #[test]
    fn bounds_of_meshes_and_empties() {
        let mut world = World::new();
        let mut assets = RenderAssets::default();
        let cube = assets.add_mesh(space3d_core::MeshData::cube(2.0));
        let m = Transform::from_xyz(4.0, 0.0, 0.0).matrix();
        let a = world.spawn((GlobalTransform(m), Mesh3d(cube)));
        let b = world.spawn((GlobalTransform(Mat4::IDENTITY),));
        let (c, r) = selection_bounds(&world, Some(&assets), &[a]).unwrap();
        assert!((c - Vec3::new(4.0, 0.0, 0.0)).length() < 1e-5);
        assert!((r - 3f32.sqrt()).abs() < 1e-4);
        let (c, _) = selection_bounds(&world, Some(&assets), &[a, b]).unwrap();
        assert!((c - Vec3::new(2.0, 0.0, 0.0)).length() < 1e-4, "{c}");
        assert!(selection_bounds(&world, None, &[]).is_none());
    }
}
