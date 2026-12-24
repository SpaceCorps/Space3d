//! What a framed editor shows of the scene ([`View`]): where its camera stands when a scene is opened
//! and something is added, how far it sees, and the grid on the ground.

use crate::camera::{EditorCamera, screen_aspect, selection_bounds};
use crate::components::{EditorInternal, MeshSource};
use space3d_core::glam::Vec3;
use space3d_core::hecs::{Entity, World};
use space3d_core::{SystemCtx, Transform};
use space3d_editor_protocol::Axis;
use space3d_ground_grid::GroundGrid;
use space3d_level_assets::LevelAssets;
use space3d_placement::Place;
use space3d_render::{
    Camera3d, DirectionalLight, Mesh3d, PointLight, Projection, RenderAssets, RenderTarget, Visibility,
};
use space3d_view_fit::{Fit, Lens, fit, sees};

/// From where a scene is first looked at: from the front, a little to the right and above.
const FIRST_LOOK: (f32, f32) = (0.6, -0.55);
/// How much of the view stays empty around everything.
const MARGIN: f32 = 0.12;
/// As near as the camera comes by itself.
const LEAST_DISTANCE: f32 = 2.0;
/// How far away it looks at an empty scene.
const EMPTY_DISTANCE: f32 = 12.0;
/// What was added is well in view with so much of the view empty around it.
const WELL_IN_VIEW: f32 = 0.06;
/// When it is not, the camera goes to where so much is empty: what is beside it can be seen too.
const AROUND_NEW: f32 = 0.5;

/// The view of a framed editor.
#[derive(Debug)]
pub(super) struct View {
    /// The grid is wanted.
    pub(super) grid: bool,
    ground: GroundGrid,
    /// The camera stands where it was put when the scene was opened. What it was put there by may
    /// change: a frame of a page often gets its real size later.
    unfinished: Option<Unfinished>,
    /// A model that was added and is not there yet.
    arriving: Option<Arriving>,
}

/// So many frames later the models of a scene are at least asked for.
const ASKED: u32 = 2;

#[derive(Debug)]
struct Unfinished {
    /// Where the camera stood then.
    stand: [f32; 6],
    aspect: f32,
    /// Models were on their way.
    models: bool,
    frames: u32,
}

#[derive(Debug)]
struct Arriving {
    model: Entity,
    dropped: bool,
    /// Where the camera stood when it was added.
    stand: [f32; 6],
}

impl Default for View {
    fn default() -> Self {
        Self {
            grid: true,
            ground: GroundGrid::default(),
            unfinished: None,
            arriving: None,
        }
    }
}

impl View {
    /// Look at a scene that was opened just now.
    pub(super) fn open(&mut self, sys: &mut SystemCtx) {
        if let Some(camera) = sys.resources.get_mut::<EditorCamera>() {
            camera.keep_view();
            (camera.yaw, camera.pitch) = FIRST_LOOK;
        }
        frame_all(sys);
        let models = sys.world.query::<&MeshSource>().iter().any(|s| s.file_path().is_some());
        let aspect = screen_aspect(sys.resources);
        let camera = sys.resources.get::<EditorCamera>();
        self.unfinished = camera.map(|camera| Unfinished {
            stand: stand(camera),
            aspect,
            models,
            frames: 0,
        });
    }

    /// Something was added: it can be seen well, or the camera goes to where it can. `dropped`: the
    /// person said where in the view, and has seen that place.
    pub(super) fn show(&mut self, sys: &mut SystemCtx, new: Entity, dropped: bool) {
        let is_model = sys
            .world
            .get::<&MeshSource>(new)
            .is_ok_and(|source| source.file_path().is_some());
        let camera = sys.resources.get::<EditorCamera>();
        self.arriving = camera.filter(|_| is_model).map(|camera| Arriving {
            model: new,
            dropped,
            stand: stand(camera),
        });
        if !is_model {
            bring_into_view(sys, new, dropped);
        }
    }

    /// The same for a model once its size is known, unless the person looks elsewhere already.
    fn arrive(&mut self, sys: &mut SystemCtx) {
        let Some(new) = self.arriving.take() else { return };
        let camera = sys.resources.get::<EditorCamera>();
        if !sys.world.contains(new.model) || camera.is_none_or(|camera| stand(camera) != new.stand) {
            return;
        }
        if sys.world.satisfies::<&Mesh3d>(new.model) {
            bring_into_view(sys, new.model, new.dropped);
        } else {
            self.arriving = Some(new);
        }
    }

    /// Look at everything again once its models are there and whenever the frame gets another size,
    /// unless the person looks elsewhere already.
    fn finish(&mut self, sys: &mut SystemCtx) {
        let Some(mut unfinished) = self.unfinished.take() else {
            return;
        };
        let camera = sys.resources.get::<EditorCamera>();
        if camera.is_none_or(|camera| stand(camera) != unfinished.stand) {
            return;
        }
        unfinished.frames = unfinished.frames.saturating_add(1);
        let busy = sys.resources.get::<LevelAssets>().is_some_and(LevelAssets::is_loading);
        let arrived = unfinished.models && unfinished.frames >= ASKED && !busy;
        let aspect = screen_aspect(sys.resources);
        if arrived || aspect != unfinished.aspect {
            frame_all(sys);
            unfinished.aspect = aspect;
            unfinished.models &= !arrived;
            if let Some(camera) = sys.resources.get::<EditorCamera>() {
                unfinished.stand = stand(camera);
            }
        }
        self.unfinished = Some(unfinished);
    }

    /// Every frame, after what the page asked for: the camera sees near and far enough, on the
    /// background that the scene's own camera has, and the grid is there while the scene is edited.
    pub(super) fn update(&mut self, sys: &mut SystemCtx, playing: bool) {
        if !playing {
            self.finish(sys);
            self.arrive(sys);
        }
        let background = background(sys.world);
        let mut eye = None;
        if let Some(camera) = sys.resources.get_mut::<EditorCamera>() {
            see_far_enough(camera);
            if !playing {
                camera.clear_color = background;
            }
            eye = (self.grid && !playing && camera.enabled).then(|| camera.eye());
        }
        if let Some(assets) = sys.resources.get_mut::<RenderAssets>()
            && let Some(grid) = self.ground.show(sys.world, assets, eye)
            && !sys.world.satisfies::<&EditorInternal>(grid)
        {
            let _ = sys.world.insert_one(grid, EditorInternal);
        }
    }
}

fn stand(camera: &EditorCamera) -> [f32; 6] {
    let [x, y, z] = camera.target.to_array();
    [x, y, z, camera.yaw, camera.pitch, camera.distance]
}

/// What the scene's camera shows where nothing is.
fn background(world: &World) -> Option<space3d_core::glam::Vec4> {
    let mut cameras = world.query::<&Camera3d>().without::<&EditorInternal>();
    let first = cameras
        .iter()
        .filter(|c| c.active && c.target == RenderTarget::Primary)
        .min_by_key(|c| c.order);
    first.and_then(|c| c.clear_color).or(Camera3d::default().clear_color)
}

fn see_far_enough(camera: &mut EditorCamera) {
    let (distance, away) = (camera.distance, camera.eye().length());
    let (Projection::Perspective { near, far, .. }
    | Projection::Orthographic { near, far, .. }
    | Projection::Asymmetric { near, far, .. }) = &mut camera.projection;
    *near = (distance * 0.01).clamp(0.01, 0.1);
    *far = (distance * 20.0).max(away * 4.0).clamp(1000.0, 1.0e7);
}

/// Turn the camera so that all of the scene is in view, from the side that it looks from.
pub(super) fn frame_all(sys: &mut SystemCtx) {
    let aspect = screen_aspect(sys.resources);
    let Some(mut camera) = sys.resources.remove::<EditorCamera>() else {
        return;
    };
    let points = everything(sys.world, sys.resources.get::<RenderAssets>());
    if !look_at(&mut camera, points, aspect, MARGIN) {
        camera.target = Vec3::ZERO;
        camera.distance = EMPTY_DISTANCE;
    }
    // Through a small room it flies slower than over a city.
    camera.fly_speed = (camera.distance * 0.6).clamp(1.0, 1000.0);
    sys.resources.insert(camera);
}

/// Turn the camera to where all the points are in view. `false`: there are none.
fn look_at(camera: &mut EditorCamera, points: Vec<Vec3>, aspect: f32, margin: f32) -> bool {
    let Some(found) = fit(points, camera.rotation(), lens(&camera.projection, aspect), margin) else {
        return false;
    };
    camera.target = found.target;
    camera.distance = found.distance.clamp(LEAST_DISTANCE, 1.0e5);
    if let Projection::Orthographic { height, .. } = &mut camera.projection {
        *height = found.height.clamp(LEAST_DISTANCE, 1.0e5);
    }
    true
}

/// Unless all of `new` can be seen well, look at it, from the side that the camera looks from. One that
/// was `dropped` where the person pointed may be cut off by the edge of the view, but not fill it.
fn bring_into_view(sys: &mut SystemCtx, new: Entity, dropped: bool) {
    let aspect = screen_aspect(sys.resources);
    let Some(mut camera) = sys.resources.remove::<EditorCamera>() else {
        return;
    };
    if camera.enabled {
        let (itself, with_room) = match box_of(sys.world, sys.resources.get::<RenderAssets>(), new) {
            Some(corners) => (corners, corners),
            None => {
                // Its icon, and as much around it as F shows.
                let at = Place::of(sys.world, new).matrix.w_axis.truncate();
                let around = |size: f32| corners(at - Vec3::splat(size), at + Vec3::splat(size));
                (around(0.2), around(1.0))
            }
        };
        let height = match camera.projection {
            Projection::Orthographic { height, .. } => height,
            _ => 0.0,
        };
        let stands = Fit {
            target: camera.target,
            distance: camera.distance,
            height,
        };
        let (rotation, lens) = (camera.rotation(), lens(&camera.projection, aspect));
        let is_fine = match fit(itself, rotation, lens, 0.0).filter(|_| dropped) {
            // As far away as all of it would need, if it were in the middle.
            Some(needs) => match lens {
                Lens::Perspective { .. } => {
                    (needs.target - camera.eye()).dot(camera.forward()) >= needs.distance.max(LEAST_DISTANCE * 0.5)
                }
                Lens::Flat { .. } => height >= needs.height,
            },
            None => sees(itself, &stands, rotation, lens, WELL_IN_VIEW),
        };
        if !is_fine {
            look_at(&mut camera, with_room.to_vec(), aspect, AROUND_NEW);
        }
    }
    sys.resources.insert(camera);
}

/// The corners of the box around the shape that something has.
fn box_of(world: &World, assets: Option<&RenderAssets>, e: Entity) -> Option<[Vec3; 8]> {
    let mesh = world.get::<&Mesh3d>(e).ok()?.0;
    let aabb = assets?.mesh_aabb(mesh)?;
    let place = Place::of(world, e).matrix;
    Some(corners(aabb.min, aabb.max).map(|corner| place.transform_point3(corner)))
}

fn lens(projection: &Projection, aspect: f32) -> Lens {
    match projection {
        Projection::Perspective { fov_y, .. } => {
            let up = (fov_y * 0.5).tan();
            Lens::Perspective {
                across: up * aspect,
                up,
            }
        }
        Projection::Orthographic { .. } => Lens::Flat { aspect },
        Projection::Asymmetric {
            left, right, up, down, ..
        } => Lens::Perspective {
            across: ((right.tan() - left.tan()) * 0.5).abs(),
            up: ((up.tan() - down.tan()) * 0.5).abs(),
        },
    }
}

/// The corners of all that can be seen. Without any: around what there is else, and then the lights
/// and cameras count too.
fn everything(world: &World, assets: Option<&RenderAssets>) -> Vec<Vec3> {
    let mut points = Vec::new();
    let mut seen = world
        .query::<(Entity, Option<&Visibility>)>()
        .with::<&Mesh3d>()
        .without::<&EditorInternal>();
    for (e, visibility) in seen.iter() {
        if visibility != Some(&Visibility::Hidden) {
            points.extend(box_of(world, assets, e).into_iter().flatten());
        }
    }
    if points.is_empty() {
        points = around(world, |e| {
            !world.satisfies::<&Camera3d>(e)
                && !world.satisfies::<&DirectionalLight>(e)
                && !world.satisfies::<&PointLight>(e)
        });
    }
    if points.is_empty() {
        points = around(world, |_| true);
    }
    points
}

/// A box of two units around each of the entities that count.
fn around(world: &World, counts: impl Fn(Entity) -> bool) -> Vec<Vec3> {
    let mut entities = world.query::<(Entity, &Transform)>().without::<&EditorInternal>();
    let counted = entities.iter().map(|(e, _)| e).filter(|&e| counts(e));
    let middles = counted.map(|e| Place::of(world, e).matrix.w_axis.truncate());
    middles.flat_map(|p| corners(p - Vec3::ONE, p + Vec3::ONE)).collect()
}

fn corners(min: Vec3, max: Vec3) -> [Vec3; 8] {
    std::array::from_fn(|i| {
        Vec3::new(
            if i & 1 == 0 { min.x } else { max.x },
            if i & 2 == 0 { min.y } else { max.y },
            if i & 4 == 0 { min.z } else { max.z },
        )
    })
}

/// Point the camera at these entities.
pub(super) fn focus(sys: &mut SystemCtx, selected: &[Entity]) {
    let bounds = selection_bounds(sys.world, sys.resources.get::<RenderAssets>(), selected);
    if let Some((center, radius)) = bounds
        && let Some(camera) = sys.resources.get_mut::<EditorCamera>()
    {
        camera.focus(center, radius);
    }
}

/// Look along an axis at what the camera looks at.
pub(super) fn look_along(sys: &mut SystemCtx, axis: Axis) {
    if let Some(camera) = sys.resources.get_mut::<EditorCamera>() {
        camera.look_from_side(match axis {
            Axis::Front => Vec3::Z,
            Axis::Back => Vec3::NEG_Z,
            Axis::Right => Vec3::X,
            Axis::Left => Vec3::NEG_X,
            Axis::Top => Vec3::Y,
            Axis::Bottom => Vec3::NEG_Y,
        });
    }
}
