use glam::{Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transform {
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform {
    pub const IDENTITY: Self = Self {
        translation: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    };

    pub fn from_xyz(x: f32, y: f32, z: f32) -> Self {
        Self {
            translation: Vec3::new(x, y, z),
            ..Self::IDENTITY
        }
    }
    pub fn with_rotation(mut self, r: Quat) -> Self {
        self.rotation = r;
        self
    }
    pub fn with_scale(mut self, s: Vec3) -> Self {
        self.scale = s;
        self
    }
    pub fn looking_at(mut self, target: Vec3, up: Vec3) -> Self {
        let m = glam::camera::rh::view::look_at_mat4(self.translation, target, up).inverse();
        self.rotation = Quat::from_mat4(&m);
        self
    }
    pub fn matrix(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.translation)
    }
    pub fn forward(&self) -> Vec3 {
        self.rotation * Vec3::NEG_Z
    }
}

/// World-space matrix, written by the core `PostUpdate` transform system.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GlobalTransform(pub Mat4);

/// Optional parent link; child `GlobalTransform = parent.Global * child.Transform`.
#[derive(Clone, Copy, Debug)]
pub struct Parent(pub hecs::Entity);

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Name(pub String);

type Roots = hecs::Without<(hecs::Entity, &'static Transform, Option<&'static mut GlobalTransform>), &'static Parent>;

/// Only cache archetype matches. Matrices and parent links always come from this pass.
#[derive(Default)]
struct TransformQueries {
    roots: hecs::PreparedQuery<Roots>,
    children: hecs::PreparedQuery<(hecs::Entity, &'static Parent, &'static Transform)>,
    globals: hecs::PreparedQuery<(&'static mut GlobalTransform, hecs::Satisfies<&'static Parent>)>,
}

thread_local! {
    static QUERIES: std::cell::Cell<Option<TransformQueries>> = const { std::cell::Cell::new(None) };
}

/// Propagates `Transform` → `GlobalTransform` (supports one-level-deep and
/// deeper hierarchies via iterative resolution). The prepared queries are reused while the
/// world's archetypes stay the same.
pub fn propagate_transforms(world: &mut hecs::World) {
    // Roots first.
    let mut missing = Vec::new();
    let mut queries = QUERIES.take().unwrap_or_default();
    for (e, t, g) in queries.roots.query_mut(world) {
        match g {
            Some(g) => g.0 = t.matrix(),
            None => missing.push((e, GlobalTransform(t.matrix()))),
        }
    }
    for (e, g) in missing.drain(..) {
        let _ = world.insert_one(e, g);
    }
    // Read local transforms and update the disjoint global column in one pass.
    // Avoid staging a matrix per child. A second pass is only needed for nested parents.
    for depth in 0..32 {
        let mut changed = false;
        let mut any_nested = false;
        {
            let mut query = queries.globals.query(world);
            let mut globals = query.view();
            let mut last: Option<(hecs::Entity, bool, Option<Mat4>)> = None;
            for (e, p, t) in queries.children.query(world).iter() {
                let (nested, pg) = match last {
                    Some((parent, nested, pg)) if parent == p.0 => (nested, pg),
                    _ => {
                        // The global view already knows the parent's archetype. Only a
                        // missing global needs a separate check: a new nested parent
                        // may receive its first matrix at the end of this pass.
                        let (nested, pg) = match globals.get_mut(p.0) {
                            Some((g, nested)) => (nested, Some(g.0)),
                            None => (world.satisfies::<&Parent>(p.0), None),
                        };
                        last = Some((p.0, nested, pg));
                        (nested, pg)
                    }
                };
                any_nested |= nested;
                if depth > 0 && !nested {
                    continue;
                }
                let Some(pg) = pg else { continue };
                let new = pg * t.matrix();
                match globals.get_mut(e) {
                    Some((g, _)) => {
                        if g.0 != new {
                            g.0 = new;
                            changed = true;
                        }
                    }
                    None => missing.push((e, GlobalTransform(new))),
                }
            }
        }
        for (e, g) in missing.drain(..) {
            let _ = world.insert_one(e, g);
            changed = true;
        }
        if !changed || !any_nested {
            break;
        }
    }
    QUERIES.set(Some(queries));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The parts of a model follow its root, a part of a part follows both, a child whose parent is gone stays where it was, and a
    /// second world's hierarchy is settled as well as the first's (the view's query is kept between calls, and made again for a world
    /// whose archetypes are others).
    #[test]
    fn children_follow_their_parents_in_every_world() {
        let mut world = hecs::World::new();
        let root =
            world
                .spawn((Transform::from_xyz(10.0, 0.0, 0.0)
                    .with_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2)),));
        let part = world.spawn((Transform::from_xyz(0.0, 0.0, -2.0), Parent(root)));
        let tip = world.spawn((Transform::from_xyz(0.0, 1.0, 0.0), Parent(part), Name("tip".into())));
        let orphan_parent = world.spawn((Transform::from_xyz(0.0, 5.0, 0.0),));
        let orphan = world.spawn((Transform::from_xyz(1.0, 0.0, 0.0), Parent(orphan_parent)));
        let at = |world: &hecs::World, e| world.get::<&GlobalTransform>(e).unwrap().0.w_axis.truncate();
        propagate_transforms(&mut world);
        // (a quarter turn about Y takes -Z to -X)
        assert!(
            at(&world, part).distance(Vec3::new(8.0, 0.0, 0.0)) < 1e-5,
            "{}",
            at(&world, part)
        );
        assert!(
            at(&world, tip).distance(Vec3::new(8.0, 1.0, 0.0)) < 1e-5,
            "{}",
            at(&world, tip)
        );
        assert!(at(&world, orphan).distance(Vec3::new(1.0, 5.0, 0.0)) < 1e-5);
        // The root moves: both follow in one call; the orphan's parent is despawned: it keeps its last place
        world.get::<&mut Transform>(root).unwrap().translation.y = 3.0;
        world.despawn(orphan_parent).unwrap();
        propagate_transforms(&mut world);
        assert!(
            at(&world, tip).distance(Vec3::new(8.0, 4.0, 0.0)) < 1e-5,
            "{}",
            at(&world, tip)
        );
        assert!(at(&world, orphan).distance(Vec3::new(1.0, 5.0, 0.0)) < 1e-5);
        // Another world, with other archetypes, between two calls for the first
        let mut other = hecs::World::new();
        let a = other.spawn((Name("a".into()), Transform::from_xyz(1.0, 2.0, 3.0)));
        let b = other.spawn((Transform::from_xyz(1.0, 0.0, 0.0), Parent(a), Name("b".into())));
        propagate_transforms(&mut other);
        assert!(at(&other, b).distance(Vec3::new(2.0, 2.0, 3.0)) < 1e-5);
        world.get::<&mut Transform>(part).unwrap().translation.z = -4.0;
        propagate_transforms(&mut world);
        assert!(
            at(&world, tip).distance(Vec3::new(6.0, 4.0, 0.0)) < 1e-5,
            "{}",
            at(&world, tip)
        );
    }

    #[test]
    fn reparenting_and_recycled_slots_use_current_links_and_matrices() {
        let mut world = hecs::World::new();
        let base = Transform::from_xyz(3.0, -4.0, 7.0)
            .with_rotation(Quat::from_rotation_z(0.7))
            .with_scale(Vec3::new(1.0, 2.0, 0.5));
        let root = world.spawn((base,));
        let joint = Transform::from_xyz(-1.0, 3.0, 2.0);
        let part = world.spawn((joint, Parent(root)));
        let local = Transform::from_xyz(4.0, -2.0, 1.0);
        let tip = world.spawn((local, Parent(part)));
        let matrix = |w: &hecs::World| w.get::<&GlobalTransform>(tip).unwrap().0;
        propagate_transforms(&mut world);
        assert_eq!(matrix(&world), base.matrix() * joint.matrix() * local.matrix());

        // Reuse the same archetypes. The new parent has a global but no local pose.
        let external = world.spawn((GlobalTransform(Mat4::IDENTITY),));
        world.get::<&mut Parent>(tip).unwrap().0 = external;
        propagate_transforms(&mut world);
        assert_eq!(matrix(&world), local.matrix());
        world.get::<&mut GlobalTransform>(external).unwrap().0 = base.matrix();
        propagate_transforms(&mut world);
        let held = base.matrix() * local.matrix();
        assert_eq!(matrix(&world), held);

        world.despawn(external).unwrap();
        let replacement = world.spawn((GlobalTransform(Mat4::IDENTITY),));
        assert_eq!(external.id(), replacement.id());
        propagate_transforms(&mut world);
        assert_eq!(matrix(&world), held);

        // A missing parent matrix is created after the child pass. The tip must
        // see it within this call, even if its own global is missing too.
        world.get::<&mut Parent>(tip).unwrap().0 = part;
        world.remove_one::<GlobalTransform>(part).unwrap();
        world.remove_one::<GlobalTransform>(tip).unwrap();
        propagate_transforms(&mut world);
        assert_eq!(matrix(&world), base.matrix() * joint.matrix() * local.matrix());
    }
}
