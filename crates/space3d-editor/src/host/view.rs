//! What a framed editor shows of the scene ([`View`]): where its camera stands, how far it sees, and
//! the grid on the ground.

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
use space3d_view_fit::{Lens, fit};

/// From where a scene is first looked at: from the front, a little to the right and above.
const FIRST_LOOK: (f32, f32) = (0.6, -0.45);
/// How much of the view stays empty around everything.
const MARGIN: f32 = 0.12;
/// As near as the camera comes by itself.
const LEAST_DISTANCE: f32 = 2.0;
/// How far away it looks at an empty scene.
const EMPTY_DISTANCE: f32 = 12.0;

/// The view of a framed editor.
#[derive(Debug)]
pub(super) struct View {
    /// The grid is wanted.
    pub(super) grid: bool,
    ground: GroundGrid,
    /// The scene was framed just now, and what it was framed by may change.
    unfinished: Option<Unfinished>,
}

/// A frame of a page often has its real size only after its scene was opened: so many frames of the
/// editor later it surely has.
const SETTLED: u32 = 300;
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

impl Default for View {
    fn default() -> Self {
        Self {
            grid: true,
            ground: GroundGrid::default(),
            unfinished: None,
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

    /// Look at everything again once its models are there and the frame has its size, unless the
    /// person looks elsewhere already.
    fn finish(&mut self, sys: &mut SystemCtx) {
        let Some(mut unfinished) = self.unfinished.take() else {
            return;
        };
        let camera = sys.resources.get::<EditorCamera>();
        if camera.is_none_or(|camera| stand(camera) != unfinished.stand) {
            return;
        }
        unfinished.frames += 1;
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
        if unfinished.models || unfinished.frames < SETTLED {
            self.unfinished = Some(unfinished);
        }
    }

    /// Every frame, after what the page asked for: the camera sees near and far enough, on the
    /// background that the scene's own camera has, and the grid is there while the scene is edited.
    pub(super) fn update(&mut self, sys: &mut SystemCtx, playing: bool) {
        self.finish(sys);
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
    match fit(points, camera.rotation(), lens(&camera.projection, aspect), MARGIN) {
        Some(found) => {
            camera.target = found.target;
            camera.distance = found.distance.clamp(LEAST_DISTANCE, 1.0e5);
            if let Projection::Orthographic { height, .. } = &mut camera.projection {
                *height = found.height.clamp(LEAST_DISTANCE, 1.0e5);
            }
        }
        None => {
            camera.target = Vec3::ZERO;
            camera.distance = EMPTY_DISTANCE;
        }
    }
    // Through a small room it flies slower than over a city.
    camera.fly_speed = (camera.distance * 0.6).clamp(1.0, 1000.0);
    sys.resources.insert(camera);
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
        .query::<(Entity, &Mesh3d, Option<&Visibility>)>()
        .without::<&EditorInternal>();
    for (e, mesh, visibility) in seen.iter() {
        let Some(aabb) = assets.and_then(|assets| assets.mesh_aabb(mesh.0)) else {
            continue;
        };
        if visibility != Some(&Visibility::Hidden) {
            let place = Place::of(world, e).matrix;
            points.extend(corners(aabb.min, aabb.max).map(|corner| place.transform_point3(corner)));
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
