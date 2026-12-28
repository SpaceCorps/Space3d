//! [`Place`].

use space3d_core::glam::{Mat4, Quat, Vec3};
use space3d_core::hecs::{Entity, World};
use space3d_core::{Parent, Transform};
use space3d_scene::compose_transforms;
use std::collections::HashSet;

/// Where something is in the world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    /// The matrix to world space.
    pub matrix: Mat4,
    /// The same as a transform: exact, unless something above is stretched and what is below turned.
    pub transform: Transform,
}

impl Place {
    /// The middle of the world, where entities without a parent start from.
    pub const ORIGIN: Self = Self {
        matrix: Mat4::IDENTITY,
        transform: Transform::IDENTITY,
    };

    /// Where `entity` is by its own and its parents' `Transform`s as they are now. (Its
    /// `GlobalTransform` is as old as the last frame.) In a ring of parents each counts once.
    pub fn of(world: &World, entity: Entity) -> Self {
        let mut up = vec![entity];
        let mut seen = HashSet::from([entity]);
        while let Ok(parent) = world.get::<&Parent>(up[up.len() - 1]).map(|p| p.0) {
            if !world.contains(parent) || !seen.insert(parent) {
                break;
            }
            up.push(parent);
        }
        let mut place = Self::ORIGIN;
        for &e in up.iter().rev() {
            let own = world.get::<&Transform>(e).map_or(Transform::IDENTITY, |t| *t);
            place = Self {
                matrix: place.matrix * own.matrix(),
                transform: compose_transforms(&place.transform, &own),
            };
        }
        place
    }

    /// A place by its transform in the world.
    pub fn at(transform: Transform) -> Self {
        Self {
            matrix: transform.matrix(),
            transform,
        }
    }

    /// The `Transform` that puts something here when its parent is at `parent`. Below a parent that
    /// is stretched and turned that is as near as a `Transform` can get. `None` when it cannot be
    /// said: a parent without any size, or numbers that are too large.
    pub fn under(&self, parent: &Self) -> Option<Transform> {
        let (here, above) = (&self.transform, &parent.transform);
        let back = above.rotation.inverse();
        let by_parts = Transform {
            translation: back * (here.translation - above.translation) / above.scale,
            rotation: (back * here.rotation).normalize(),
            scale: here.scale / above.scale,
        };
        if parent.off(&by_parts, &self.matrix).is_some_and(|off| off < 1e-4) {
            return Some(tidy(by_parts));
        }
        let (scale, rotation, translation) = (parent.matrix.inverse() * self.matrix).to_scale_rotation_translation();
        let by_matrix = Transform {
            translation,
            rotation: rotation.normalize(),
            scale,
        };
        let nearest = [by_parts, by_matrix]
            .into_iter()
            .filter_map(|local| Some((parent.off(&local, &self.matrix)?, local)))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        nearest.map(|(_, local)| tidy(local))
    }

    /// How far something with the transform `local` under this is from `wanted`, as a part of the
    /// largest number there. `None` when any of the numbers makes no sense.
    fn off(&self, local: &Transform, wanted: &Mat4) -> Option<f32> {
        let got = self.matrix * local.matrix();
        let sane = local.translation.is_finite() && local.scale.is_finite() && local.rotation.is_finite();
        if !sane || !got.is_finite() || !wanted.is_finite() {
            return None;
        }
        let wanted = wanted.to_cols_array();
        let most = wanted.iter().fold(1e-3f32, |most, v| most.max(v.abs()));
        let pairs = got.to_cols_array().into_iter().zip(wanted);
        let off = pairs.fold(0.0f32, |off, (a, b)| off.max((a - b).abs()));
        Some(off / most)
    }
}

/// Without the noise of the arithmetic: `1.0` and not `0.99999994`.
fn tidy(local: Transform) -> Transform {
    let round = |v: f32| {
        let short = ((f64::from(v) * 1e5).round() / 1e5) as f32;
        if (short - v).abs() <= v.abs() * 1e-6 + 1e-7 {
            short
        } else {
            v
        }
    };
    let vec = |v: Vec3| Vec3::new(round(v.x), round(v.y), round(v.z));
    let turn = |v: f32| {
        let whole = v.round();
        if (whole - v).abs() < 1e-6 { whole } else { v }
    };
    let q = local.rotation;
    Transform {
        translation: vec(local.translation),
        rotation: Quat::from_xyzw(turn(q.x), turn(q.y), turn(q.z), turn(q.w)),
        scale: vec(local.scale),
    }
}
