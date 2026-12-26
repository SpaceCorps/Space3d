//! Adding things to the scene where the page says ([`add`]).

use crate::asset_browser::is_model;
use crate::camera::{EditorCamera, screen_aspect, shown_camera};
use crate::components::{MeshSource, ensure_stable_id, shortened};
use crate::editor::Tools;
use crate::files::is_beside_the_page;
use crate::picking::first_surface;
use crate::scene_ops::{AddKind, record_spawn, resolve_mesh_sources};
use space3d_core::glam::{Quat, Vec2, Vec3};
use space3d_core::hecs::{Entity, World};
use space3d_core::{Name, Parent, SystemCtx, Transform};
use space3d_editor_protocol::Kind;
use space3d_level_assets::LevelAssets;
use space3d_placement::{Place, ray_ground, resting_on};
use space3d_render::RenderAssets;
use std::collections::HashSet;

/// The ground is looked for so far away, or this many times as far as what the camera looks at.
const GROUND_LEAST: f32 = 100.0;
const GROUND_TIMES: f32 = 20.0;
/// A surface that points up as much as this (1: straight up) is one to stand on.
const STANDS: f32 = 0.7;

/// What the page asked for, looked up.
pub(super) struct Wanted {
    kind: AddKind,
    /// The model's file, for one.
    path: Option<String>,
    parent: Option<Entity>,
    /// From 0 to 1 from the top left; `None`: where the camera looks.
    at: Option<Vec2>,
}

impl Wanted {
    /// Check what can be checked before anything is changed.
    pub(super) fn new(
        kind: Kind,
        path: Option<String>,
        parent: Option<Entity>,
        at: Option<[f64; 2]>,
    ) -> Result<Self, String> {
        let path = match (kind, path) {
            (Kind::Model, None) => return Err("a model needs the path of its file".into()),
            (Kind::Model, Some(path)) if !is_beside_the_page(&path) || !is_model(&path) => {
                let path = shortened(&path);
                return Err(format!("{path} is no model of the game (obj, gltf or glb)"));
            }
            (Kind::Model, path) => path,
            _ => None,
        };
        let inside = |v: &f64| (0.0..=1.0).contains(v);
        let at = match at {
            Some(at) if !at.iter().all(inside) => {
                return Err(format!("{}, {} is not in the view (0 to 1)", at[0], at[1]));
            }
            at => at.map(|[x, y]| Vec2::new(x as f32, y as f32)),
        };
        let kind = match kind {
            Kind::Empty | Kind::Model => AddKind::Empty,
            Kind::Cube => AddKind::Cube,
            Kind::Sphere => AddKind::Sphere,
            Kind::Plane => AddKind::Plane,
            Kind::DirectionalLight => AddKind::DirectionalLight,
            Kind::PointLight => AddKind::PointLight,
            Kind::Camera => AddKind::Camera,
        };
        Ok(Self { kind, path, parent, at })
    }
}

/// Add it, as one undo step, and select it. An error when there is no way to put it where it belongs.
pub(super) fn add(sys: &mut SystemCtx, t: &mut Tools, wanted: Wanted) -> Result<Entity, String> {
    let Wanted { kind, path, parent, at } = wanted;
    let mut local = placed(sys, kind, at);
    if let Some(parent) = parent {
        let above = Place::of(sys.world, parent);
        local = Place::at(local)
            .under(&above)
            .ok_or("nothing can be put under something without a size")?;
    }
    let label = path.as_deref().map_or(kind.label(), |path| {
        let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
        file.rsplit_once('.').map_or(file, |(stem, _)| stem)
    });
    let name = fresh_name(sys.world, label);
    let e = kind.spawn(sys.world, &name, local);
    if let Some(path) = path {
        if let Some(files) = sys.resources.get_mut::<LevelAssets>() {
            // It may be another file by that name now.
            files.reload(&path);
        }
        // (Without a material it has the colours of the file.)
        let _ = sys.world.insert_one(e, MeshSource::File { path });
    }
    if let Some(parent) = parent {
        ensure_stable_id(sys.world, parent);
        let _ = sys.world.insert_one(e, Parent(parent));
    }
    resolve_mesh_sources(sys.world, sys.resources.get_mut::<RenderAssets>());
    record_spawn(sys, t.history, &format!("Add {}", shortened(&name)), &[e]);
    t.state.select(Some(e));
    t.state.set_status(format!("added {name}"));
    Ok(e)
}

/// `label`, or with a number when something has that name already.
fn fresh_name(world: &World, label: &str) -> String {
    let taken: HashSet<String> = world.query::<&Name>().iter().map(|n| n.0.clone()).collect();
    if !taken.contains(label) {
        return label.to_owned();
    }
    let mut numbered = (2u64..).map(|n| format!("{label} {n}"));
    numbered.find(|name| !taken.contains(name)).unwrap_or_default()
}

/// Where in the world a new one goes: onto what is seen at `at`, or on the ground there, or in front
/// of the camera. Without `at` it stands upright, on what the camera looks at or beside it.
fn placed(sys: &SystemCtx, kind: AddKind, at: Option<Vec2>) -> Transform {
    let start = kind.starting_place();
    let camera = sys.resources.get::<EditorCamera>();
    let Some(shown) = shown_camera(sys.world, camera, screen_aspect(sys.resources)) else {
        return start;
    };
    let (origin, dir) = shown.ray(at.unwrap_or(Vec2::splat(0.5)), Vec2::ONE);
    if !origin.is_finite() || !dir.is_normalized() {
        return start;
    }
    let away = camera.map_or(10.0, |camera| camera.distance);
    let most = GROUND_LEAST.max(away * GROUND_TIMES);
    let mut found = surface(sys, origin, dir, most);
    if at.is_none() {
        found = found.map(|(point, normal)| upright(sys, point, normal, most));
    }
    let (point, normal, free) = match found {
        Some((point, normal)) => (point, normal, false),
        // (The ray starts a little in front of the camera.)
        None => (origin + dir * (away - (origin - shown.eye).dot(dir)), Vec3::Y, true),
    };
    // What shines or looks stands a little above.
    let (middle, rotation) = match kind {
        AddKind::DirectionalLight => (point + Vec3::Y * start.translation.y, start.rotation),
        AddKind::PointLight => (point + Vec3::Y * start.translation.y, Quat::IDENTITY),
        AddKind::Camera => {
            let yaw = camera.map_or(0.0, |camera| camera.yaw);
            (point + Vec3::Y * 1.5, Quat::from_rotation_y(yaw))
        }
        _ if free => (point, Quat::IDENTITY),
        AddKind::Cube | AddKind::Sphere => (resting_on(point, normal, Vec3::splat(0.5)), Quat::IDENTITY),
        AddKind::Plane | AddKind::Empty => (point, Quat::IDENTITY),
    };
    let round = |v: f32| ((f64::from(v) * 1000.0).round() / 1000.0) as f32;
    Transform {
        translation: Vec3::new(round(middle.x), round(middle.y), round(middle.z)),
        rotation,
        scale: Vec3::ONE,
    }
}

/// The first thing that a ray meets, or the ground: where, and which way it points there.
fn surface(sys: &SystemCtx, origin: Vec3, dir: Vec3, most: f32) -> Option<(Vec3, Vec3)> {
    let (assets, files) = (sys.resources.get::<RenderAssets>(), sys.resources.get::<LevelAssets>());
    let met = first_surface(sys.world, assets, files, origin, dir).map(|met| (met.point, met.normal));
    met.or_else(|| Some((ray_ground(origin, dir, most)?, Vec3::Y)))
}

/// Where something of a usual size stands when the camera looks at a surface there: on it, or, when that
/// is the side of something, at the foot of it, in front.
fn upright(sys: &SystemCtx, point: Vec3, normal: Vec3, most: f32) -> (Vec3, Vec3) {
    if normal.y >= STANDS {
        return (point, Vec3::Y);
    }
    let Some(out) = Vec3::new(normal.x, 0.0, normal.z).try_normalize() else {
        // The underside of something.
        return (point, normal);
    };
    let beside = resting_on(point, out, Vec3::splat(0.51));
    match surface(sys, beside, Vec3::NEG_Y, most) {
        Some((foot, up)) if up.y >= STANDS => (foot, Vec3::Y),
        _ => (point, normal),
    }
}
