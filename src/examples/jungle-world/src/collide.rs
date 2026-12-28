//! Collisions of the jungle: turned boxes (walls, floors, steps), upright cylinders (trunks,
//! columns), slopes under the stairs and the ground, in a grid of cells. Walking, ray casts for
//! shots and sight lines.

use crate::terrain;
use glam::{Quat, Vec2, Vec3};
use std::collections::HashMap;

/// What a shot hit (it decides the dust).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Ground,
    Stone,
    Wood,
    Metal,
    Water,
}

#[derive(Clone, Copy, Debug)]
pub enum Shape {
    /// A box turned by `yaw` around the vertical.
    Box { center: Vec3, half: Vec3, yaw: f32 },
    /// An upright cylinder from `base` up.
    Cylinder { base: Vec3, radius: f32, height: f32 },
    /// A slope for feet only: what a staircase is to walk on. It runs from the middle of its low
    /// edge to the middle of its high one, and reaches `thick` below its surface.
    Ramp {
        foot: Vec3,
        head: Vec3,
        half_width: f32,
        thick: f32,
    },
}

#[derive(Clone, Copy, Debug)]
pub struct Solid {
    pub shape: Shape,
    pub surface: Surface,
    /// Whether bodies meet it, or only shots and eyes.
    walked: bool,
}

impl Solid {
    pub fn block(center: Vec3, half: Vec3, yaw: f32, surface: Surface) -> Self {
        Self {
            shape: Shape::Box { center, half, yaw },
            surface,
            walked: true,
        }
    }

    pub fn column(base: Vec3, radius: f32, height: f32, surface: Surface) -> Self {
        Self {
            shape: Shape::Cylinder { base, radius, height },
            surface,
            walked: true,
        }
    }

    pub fn ramp(foot: Vec3, head: Vec3, half_width: f32, thick: f32, surface: Surface) -> Self {
        Self {
            shape: Shape::Ramp {
                foot,
                head,
                half_width,
                thick,
            },
            surface,
            walked: true,
        }
    }

    /// Bodies pass it by: a step of a stair, which is walked on the slope laid over it.
    pub fn unwalked(mut self) -> Self {
        self.walked = false;
        self
    }

    /// The underside and the top at (or nearest to) `p`.
    fn span(&self, p: Vec2) -> (f32, f32) {
        match self.shape {
            Shape::Box { center, half, .. } => (center.y - half.y, center.y + half.y),
            Shape::Cylinder { base, height, .. } => (base.y, base.y + height),
            Shape::Ramp { foot, head, thick, .. } => {
                let along = Vec2::new(head.x - foot.x, head.z - foot.z);
                let t = (p - Vec2::new(foot.x, foot.z)).dot(along) / along.length_squared();
                let top = foot.y + (head.y - foot.y) * t.clamp(0.0, 1.0);
                (top - thick, top)
            }
        }
    }

    /// What of this stands in the way of a body between `low` (it steps over anything lower)
    /// and `high`. Of a ramp only the stretch at that height: walking under the high end of a
    /// flight one is stopped where it comes down, not thrown out of the side of all of it.
    fn in_the_way(&self, low: f32, high: f32) -> Option<Self> {
        match self.shape {
            Shape::Ramp {
                foot,
                head,
                half_width,
                thick,
            } => {
                let rise = head.y - foot.y;
                let from = ((low - foot.y) / rise).max(0.0);
                let to = ((high + thick - foot.y) / rise).min(1.0);
                (from < to).then(|| {
                    Self::ramp(
                        foot.lerp(head, from),
                        foot.lerp(head, to),
                        half_width,
                        thick,
                        self.surface,
                    )
                })
            }
            _ => {
                let (bottom, top) = self.span(Vec2::ZERO);
                (top > low && bottom < high).then_some(*self)
            }
        }
    }

    /// A ramp's footprint as a turned rectangle: its middle, half widths and heading.
    fn flat_ramp(foot: Vec3, head: Vec3, half_width: f32) -> (Vec3, Vec3, f32) {
        let along = Vec2::new(head.x - foot.x, head.z - foot.z);
        let half = Vec3::new(half_width, 0.0, along.length() * 0.5);
        ((foot + head) * 0.5, half, along.x.atan2(along.y))
    }

    fn footprint(&self) -> (Vec2, Vec2) {
        let turned = |center: Vec3, half: Vec3, yaw: f32| {
            let (s, c) = yaw.sin_cos();
            let e = Vec2::new(c.abs() * half.x + s.abs() * half.z, s.abs() * half.x + c.abs() * half.z);
            let p = Vec2::new(center.x, center.z);
            (p - e, p + e)
        };
        match self.shape {
            Shape::Box { center, half, yaw } => turned(center, half, yaw),
            Shape::Cylinder { base, radius, .. } => {
                let p = Vec2::new(base.x, base.z);
                (p - Vec2::splat(radius), p + Vec2::splat(radius))
            }
            Shape::Ramp {
                foot, head, half_width, ..
            } => {
                let (center, half, yaw) = Self::flat_ramp(foot, head, half_width);
                turned(center, half, yaw)
            }
        }
    }

    /// How far to move a circle at `p` so that it no longer overlaps the footprint.
    fn push_out(&self, p: Vec2, radius: f32) -> Option<Vec2> {
        let (center, half, yaw) = match self.shape {
            Shape::Cylinder { base, radius: r, .. } => {
                let d = p - Vec2::new(base.x, base.z);
                let l = d.length();
                return (l < r + radius).then(|| d.normalize_or(Vec2::X) * (r + radius - l));
            }
            Shape::Box { center, half, yaw } => (center, half, yaw),
            Shape::Ramp {
                foot, head, half_width, ..
            } => Self::flat_ramp(foot, head, half_width),
        };
        let rot = Quat::from_rotation_y(yaw);
        let local = rot.inverse() * (Vec3::new(p.x, center.y, p.y) - center);
        let q = Vec2::new(local.x, local.z);
        let h = Vec2::new(half.x, half.z);
        let nearest = q.clamp(-h, h);
        let d = q - nearest;
        let push = if d.length_squared() > 1e-8 {
            let l = d.length();
            if l >= radius {
                return None;
            }
            d / l * (radius - l)
        } else {
            // Inside: leave by the closest side.
            let gap = h - q.abs();
            if gap.x < gap.y {
                Vec2::new(q.x.signum() * (gap.x + radius), 0.0)
            } else {
                Vec2::new(0.0, q.y.signum() * (gap.y + radius))
            }
        };
        let w = rot * Vec3::new(push.x, 0.0, push.y);
        Some(Vec2::new(w.x, w.z))
    }

    /// Ray entry distance and surface normal.
    fn ray(&self, origin: Vec3, dir: Vec3, max: f32) -> Option<(f32, Vec3)> {
        match self.shape {
            Shape::Box { center, half, yaw } => {
                let rot = Quat::from_rotation_y(yaw);
                let inv = rot.inverse();
                let o = inv * (origin - center);
                let d = inv * dir;
                let (mut near, mut far) = (0.0f32, max);
                let mut normal = Vec3::ZERO;
                for axis in 0..3 {
                    if d[axis].abs() < 1e-8 {
                        if o[axis].abs() > half[axis] {
                            return None;
                        }
                        continue;
                    }
                    let a = (-half[axis] - o[axis]) / d[axis];
                    let b = (half[axis] - o[axis]) / d[axis];
                    let (t0, t1) = if a < b { (a, b) } else { (b, a) };
                    if t0 > near {
                        near = t0;
                        normal = Vec3::ZERO;
                        normal[axis] = -d[axis].signum();
                    }
                    far = far.min(t1);
                    if near > far {
                        return None;
                    }
                }
                (normal != Vec3::ZERO).then(|| (near, rot * normal))
            }
            Shape::Cylinder { base, radius, height } => {
                let o = Vec2::new(origin.x - base.x, origin.z - base.z);
                let d = Vec2::new(dir.x, dir.z);
                let a = d.length_squared();
                if a < 1e-8 {
                    return None;
                }
                let b = o.dot(d);
                let c = o.length_squared() - radius * radius;
                let disc = b * b - a * c;
                if disc < 0.0 {
                    return None;
                }
                let t = (-b - disc.sqrt()) / a;
                if t < 0.0 || t > max {
                    return None;
                }
                let y = origin.y + dir.y * t;
                if y < base.y || y > base.y + height {
                    return None;
                }
                let n = o + d * t;
                Some((t, Vec3::new(n.x, 0.0, n.y).normalize_or(Vec3::X)))
            }
            // Shots meet the steps drawn there.
            Shape::Ramp { .. } => None,
        }
    }
}

const CELL: f32 = 8.0;
/// The height of a ledge one walks up without jumping.
pub const STEP: f32 = 0.55;

#[derive(Default)]
pub struct Solids {
    list: Vec<Solid>,
    grid: HashMap<(i32, i32), Vec<u32>>,
}

#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub t: f32,
    pub point: Vec3,
    pub normal: Vec3,
    pub surface: Surface,
}

fn cell(v: f32) -> i32 {
    (v / CELL).floor() as i32
}

impl Solids {
    pub fn add(&mut self, s: Solid) {
        let id = self.list.len() as u32;
        let (lo, hi) = s.footprint();
        for z in cell(lo.y)..=cell(hi.y) {
            for x in cell(lo.x)..=cell(hi.x) {
                self.grid.entry((x, z)).or_default().push(id);
            }
        }
        self.list.push(s);
    }

    /// Whether the map has no obstacles. Ground and water are always present.
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// The number of obstacles registered on this map.
    pub fn len(&self) -> usize {
        self.list.len()
    }

    fn near(&self, p: Vec2, radius: f32) -> impl Iterator<Item = &Solid> {
        let (x0, x1) = (cell(p.x - radius), cell(p.x + radius));
        let (z0, z1) = (cell(p.y - radius), cell(p.y + radius));
        let mut seen: Vec<u32> = Vec::new();
        for z in z0..=z1 {
            for x in x0..=x1 {
                if let Some(ids) = self.grid.get(&(x, z)) {
                    for &i in ids {
                        if !seen.contains(&i) {
                            seen.push(i);
                        }
                    }
                }
            }
        }
        seen.into_iter().map(|i| &self.list[i as usize])
    }

    /// The highest thing to stand on under a body whose feet are at `feet`.
    pub fn floor(&self, p: Vec2, radius: f32, feet: f32) -> (f32, Surface) {
        let ground = terrain::height(p.x, p.y);
        let kind = if ground < terrain::WATER {
            Surface::Water
        } else {
            Surface::Ground
        };
        let mut best = (ground, kind);
        for s in self.near(p, radius).filter(|s| s.walked) {
            let (_, top) = s.span(p);
            // Trunks are not for standing on.
            if matches!(s.shape, Shape::Cylinder { height, .. } if height > 3.0) {
                continue;
            }
            if top <= feet + STEP && top > best.0 && s.push_out(p, radius * 0.6).is_some() {
                best = (top, s.surface);
            }
        }
        best
    }

    /// The underside of whatever is above a head at `head`.
    pub fn ceiling(&self, p: Vec2, radius: f32, head: f32) -> f32 {
        let mut best = f32::MAX;
        for s in self.near(p, radius).filter(|s| s.walked) {
            let (bottom, _) = s.span(p);
            if bottom >= head - 0.3 && bottom < best && s.push_out(p, radius * 0.8).is_some() {
                best = bottom;
            }
        }
        best
    }

    /// Move a body (feet position) sideways, sliding along whatever stands in the way.
    pub fn walk(&self, feet: Vec3, delta: Vec2, radius: f32, tall: f32) -> Vec3 {
        let mut p = Vec2::new(feet.x, feet.z);
        let steps = (delta.length() / (radius * 0.5)).ceil().max(1.0) as u32;
        for _ in 0..steps {
            p += delta / steps as f32;
            for _ in 0..3 {
                let mut moved = false;
                for s in self.near(p, radius + 0.2).filter(|s| s.walked) {
                    let Some(wall) = s.in_the_way(feet.y + STEP, feet.y + tall) else {
                        continue;
                    };
                    if let Some(push) = wall.push_out(p, radius) {
                        p += push;
                        moved = true;
                    }
                }
                if !moved {
                    break;
                }
            }
        }
        Vec3::new(p.x, feet.y, p.y)
    }

    /// The first thing a ray meets within `max` metres.
    pub fn cast(&self, origin: Vec3, dir: Vec3, max: f32) -> Option<Hit> {
        let dir = dir.normalize_or(Vec3::NEG_Z);
        let mut best: Option<(f32, Vec3, Surface)> = None;
        // Walk the cells along the ray.
        let flat = Vec2::new(dir.x, dir.z).length();
        let reach = (max * flat / (CELL * 0.5)).ceil() as u32;
        let mut seen: Vec<u32> = Vec::new();
        for k in 0..=reach {
            let t = if reach == 0 { 0.0 } else { max * k as f32 / reach as f32 };
            if best.is_some_and(|b| b.0 < t - CELL) {
                break;
            }
            let p = origin + dir * t;
            for dz in -1..=1 {
                for dx in -1..=1 {
                    let Some(ids) = self.grid.get(&(cell(p.x) + dx, cell(p.z) + dz)) else {
                        continue;
                    };
                    for &i in ids {
                        if seen.contains(&i) {
                            continue;
                        }
                        seen.push(i);
                        let s = &self.list[i as usize];
                        if let Some((t, n)) = s.ray(origin, dir, max)
                            && best.is_none_or(|b| t < b.0)
                        {
                            best = Some((t, n, s.surface));
                        }
                    }
                }
            }
        }
        // The ground and the water.
        let limit = best.map_or(max, |b| b.0);
        let under = |t: f32| {
            let p = origin + dir * t;
            let g = terrain::height(p.x, p.z);
            p.y < g.max(terrain::WATER)
        };
        let mut t = 0.0;
        while t < limit {
            let next = (t + 0.6 + t * 0.02).min(limit);
            if under(next) {
                let (mut a, mut b) = (t, next);
                for _ in 0..12 {
                    let m = (a + b) * 0.5;
                    if under(m) {
                        b = m;
                    } else {
                        a = m;
                    }
                }
                let p = origin + dir * b;
                let water = terrain::height(p.x, p.z) < terrain::WATER;
                let normal = if water { Vec3::Y } else { terrain::normal(p.x, p.z) };
                let surface = if water { Surface::Water } else { Surface::Ground };
                best = Some((b, normal, surface));
                break;
            }
            t = next;
        }
        best.map(|(t, normal, surface)| Hit {
            t,
            point: origin + dir * t,
            normal,
            surface,
        })
    }

    /// Whether nothing stands between two points.
    pub fn sees(&self, a: Vec3, b: Vec3) -> bool {
        let d = b - a;
        let l = d.length();
        self.cast(a, d, (l - 0.2).max(0.0)).is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wall() -> Solids {
        let mut s = Solids::default();
        // On the flat plaza, where the ground is at 0.
        s.add(Solid::block(
            Vec3::new(0.0, 1.0, -25.0),
            Vec3::new(3.0, 1.0, 0.5),
            0.0,
            Surface::Stone,
        ));
        s.add(Solid::column(Vec3::new(6.0, 0.0, -22.0), 0.8, 20.0, Surface::Wood));
        s.add(Solid::block(
            Vec3::new(-6.0, 0.2, -22.0),
            Vec3::new(1.0, 0.2, 1.0),
            0.0,
            Surface::Stone,
        ));
        s
    }

    #[test]
    fn walking_uses_the_stream_bed_but_shots_hit_the_water_surface() {
        let map = Solids::default();
        let z = terrain::stream_z(0.0);
        let (bed, kind) = map.floor(Vec2::new(0.0, z), 0.35, 0.0);
        assert_eq!(kind, Surface::Water);
        assert_eq!(bed, terrain::height(0.0, z));
        assert!(bed < terrain::WATER);

        let hit = map.cast(Vec3::new(0.0, 2.0, z), Vec3::NEG_Y, 5.0).unwrap();
        assert_eq!(hit.surface, Surface::Water);
        assert!((hit.point.y - terrain::WATER).abs() < 0.001);
        assert_eq!(hit.normal, Vec3::Y);
    }

    #[test]
    fn a_ledge_at_the_step_limit_is_walkable_but_a_higher_one_is_not() {
        for (height, expected) in [(STEP, STEP), (STEP + 0.01, 0.0)] {
            let mut map = Solids::default();
            map.add(Solid::block(
                Vec3::new(0.0, height * 0.5, -22.0),
                Vec3::new(1.0, height * 0.5, 1.0),
                0.0,
                Surface::Stone,
            ));
            let (floor, _) = map.floor(Vec2::new(0.0, -22.0), 0.35, 0.0);
            assert_eq!(floor, expected);
        }
    }

    #[test]
    fn walking_stops_at_walls_and_climbs_steps() {
        let s = wall();
        let end = s.walk(Vec3::new(0.0, 0.0, -22.0), Vec2::new(0.0, -6.0), 0.35, 1.8);
        assert!(end.z > -24.2 && end.z < -23.9, "{end}");
        let trunk = s.walk(Vec3::new(4.0, 0.0, -22.0), Vec2::new(4.0, 0.0), 0.35, 1.8);
        assert!(Vec2::new(trunk.x - 6.0, trunk.z + 22.0).length() >= 1.14, "{trunk}");
        // A 40 cm ledge does not block, and is stood on.
        let up = s.walk(Vec3::new(-3.5, 0.0, -22.0), Vec2::new(-2.5, 0.0), 0.35, 1.8);
        assert!((up.x + 6.0).abs() < 0.01, "{up}");
        assert!((s.floor(Vec2::new(up.x, up.z), 0.35, 0.0).0 - 0.4).abs() < 1e-3);
    }

    #[test]
    fn rays_hit_walls_trunks_and_ground() {
        let s = wall();
        let eye = Vec3::new(0.0, 1.5, -20.0);
        let h = s.cast(eye, Vec3::NEG_Z, 50.0).unwrap();
        assert_eq!(h.surface, Surface::Stone);
        assert!((h.t - 4.5).abs() < 1e-3 && h.normal.z > 0.9);
        let down = s.cast(eye, Vec3::new(0.0, -1.0, 0.2), 50.0).unwrap();
        assert_eq!(down.surface, Surface::Ground);
        assert!(down.point.y.abs() < 0.05, "{}", down.point);
        let trunk = s.cast(Vec3::new(0.0, 1.5, -22.0), Vec3::X, 50.0).unwrap();
        assert_eq!(trunk.surface, Surface::Wood);
        assert!(!s.sees(eye, Vec3::new(0.0, 1.5, -30.0)));
        assert!(s.sees(eye, Vec3::new(8.0, 1.5, -18.0)));
    }

    #[test]
    fn a_ramp_is_walked_up_but_not_through_and_lets_shots_by() {
        let mut s = Solids::default();
        // On the plaza: 3 m up over 4 m, northwards, and thin enough to walk under.
        let (foot, head) = (Vec3::new(0.0, 0.0, -22.0), Vec3::new(0.0, 3.0, -26.0));
        s.add(Solid::ramp(foot, head, 1.0, 0.4, Surface::Metal));
        let mut feet = foot;
        for _ in 0..40 {
            feet = s.walk(feet, Vec2::new(0.0, -0.08), 0.35, 1.8);
            feet.y = s.floor(Vec2::new(feet.x, feet.z), 0.35, feet.y).0;
        }
        assert!(feet.z < -25.0 && feet.y > 2.2, "{feet}");
        // From under its high end: stopped where it comes down to the head, not thrown aside.
        let under = s.walk(Vec3::new(0.2, 0.0, -26.0), Vec2::new(0.0, 3.0), 0.35, 1.8);
        assert!(
            (under.x - 0.2).abs() < 1e-3 && under.z < -24.9 && under.z > -25.6,
            "{under}"
        );
        // Its side is a wall where it is high.
        let side = s.walk(Vec3::new(2.5, 0.0, -24.0), Vec2::new(-2.0, 0.0), 0.35, 1.8);
        assert!((side.x - 1.35).abs() < 1e-2, "{side}");
        assert!(s.sees(Vec3::new(0.0, 1.0, -20.0), Vec3::new(0.0, 1.0, -30.0)));
    }
}
