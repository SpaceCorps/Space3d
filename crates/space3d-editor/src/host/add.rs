//! Adding things to the scene where the page says ([`add`]).

use crate::asset_browser::is_model;
use crate::camera::{EditorCamera, screen_aspect, shown_camera};
use crate::components::{EditorInternal, MeshSource, ensure_stable_id, shortened};
use crate::editor::Tools;
use crate::files::is_beside_the_page;
use crate::scene_ops::{AddKind, record_spawn, resolve_mesh_sources};
use crate::viewport::ray_aabb;
use space3d_core::glam::{Mat4, Quat, Vec2, Vec3};
use space3d_core::hecs::{Entity, World};
use space3d_core::{GlobalTransform, MeshData, Name, Parent, SystemCtx, Transform};
use space3d_editor_protocol::Kind;
use space3d_level_assets::{LevelAssets, ModelPart};
use space3d_placement::{Place, ray_ground, ray_mesh, resting_on};
use space3d_render::{Mesh3d, RenderAssets, Visibility};
use std::borrow::Cow;
use std::collections::HashSet;

/// The ground is looked for so far away, or this many times as far as what the camera looks at.
const GROUND_LEAST: f32 = 100.0;
const GROUND_TIMES: f32 = 20.0;

/// What the page asked for, looked up.
pub(super) struct Wanted {
    kind: AddKind,
    /// The model's file, for one.
    path: Option<String>,
    parent: Option<Entity>,
    /// From 0 to 1 from the top left.
    at: Vec2,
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
            Some([x, y]) => Vec2::new(x as f32, y as f32),
            None => Vec2::splat(0.5),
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
/// of the camera.
fn placed(sys: &SystemCtx, kind: AddKind, at: Vec2) -> Transform {
    let start = kind.starting_place();
    let camera = sys.resources.get::<EditorCamera>();
    let Some(shown) = shown_camera(sys.world, camera, screen_aspect(sys.resources)) else {
        return start;
    };
    let (origin, dir) = shown.ray(at, Vec2::ONE);
    if !origin.is_finite() || !dir.is_normalized() {
        return start;
    }
    let away = camera.map_or(10.0, |camera| camera.distance);
    let assets = sys.resources.get::<RenderAssets>();
    let found = surface(sys.world, assets, sys.resources.get::<LevelAssets>(), origin, dir).or_else(|| {
        let ground = ray_ground(origin, dir, GROUND_LEAST.max(away * GROUND_TIMES));
        ground.map(|point| (point, Vec3::Y))
    });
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

/// Something with a mesh that a ray may meet.
struct Near<'a> {
    /// Along the ray to the box around it, and the side of the box there.
    along: f32,
    side: Vec3,
    to_world: Mat4,
    source: Option<&'a MeshSource>,
}

/// The first thing that a ray meets, and which way its surface points there. Models that are not
/// loaded, and meshes that code made, count as the boxes around them.
fn surface(
    world: &World,
    assets: Option<&RenderAssets>,
    files: Option<&LevelAssets>,
    origin: Vec3,
    dir: Vec3,
) -> Option<(Vec3, Vec3)> {
    let assets = assets?;
    type Seen<'a> = (
        Entity,
        &'a Mesh3d,
        Option<&'a GlobalTransform>,
        Option<&'a Visibility>,
        Option<&'a MeshSource>,
    );
    // (What draws a model from a file is no thing of its own: the model has its shape.)
    let mut meshes = world
        .query::<Seen>()
        .without::<&EditorInternal>()
        .without::<&ModelPart>();
    let mut near: Vec<Near> = Vec::new();
    for (entity, mesh, global, visibility, source) in meshes.iter() {
        let Some(aabb) = assets.mesh_aabb(mesh.0) else { continue };
        if visibility == Some(&Visibility::Hidden) {
            continue;
        }
        // (What is new has no `GlobalTransform` before the next frame.)
        let to_world = global.map_or_else(|| Place::of(world, entity).matrix, |g| g.0);
        let back = to_world.inverse();
        let (o, d) = (back.transform_point3(origin), back.transform_vector3(dir));
        // Along `d` it is as far as along `dir`.
        if let Some(along) = ray_aabb(o, d, aabb.min, aabb.max).filter(|along| along.is_finite()) {
            let side = side_of_box(o + d * along, aabb.min, aabb.max);
            near.push(Near {
                along,
                side,
                to_world,
                source,
            });
        }
    }
    near.sort_by(|a, b| a.along.total_cmp(&b.along));
    let mut first: Option<(f32, Vec3)> = None;
    for one in near {
        // Nothing in a box is nearer than the box.
        if first.is_some_and(|(along, _)| along <= one.along) {
            break;
        }
        let met = match mesh_of(one.source, files) {
            Some(mesh) => {
                let back = one.to_world.inverse();
                ray_mesh(&mesh, back.transform_point3(origin), back.transform_vector3(dir))
            }
            None => Some((one.along, one.side)),
        };
        if let Some((along, normal)) = met
            && first.is_none_or(|(best, _)| along < best)
        {
            let normal = one.to_world.inverse().transpose().transform_vector3(normal);
            first = Some((along, normal.try_normalize().unwrap_or(Vec3::Y)));
        }
    }
    let (along, normal) = first?;
    let point = origin + dir * along;
    point.is_finite().then_some((point, normal))
}

fn mesh_of<'a>(source: Option<&'a MeshSource>, files: Option<&'a LevelAssets>) -> Option<Cow<'a, MeshData>> {
    match source? {
        MeshSource::Data(mesh) => Some(Cow::Borrowed(mesh)),
        MeshSource::File { path } => files?.shape(path).map(Cow::Borrowed),
        shape => Some(Cow::Owned(shape.mesh())),
    }
}

/// Which way the side of a box points that is nearest to a point on it.
fn side_of_box(point: Vec3, min: Vec3, max: Vec3) -> Vec3 {
    let half = ((max - min) * 0.5).max(Vec3::splat(1e-6));
    let out = (point - (min + max) * 0.5) / half;
    let far = out.abs();
    if far.y >= far.x && far.y >= far.z {
        Vec3::Y * out.y.signum()
    } else if far.x >= far.z {
        Vec3::X * out.x.signum()
    } else {
        Vec3::Z * out.z.signum()
    }
}
