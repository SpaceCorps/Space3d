//! What a ray through the view meets ([`first_surface`]): the shapes themselves, not the boxes around
//! them.

use crate::components::{EditorInternal, MeshSource};
use crate::viewport::ray_aabb;
use space3d_core::glam::{Mat4, Vec3};
use space3d_core::hecs::{Entity, World};
use space3d_core::{GlobalTransform, MeshData};
use space3d_level_assets::{LevelAssets, ModelPart};
use space3d_placement::{Place, ray_mesh};
use space3d_render::{Mesh3d, RenderAssets, Visibility};

/// Where a ray meets something.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Met {
    pub(crate) entity: Entity,
    pub(crate) point: Vec3,
    /// Which way the surface points there.
    pub(crate) normal: Vec3,
}

/// Something with a mesh that a ray may meet.
struct Near<'a> {
    entity: Entity,
    /// Along the ray to the box around it, and the side of the box there.
    along: f32,
    side: Vec3,
    to_world: Mat4,
    source: Option<&'a MeshSource>,
}

/// The first thing that a ray meets. Models that are not loaded, and meshes that code made, count as the
/// boxes around them.
pub(crate) fn first_surface(
    world: &World,
    assets: Option<&RenderAssets>,
    files: Option<&LevelAssets>,
    origin: Vec3,
    dir: Vec3,
) -> Option<Met> {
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
                entity,
                along,
                side,
                to_world,
                source,
            });
        }
    }
    near.sort_by(|a, b| a.along.total_cmp(&b.along));
    let mut first: Option<(f32, Vec3, Entity)> = None;
    for one in near {
        // Nothing in a box is nearer than the box.
        if first.is_some_and(|(along, ..)| along <= one.along) {
            break;
        }
        let back = one.to_world.inverse();
        let (o, d) = (back.transform_point3(origin), back.transform_vector3(dir));
        let met = match one.source {
            Some(&MeshSource::Sphere { radius, .. }) => ray_sphere(o, d, radius),
            Some(source) => {
                with_mesh(source, files, |mesh| ray_mesh(mesh, o, d)).unwrap_or(Some((one.along, one.side)))
            }
            None => Some((one.along, one.side)),
        };
        if let Some((along, normal)) = met
            && first.is_none_or(|(best, ..)| along < best)
        {
            let normal = back.transpose().transform_vector3(normal);
            first = Some((along, normal.try_normalize().unwrap_or(Vec3::Y), one.entity));
        }
    }
    let (along, normal, entity) = first?;
    let point = origin + dir * along;
    point.is_finite().then_some(Met { entity, point, normal })
}

/// `None` while a model's file is not there.
fn with_mesh<R>(source: &MeshSource, files: Option<&LevelAssets>, f: impl FnOnce(&MeshData) -> R) -> Option<R> {
    match source {
        MeshSource::Data(mesh) => Some(f(mesh)),
        MeshSource::File { path } => Some(f(files?.shape(path)?)),
        shape => Some(f(&shape.mesh())),
    }
}

/// Where a ray meets a sphere around the origin, from either side, and which way that points.
fn ray_sphere(origin: Vec3, dir: Vec3, radius: f32) -> Option<(f32, Vec3)> {
    let (a, b, c) = (
        dir.length_squared(),
        origin.dot(dir),
        origin.length_squared() - radius * radius,
    );
    let root = (b * b - a * c).sqrt();
    // (Not a number when it is missed.)
    let along = [(-b - root) / a, (-b + root) / a]
        .into_iter()
        .find(|&along| along >= 0.0)?;
    let point = origin + dir * along;
    Some((along, if c < 0.0 { -point } else { point }))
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
