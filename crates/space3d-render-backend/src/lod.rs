//! Camera-driven mesh selection at runtime.
use crate::assets::RenderAssets;
use crate::components::{Camera3d, Mesh3d, Projection, RenderTarget};
use crate::culling::max_axis_scale;
use crate::handles::MeshHandle;
use crate::renderer::Renderer;
use glam::Vec3;
use space3d_core::{GlobalTransform, Resources, World};

/// The most levels a [`MeshLod`] holds, the full mesh included.
pub const MAX_LOD_LEVELS: usize = 4;

/// The levels of detail of an entity's mesh. The renderer sets the entity's [`Mesh3d`] to one
/// of `meshes` each frame; an entity without this component keeps the mesh it has.
///
/// Two of them are equal when they list the same levels over the same sphere: the level the
/// renderer last picked is not compared.
#[derive(Clone, Copy, Debug)]
pub struct MeshLod {
    meshes: [MeshHandle; MAX_LOD_LEVELS],
    count: u8,
    /// The level the size on screen last asked for (`UNKNOWN` before the first frame). Kept
    /// apart from the mesh that is drawn: while the wanted mesh is not uploaded another level
    /// is drawn in its place, and the hysteresis must not start from that one.
    wanted: u8,
    /// Radius of the sphere that is measured on screen, in the entity's own units (it is
    /// scaled by the entity's `GlobalTransform`). For a model of several parts give every part
    /// the whole model's radius, so the parts change level together.
    pub radius: f32,
    /// Where the sphere's centre is, in the entity's own units.
    pub center: Vec3,
}

/// `MeshLod::wanted` of a component the renderer has not seen yet: its level is then the one
/// of the mesh the entity has.
const UNKNOWN: u8 = u8::MAX;

impl PartialEq for MeshLod {
    fn eq(&self, other: &Self) -> bool {
        self.meshes() == other.meshes() && self.radius == other.radius && self.center == other.center
    }
}

impl MeshLod {
    /// `meshes` from the most detailed (the full mesh) down, at most [`MAX_LOD_LEVELS`] (the
    /// rest is left out); `radius` as [`Self::radius`].
    ///
    /// # Panics
    /// With no mesh at all.
    pub fn new(radius: f32, meshes: &[MeshHandle]) -> Self {
        assert!(!meshes.is_empty(), "a MeshLod needs its full mesh");
        let count = meshes.len().min(MAX_LOD_LEVELS);
        let mut all = [meshes[0]; MAX_LOD_LEVELS];
        all[..count].copy_from_slice(&meshes[..count]);
        Self {
            meshes: all,
            count: count as u8,
            wanted: UNKNOWN,
            radius,
            center: Vec3::ZERO,
        }
    }

    /// As [`Self::new`], with levels that may be no mesh: at a `None` level the entity is not
    /// drawn (its [`Mesh3d`] is set to [`MeshHandle::NONE`], which no view draws; its
    /// `Visibility` is not touched). At most [`MAX_LOD_LEVELS`] levels (the rest is left out).
    ///
    /// For a model of many parts that should cost one draw far away: give every part
    /// `[Some(full), Some(simpler), None]` and one more entity, with the model's merged mesh and
    /// its own material, `[None, None, Some(merged)]`, all with the same `radius` and centre
    /// and the same number of levels, so they change level in the same frame. A part with no
    /// simpler mesh repeats its full one (`[Some(full), Some(full), None]`). With levels of
    /// detail off every entity draws its first level: the parts, not the merged mesh.
    ///
    /// The renderer cannot tell that such entities belong together, so two rules are the app's
    /// to keep:
    ///
    /// * Have every mesh of the model uploaded ([`RenderAssets::is_mesh_uploaded`], the merged
    ///   one included) before the entities are spawned. When the level asked for has a mesh that
    ///   is not uploaded yet the renderer draws another level of the same entity, never a `None`
    ///   one, and an entity with no uploaded mesh at all is not drawn: with the merged mesh
    ///   still on its way the parts draw nothing at the far level and the model is not drawn.
    /// * Spawn all of them in the same frame. Each keeps its own hysteresis state, which starts
    ///   at the level of the entity's [`Mesh3d`]; one added later, or given a new `MeshLod`,
    ///   starts again and can sit one level away from the others until the model leaves the
    ///   band around a threshold. Give such a one [`Self::with_level_of`] a sibling's `MeshLod`.
    ///
    /// # Panics
    /// With no level at all.
    pub fn from_levels(radius: f32, levels: &[Option<MeshHandle>]) -> Self {
        assert!(!levels.is_empty(), "a MeshLod needs a level");
        let count = levels.len().min(MAX_LOD_LEVELS);
        let mut all = [levels[0].unwrap_or(MeshHandle::NONE); MAX_LOD_LEVELS];
        for (to, from) in all.iter_mut().zip(&levels[..count]) {
            *to = from.unwrap_or(MeshHandle::NONE);
        }
        Self {
            meshes: all,
            count: count as u8,
            wanted: UNKNOWN,
            radius,
            center: Vec3::ZERO,
        }
    }

    /// With the measured sphere's centre moved (a part whose own origin is not the model's).
    pub fn with_center(mut self, center: Vec3) -> Self {
        self.center = center;
        self
    }

    /// Starting from the level `other` was last asked for, instead of the level of the entity's
    /// [`Mesh3d`]: for an entity added to a model whose other entities are already drawn (or a
    /// `MeshLod` that replaces one), so that it is at their level from its first frame, also
    /// inside the hysteresis band where its own start would pick the neighbouring level. Read
    /// `other` from a sibling in the world; both need the same sphere and number of levels.
    pub fn with_level_of(mut self, other: &MeshLod) -> Self {
        self.wanted = other.wanted;
        self
    }

    /// The meshes, most detailed first ([`MeshHandle::NONE`] for a level that draws nothing).
    pub fn meshes(&self) -> &[MeshHandle] {
        &self.meshes[..self.count as usize]
    }

    /// Which level `mesh` is (0: the full mesh); `None` for a mesh that is not one of them.
    /// The first of them when several levels hold the same mesh.
    pub fn level_of(&self, mesh: MeshHandle) -> Option<usize> {
        self.meshes().iter().position(|m| *m == mesh)
    }

    /// The mesh to draw while the one of `level` is not uploaded: of the levels that have an
    /// uploaded mesh the nearest to `level`, the simpler one of two equally near (it is the
    /// cheaper to draw until the wanted one arrives). `None` when no level has one.
    fn nearest_uploaded(&self, level: usize, assets: &RenderAssets) -> Option<MeshHandle> {
        let count = self.count as usize;
        (1..count)
            .flat_map(|d| [level.checked_add(d), level.checked_sub(d)])
            .flatten()
            .filter(|l| *l < count)
            .map(|l| self.meshes[l])
            .find(|m| assets.is_mesh_drawable(*m))
    }
}

/// How levels of detail are picked (resource; the defaults without it).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LodSettings {
    /// Off: every [`MeshLod`] entity draws its full mesh.
    pub enabled: bool,
    /// Level `i + 1` is drawn while the bounding sphere's radius on screen is under
    /// `pixels[i]` physical pixels (descending). The default keeps the full mesh above 56 px,
    /// then a second level down to 20 px and a third below.
    pub pixels: [f32; MAX_LOD_LEVELS - 1],
    /// Multiplies `pixels`: above 1 simpler meshes are used sooner (a low quality tier),
    /// below 1 later.
    pub bias: f32,
}

impl Default for LodSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            pixels: [56.0, 20.0, 0.0],
            bias: 1.0,
        }
    }
}

/// A level changes only once the size is this far past its threshold, so an object whose size
/// sits on a threshold does not flicker between two meshes.
const HYSTERESIS: f32 = 0.1;

impl LodSettings {
    /// The level for a sphere `px` pixels in radius, ignoring the level it has now.
    fn level_for(&self, px: f32) -> usize {
        self.pixels.iter().filter(|t| px < **t * self.bias).count()
    }

    /// The level for a sphere `px` pixels in radius that is drawn at `current` now.
    pub fn pick(&self, px: f32, current: usize) -> usize {
        if !self.enabled {
            return 0;
        }
        let finest = self.level_for(px * (1.0 + HYSTERESIS));
        let coarsest = self.level_for(px * (1.0 - HYSTERESIS));
        current.clamp(finest, coarsest)
    }
}

/// How a camera sizes a sphere on screen.
#[derive(Clone, Copy)]
enum Scale {
    /// Pixels = radius × this ÷ distance from the eye.
    Perspective(Vec3, f32),
    /// Pixels = radius × this.
    Orthographic(f32),
}

/// More active cameras than this and every entity keeps its full mesh (it does not happen in
/// practice; the scratch stays on the stack).
const MAX_CAMERAS: usize = 16;

/// Set every [`MeshLod`] entity's [`Mesh3d`] to the level its size on screen asks for. Runs in
/// the Render stage before the frame is extracted; allocates nothing.
///
/// With a renderer, a level whose mesh is not on the GPU yet is not drawn while another level
/// of the entity is: the nearest uploaded level is drawn in its place, and the wanted one from
/// the frame after it arrives (this runs before the frame's uploads). The level asked for is
/// remembered in the [`MeshLod`], so the hysteresis goes on from it and not from the stand-in.
/// Without a renderer or [`RenderAssets`] nothing is ever uploaded, and the level asked for is
/// set as it is.
pub(crate) fn select_lods(world: &mut World, resources: &Resources) {
    let settings = resources.get::<LodSettings>().copied().unwrap_or_default();
    let renderer = resources.get::<Renderer>();
    let primary = renderer.map_or((1280, 720), Renderer::size);
    let assets = resources.get::<RenderAssets>();
    let uploads = renderer.and(assets);
    let mut cameras = [Scale::Orthographic(0.0); MAX_CAMERAS];
    let mut count = 0;
    let mut overflow = false;
    for (camera, at) in world.query_mut::<(&Camera3d, &GlobalTransform)>() {
        if !camera.active {
            continue;
        }
        if count == MAX_CAMERAS {
            overflow = true;
            break;
        }
        let target_height = match camera.target {
            RenderTarget::Primary => primary.1,
            RenderTarget::Texture(t) => assets.and_then(|a| a.texture_size(t)).map_or(primary.1, |s| s.1),
        } as f32;
        let height = target_height * camera.viewport.map_or(1.0, |v| v[3]);
        cameras[count] = match camera.projection {
            Projection::Orthographic { height: world, .. } => Scale::Orthographic(height / world.max(1e-6)),
            p => {
                let fov_y = p.fov_y().unwrap_or(1.0);
                Scale::Perspective(at.0.w_axis.truncate(), height * 0.5 / (fov_y * 0.5).tan().max(1e-6))
            }
        };
        count += 1;
    }
    let cameras = &cameras[..count];
    let full = !settings.enabled || overflow || cameras.is_empty();
    for (lod, mesh, at) in world.query_mut::<(&mut MeshLod, &mut Mesh3d, &GlobalTransform)>() {
        let level = if full {
            0
        } else {
            let current = match lod.wanted {
                UNKNOWN => lod.level_of(mesh.0).unwrap_or(0),
                level => level as usize,
            };
            let center = at.0.transform_point3(lod.center);
            let radius = lod.radius * max_axis_scale(&at.0);
            let px = cameras
                .iter()
                .map(|c| match *c {
                    Scale::Perspective(eye, k) => radius * k / eye.distance(center).max(radius.max(1e-6)),
                    Scale::Orthographic(k) => radius * k,
                })
                .fold(0.0, f32::max);
            settings.pick(px, current)
        };
        let level = level.min(lod.count as usize - 1);
        if lod.wanted != level as u8 {
            lod.wanted = level as u8;
        }
        let mut drawn = lod.meshes[level];
        if let Some(assets) = uploads
            && !drawn.is_none()
            && !assets.is_mesh_drawable(drawn)
            && let Some(uploaded) = lod.nearest_uploaded(level, assets)
        {
            drawn = uploaded;
        }
        if mesh.0 != drawn {
            mesh.0 = drawn;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::handles::MeshHandle;
    use glam::Mat4;
    use space3d_core::{MeshData, Transform};

    #[test]
    fn a_level_changes_past_its_threshold_only() {
        let s = LodSettings::default();
        assert_eq!((s.pick(200.0, 0), s.pick(40.0, 0), s.pick(5.0, 0)), (0, 1, 2));
        // just under 56 px the full mesh stays, and just over it the second level does
        assert_eq!((s.pick(54.0, 0), s.pick(58.0, 1)), (0, 1));
        assert_eq!((s.pick(49.0, 0), s.pick(63.0, 1)), (1, 0));
        // a bias moves the thresholds; off, it is always the full mesh
        let low = LodSettings { bias: 2.0, ..s };
        assert_eq!((low.pick(100.0, 0), low.pick(30.0, 0)), (1, 2));
        assert_eq!(LodSettings { enabled: false, ..s }.pick(1.0, 2), 0);
    }

    fn handles() -> [MeshHandle; 3] {
        let mut assets = RenderAssets::default();
        [
            assets.add_mesh(MeshData::cube(1.0)),
            assets.add_mesh(MeshData::cube(1.0)),
            assets.add_mesh(MeshData::cube(1.0)),
        ]
    }

    #[test]
    fn the_mesh_follows_the_size_on_screen() {
        let [full, mid, low] = handles();
        let mut world = World::new();
        let resources = Resources::default();
        // a camera at the origin looking down -Z, 720 px tall, 60 degrees: a radius-1 sphere at distance d is 624 / d px
        world.spawn((Camera3d::default(), GlobalTransform(Mat4::IDENTITY)));
        let at = |z: f32| GlobalTransform(Transform::from_xyz(0.0, 0.0, z).matrix());
        let lod = MeshLod::new(1.0, &[full, mid, low]);
        let near = world.spawn((lod, Mesh3d(full), at(-5.0)));
        let middle = world.spawn((lod, Mesh3d(full), at(-20.0)));
        let far = world.spawn((lod, Mesh3d(full), at(-100.0)));
        let plain = world.spawn((Mesh3d(full), at(-100.0)));
        // twice the size: the scale counts
        let big = world.spawn((
            lod,
            Mesh3d(full),
            GlobalTransform(Mat4::from_scale_rotation_translation(
                Vec3::splat(4.0),
                glam::Quat::IDENTITY,
                Vec3::new(0.0, 0.0, -20.0),
            )),
        ));
        let mesh = |world: &World, e| world.get::<&Mesh3d>(e).unwrap().0;
        select_lods(&mut world, &resources);
        assert_eq!(
            [near, middle, far, plain, big].map(|e| mesh(&world, e)),
            [full, mid, low, full, full]
        );
        // it comes nearer: finer again
        *world.get::<&mut GlobalTransform>(far).unwrap() = at(-8.0);
        select_lods(&mut world, &resources);
        assert_eq!(mesh(&world, far), full);
        // a second camera right next to the far one keeps it whole
        *world.get::<&mut GlobalTransform>(far).unwrap() = at(-100.0);
        select_lods(&mut world, &resources);
        assert_eq!(mesh(&world, far), low);
        world.spawn((Camera3d::default(), at(-97.0)));
        select_lods(&mut world, &resources);
        assert_eq!(mesh(&world, far), full);
        // switched off: everything whole
        let mut resources = Resources::default();
        resources.insert(LodSettings {
            enabled: false,
            ..LodSettings::default()
        });
        select_lods(&mut world, &resources);
        assert_eq!(mesh(&world, middle), full);
    }

    #[test]
    fn fewer_meshes_than_levels_stop_at_the_last() {
        let [full, mid, _] = handles();
        let mut world = World::new();
        world.spawn((Camera3d::default(), GlobalTransform(Mat4::IDENTITY)));
        let e = world.spawn((
            MeshLod::new(1.0, &[full, mid]),
            Mesh3d(full),
            GlobalTransform(Transform::from_xyz(0.0, 0.0, -500.0).matrix()),
        ));
        select_lods(&mut world, &Resources::default());
        assert_eq!(world.get::<&Mesh3d>(e).unwrap().0, mid);
        assert_eq!(MeshLod::new(1.0, &[full, mid]).meshes(), [full, mid]);
    }

    #[test]
    fn a_level_can_be_no_mesh() {
        let [full, mid, merged] = handles();
        let part = MeshLod::from_levels(2.0, &[Some(full), Some(mid), None]);
        assert_eq!(part.meshes(), [full, mid, MeshHandle::NONE]);
        assert_eq!((part.radius, part.level_of(MeshHandle::NONE)), (2.0, Some(2)));
        let carrier = MeshLod::from_levels(2.0, &[None, None, Some(merged)]);
        assert_eq!(carrier.meshes(), [MeshHandle::NONE, MeshHandle::NONE, merged]);
        // the same levels are the same component, whatever level each was last drawn at
        assert_eq!(
            MeshLod::from_levels(1.0, &[Some(full), Some(mid)]),
            MeshLod::new(1.0, &[full, mid])
        );
        assert_ne!(part, carrier);
        // more levels than there can be: the rest is left out
        let many = MeshLod::from_levels(1.0, &[None, Some(full), None, Some(mid), Some(merged)]);
        assert_eq!(many.meshes(), [MeshHandle::NONE, full, MeshHandle::NONE, mid]);
    }

    /// A model of two parts and a carrier of its merged mesh: far away the carrier alone is
    /// drawn, nearer the parts alone, and at no distance both or neither, going out and coming
    /// back (the two directions change at different distances: the hysteresis).
    #[test]
    fn siblings_swap_parts_for_the_merged_mesh_in_the_same_frame() {
        let [full, mid, merged] = handles();
        let mut world = World::new();
        let resources = Resources::default();
        // 720 px tall, 60 degrees: a radius-1 sphere at distance d is 624 / d px, so the far
        // level (under 20 px) starts near d = 31; with the hysteresis at 34.3 going out and at
        // 28.4 coming back
        world.spawn((Camera3d::default(), GlobalTransform(Mat4::IDENTITY)));
        let at = |z: f32| GlobalTransform(Transform::from_xyz(0.0, 0.0, -z).matrix());
        let part = MeshLod::from_levels(1.0, &[Some(full), Some(mid), None]);
        // a part too simple to have a simpler mesh repeats its full one
        let plain_part = MeshLod::from_levels(1.0, &[Some(full), Some(full), None]);
        let carrier = MeshLod::from_levels(1.0, &[None, None, Some(merged)]);
        let entities = [
            world.spawn((part, Mesh3d(full), at(5.0))),
            world.spawn((plain_part, Mesh3d(full), at(5.0))),
            world.spawn((carrier, Mesh3d(MeshHandle::NONE), at(5.0))),
        ];
        let step = |world: &mut World, d: f32| {
            for e in entities {
                *world.get::<&mut GlobalTransform>(e).unwrap() = at(d);
            }
            select_lods(world, &resources);
            let [a, b, c] = entities.map(|e| world.get::<&Mesh3d>(e).unwrap().0);
            let far = c == merged;
            assert_eq!(
                c.is_none(),
                !far,
                "the carrier draws the merged mesh or nothing (at {d})"
            );
            assert_eq!(
                (a.is_none(), b.is_none()),
                (far, far),
                "parts and carrier disagree at {d}"
            );
            assert!(far || (b == full && (a == full || a == mid)), "at {d}");
            far
        };
        assert!(!step(&mut world, 5.0));
        let distances: Vec<f32> = (0..=400).map(|i| 5.0 + i as f32 * 0.1).collect();
        let out = distances.iter().copied().find(|d| step(&mut world, *d)).unwrap();
        assert!((34.0..35.0).contains(&out), "merged from {out}");
        assert!(step(&mut world, 45.0));
        let back = distances.iter().rev().copied().find(|d| !step(&mut world, *d)).unwrap();
        assert!((27.5..28.5).contains(&back), "parts again from {back}");
        assert!(!step(&mut world, 5.0));
        // levels of detail off: the parts, never the merged mesh
        let mut off = Resources::default();
        off.insert(LodSettings {
            enabled: false,
            ..LodSettings::default()
        });
        for e in entities {
            *world.get::<&mut GlobalTransform>(e).unwrap() = at(100.0);
        }
        select_lods(&mut world, &resources);
        assert_eq!(world.get::<&Mesh3d>(entities[2]).unwrap().0, merged);
        select_lods(&mut world, &off);
        let [a, b, c] = entities.map(|e| world.get::<&Mesh3d>(e).unwrap().0);
        assert_eq!((a, b, c), (full, full, MeshHandle::NONE));
    }

    /// An entity added to a model that sits inside the hysteresis band starts from its own mesh
    /// and lands one level away from its siblings; started from a sibling's level it is with
    /// them from its first frame.
    #[test]
    fn a_late_sibling_starts_at_the_level_of_the_others() {
        let [full, mid, merged] = handles();
        let mut world = World::new();
        let resources = Resources::default();
        world.spawn((Camera3d::default(), GlobalTransform(Mat4::IDENTITY)));
        let at = |z: f32| GlobalTransform(Transform::from_xyz(0.0, 0.0, -z).matrix());
        let part = MeshLod::from_levels(1.0, &[Some(full), Some(mid), None]);
        let carrier_lod = MeshLod::from_levels(1.0, &[None, None, Some(merged)]);
        let first = world.spawn((part, Mesh3d(full), at(45.0)));
        let carrier = world.spawn((carrier_lod, Mesh3d(MeshHandle::NONE), at(45.0)));
        let mesh = |world: &World, e| world.get::<&Mesh3d>(e).unwrap().0;
        select_lods(&mut world, &resources);
        // back to 31: 20.1 px, inside the band of the 20 px threshold, so the far level stays
        for e in [first, carrier] {
            *world.get::<&mut GlobalTransform>(e).unwrap() = at(31.0);
        }
        select_lods(&mut world, &resources);
        assert_eq!((mesh(&world, first), mesh(&world, carrier)), (MeshHandle::NONE, merged));
        // a part added now picks the middle level by itself: drawn on top of the merged mesh
        let alone = world.spawn((part, Mesh3d(full), at(31.0)));
        // started from a sibling's level it draws nothing, as they do; and a carrier made
        // again goes on drawing the merged mesh
        let sibling = *world.get::<&MeshLod>(first).unwrap();
        let late = world.spawn((part.with_level_of(&sibling), Mesh3d(full), at(31.0)));
        *world.get::<&mut MeshLod>(carrier).unwrap() = carrier_lod.with_level_of(&sibling);
        select_lods(&mut world, &resources);
        assert_eq!(mesh(&world, alone), mid);
        assert_eq!((mesh(&world, late), mesh(&world, carrier)), (MeshHandle::NONE, merged));
        // from there it changes with the others
        for e in [first, carrier, late] {
            *world.get::<&mut GlobalTransform>(e).unwrap() = at(27.0);
        }
        select_lods(&mut world, &resources);
        assert_eq!(
            [first, late, carrier].map(|e| mesh(&world, e)),
            [mid, mid, MeshHandle::NONE]
        );
        // a component the renderer has not seen has no level to give: the entity starts from
        // its own mesh, as without it
        let unseen = world.spawn((part.with_level_of(&part), Mesh3d(full), at(31.0)));
        select_lods(&mut world, &resources);
        assert_eq!(mesh(&world, unseen), mid);
    }

    /// With a renderer, a level whose mesh is not uploaded is not drawn while another level
    /// is: the nearest uploaded one stands in, and the wanted one takes over when it arrives,
    /// also inside the hysteresis band, where a level read back from the stand-in would stick.
    #[test]
    fn a_level_that_is_not_uploaded_is_stood_in_for_by_the_nearest_that_is() {
        let renderer = match pollster::block_on(Renderer::new_headless(1280, 720)) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("skipping GPU test: no adapter available ({e})");
                return;
            }
        };
        let mut resources = Resources::default();
        resources.insert(renderer);
        resources.insert(RenderAssets::default());
        let upload = |resources: &mut Resources| {
            let mut assets = std::mem::take(resources.get_mut::<RenderAssets>().unwrap());
            resources.get_mut::<Renderer>().unwrap().upload_assets(&mut assets);
            *resources.get_mut::<RenderAssets>().unwrap() = assets;
        };
        let add = |resources: &mut Resources| {
            resources
                .get_mut::<RenderAssets>()
                .unwrap()
                .add_mesh(MeshData::cube(1.0))
        };
        // only the simplest level is on the GPU
        let low = add(&mut resources);
        upload(&mut resources);
        let (full, mid) = (add(&mut resources), add(&mut resources));
        let merged = add(&mut resources);

        let mut world = World::new();
        world.spawn((Camera3d::default(), GlobalTransform(Mat4::IDENTITY)));
        let at = |z: f32| GlobalTransform(Transform::from_xyz(0.0, 0.0, -z).matrix());
        let lod = MeshLod::new(1.0, &[full, mid, low]);
        // 624 / d px: 5 is well inside the full level, 11.5 (54 px) inside the band under its
        // threshold, where the full mesh is kept and the second level is not left for the
        // first, and 20 inside the second level
        let near = world.spawn((lod, Mesh3d(full), at(5.0)));
        let band = world.spawn((lod, Mesh3d(full), at(11.5)));
        let middle = world.spawn((lod, Mesh3d(full), at(20.0)));
        // a carrier whose only mesh is not uploaded has nothing to stand in: a level that
        // draws nothing is never chosen in place of a mesh
        let carrier = world.spawn((
            MeshLod::from_levels(1.0, &[None, None, Some(merged)]),
            Mesh3d(MeshHandle::NONE),
            at(100.0),
        ));
        // and a part far away draws nothing because that is its level, uploaded or not
        let part = world.spawn((
            MeshLod::from_levels(1.0, &[Some(full), Some(mid), None]),
            Mesh3d(full),
            at(100.0),
        ));
        let mesh = |world: &World, e| world.get::<&Mesh3d>(e).unwrap().0;
        for _ in 0..2 {
            select_lods(&mut world, &resources);
            assert_eq!([near, band, middle].map(|e| mesh(&world, e)), [low, low, low]);
            assert_eq!((mesh(&world, carrier), mesh(&world, part)), (merged, MeshHandle::NONE));
        }
        // everything arrives: each draws the level its size asks for, the one in the band its
        // full mesh (from the stand-in, the third level, it would have stopped at the second)
        upload(&mut resources);
        select_lods(&mut world, &resources);
        assert_eq!([near, band, middle].map(|e| mesh(&world, e)), [full, full, mid]);
        assert_eq!(mesh(&world, carrier), merged);

        // of two levels equally near the simpler one stands in; a nearer one wins over both
        let wanted = add(&mut resources);
        let lod = MeshLod::new(1.0, &[full, wanted, low]);
        let e = world.spawn((lod, Mesh3d(full), at(20.0)));
        select_lods(&mut world, &resources);
        assert_eq!(mesh(&world, e), low);
        let far = world.spawn((MeshLod::new(1.0, &[full, mid, wanted]), Mesh3d(full), at(100.0)));
        select_lods(&mut world, &resources);
        assert_eq!(mesh(&world, far), mid);
        // a mesh whose update waits still has its previous copy: it is drawn, not stood in for
        let assets = resources.get_mut::<RenderAssets>().unwrap();
        assert!(assets.update_mesh(mid, MeshData::cube(2.0)) && !assets.is_mesh_uploaded(mid));
        select_lods(&mut world, &resources);
        assert_eq!((mesh(&world, middle), mesh(&world, far)), (mid, mid));
        upload(&mut resources);
        select_lods(&mut world, &resources);
        assert_eq!((mesh(&world, e), mesh(&world, far)), (wanted, wanted));
        assert_eq!(resources.get::<Renderer>().unwrap().gpu_error_count(), 0);
    }
}
