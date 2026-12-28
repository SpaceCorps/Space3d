//! Coarser copies of the detailed scans and of the street trees, for when they are small on
//! screen: the pair of fire hydrants alone has 86,316 triangles, more than three cars.

use super::*;
use space3d::assets::ModelData;
use space3d::assets::render::{PreparedModel, RenderModel};
use space3d::render::lod::{self, EdgeCollapse, MeshLod};

/// How much of a scan's triangles its coarser levels keep.
const RATIOS: [f32; 2] = [0.1, 0.03];

/// A street prop: the scan and, for each of its parts, the coarser levels.
pub struct Prop {
    model: PreparedModel,
    levels: Vec<PartLevels>,
}

struct PartLevels {
    meshes: [MeshData; 2],
    /// The whole prop's sphere in the part's own units, so that its parts change level together.
    center: Vec3,
    radius: f32,
}

impl Prop {
    /// Simplify `source` (slow: off the frame), which `model` was prepared from.
    pub fn new(source: &ModelData, model: PreparedModel) -> Self {
        // One entry per (node, primitive), the order of `RenderModel::parts`.
        let parts: Vec<_> = source
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(i, n)| Some((source.global_transform(i), source.meshes.get(n.mesh?)?)))
            .flat_map(|(at, mesh)| mesh.primitives.iter().map(move |p| (at, &p.mesh)))
            .collect();
        let (mut min, mut max) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for (at, mesh) in &parts {
            for p in &mesh.positions {
                let p = at.transform_point3(Vec3::from(*p));
                (min, max) = (min.min(p), max.max(p));
            }
        }
        let levels = parts
            .into_iter()
            .map(|(at, mesh)| {
                // Edge collapse: clustering tears holes in the thin caps and chains.
                let counts = RATIOS.map(|r| (mesh.triangle_count() as f32 * r) as usize);
                let mut made = lod::simplify_edges_steps(mesh, &Default::default(), &EdgeCollapse::to(1), &counts)
                    .into_iter()
                    .map(|m| m.0);
                let inverse = at.inverse();
                PartLevels {
                    meshes: std::array::from_fn(|_| made.next().unwrap_or_default()),
                    center: inverse.transform_point3((min + max) * 0.5),
                    radius: inverse.transform_vector3((max - min) * 0.5).length(),
                }
            })
            .collect();
        Self { model, levels }
    }

    pub fn upload(self, assets: &mut RenderAssets) -> UploadedProp {
        let model = self.model.upload(assets);
        let lods = model
            .parts
            .iter()
            .zip(self.levels)
            .map(|(part, l)| {
                let [mid, far] = l.meshes.map(|m| assets.add_mesh(m));
                MeshLod::new(l.radius, &[part.mesh, mid, far]).with_center(l.center)
            })
            .collect();
        UploadedProp { model, lods }
    }
}

pub struct UploadedProp {
    model: RenderModel,
    lods: Vec<MeshLod>,
}

impl UploadedProp {
    pub fn spawn(&self, world: &mut World, at: Transform) {
        let root = world.spawn((at,));
        for (part, lod) in self.model.parts.iter().zip(&self.lods) {
            let (scale, rotation, translation) = part.transform.to_scale_rotation_translation();
            world.spawn((
                Transform {
                    translation,
                    rotation,
                    scale,
                },
                Mesh3d(part.mesh),
                *lod,
                part.material.clone(),
                Parent(root),
            ));
        }
    }
}

/// The side of the squares of street whose trees, and whose ground, change level together, in
/// metres.
pub const SQUARE: f32 = 2.0 * city::PITCH;
/// Squares this far from the camera and beyond are drawn with the coarse mesh, in metres.
const FAR: f32 = 70.0;

/// `[near, far]` meshes of everything of one kind on a square of the ground. Its distance picks
/// one, not its size on screen (`MeshLod`): the camera is often inside the square.
pub struct SquareLod {
    pub meshes: [MeshHandle; 2],
    pub min: Vec2,
    pub max: Vec2,
}

impl SquareLod {
    fn pick(&self, eye: Vec3, now: MeshHandle) -> MeshHandle {
        let ground = Vec2::new(eye.x, eye.z);
        let away = ground.distance(ground.clamp(self.min, self.max)).hypot(eye.y);
        // 5 m either way before it changes back, so a square at the limit does not flicker.
        let limit = if now == self.meshes[1] { FAR - 5.0 } else { FAR + 5.0 };
        self.meshes[usize::from(away > limit)]
    }
}

/// Pick the mesh of every square.
pub fn squares(ctx: &mut SystemCtx) {
    let Some(eye) = ctx
        .resources
        .expect::<Demo>()
        .camera
        .and_then(|e| ctx.world.get::<&Transform>(e).ok().map(|t| t.translation))
    else {
        return;
    };
    for (trees, lod) in ctx.world.query_mut::<(&mut InstancedMesh, &SquareLod)>() {
        trees.mesh = lod.pick(eye, trees.mesh);
    }
    for (ground, lod) in ctx.world.query_mut::<(&mut Mesh3d, &SquareLod)>() {
        ground.0 = lod.pick(eye, ground.0);
    }
}

/// Cars this far from the camera and beyond are drawn with [`distant_car`], in metres.
pub const CARS_DISTANT: f32 = 130.0;

/// The far mesh of a car with a fifth of its triangles.
pub fn distant_car(far: &MeshData) -> MeshData {
    lod::simplify_to(far, &Default::default(), 0.2).0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scans_get_much_simpler_levels() {
        let models = real::models();
        // With the triangles of each scan as it is in its file.
        for (name, prop, full) in [
            ("hydrant", models.hydrant, 86_316),
            ("bin", models.trash, 13_960),
            ("bench", models.bench, 630),
        ] {
            let prop = prop.expect(name);
            let sum = |k: usize| prop.levels.iter().map(|l| l.meshes[k].triangle_count()).sum::<usize>();
            let (mid, far) = (sum(0), sum(1));
            // Simplifying may stop above its target: at most twice that, or at 150 for the bench,
            // which has few triangles to begin with.
            let most = RATIOS.map(|r| ((full as f32 * r * 2.0) as usize).max(150));
            assert!(
                far > 0 && far <= mid && mid <= most[0] && far <= most[1],
                "{name}: {full}, {mid}, {far}"
            );
        }
    }

    #[test]
    fn distant_cars_keep_a_fifth_of_the_triangles() {
        for car in vehicles::fleet(&coachwork::shells()) {
            let [far, distant] = [&car.far, &car.distant].map(MeshData::triangle_count);
            assert!(distant > 0 && distant * 5 <= far, "{far} → {distant}");
        }
    }

    #[test]
    fn far_trees_are_a_fraction_of_near_ones() {
        let count = |m: MeshData| m.triangle_count();
        let near = count(foliage::trunk()) + count(foliage::crown());
        let far = count(foliage::trunk_far()) + count(foliage::crown_far());
        assert!(far > 0 && far * 3 < near, "{near} → {far}");
    }

    #[test]
    fn a_square_changes_level_with_distance_and_does_not_flicker() {
        let mut assets = RenderAssets::default();
        let meshes = [1.0, 2.0].map(|s| assets.add_mesh(MeshData::cube(s)));
        let [near, far] = meshes;
        let lod = SquareLod {
            meshes,
            min: Vec2::ZERO,
            max: Vec2::splat(SQUARE),
        };
        let at = |x: f32, y: f32| Vec3::new(x, y, 10.0);
        assert_eq!(lod.pick(at(20.0, 2.0), far), near, "inside it");
        assert_eq!(lod.pick(at(20.0, 200.0), near), far, "high above it");
        assert_eq!(lod.pick(at(-100.0, 2.0), near), far, "beside it");
        for now in meshes {
            assert_eq!(lod.pick(at(-FAR, 0.0), now), now, "keeps its level at the limit");
        }
    }
}
