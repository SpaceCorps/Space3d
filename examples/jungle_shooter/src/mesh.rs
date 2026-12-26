//! Building meshes: boxes, tapering tubes, leaf cards and bent leaf strips, noisy rocks.
//!
//! Vertex colors are sRGB-encoded and multiply the base color. Their alpha is the opacity of
//! cut-outs (the shadow pass reads it too), so it stays 1.

use crate::math::{Rng, noise3};
use space3d::prelude::*;

#[derive(Default, Clone)]
pub struct Mesh {
    pub m: MeshData,
}

/// Opaque white.
pub const WHITE: Vec4 = Vec4::ONE;

impl Mesh {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.m.indices.is_empty()
    }

    pub fn vertex(&mut self, p: Vec3, n: Vec3, uv: Vec2, c: Vec4) -> u32 {
        let i = self.m.positions.len() as u32;
        self.m.positions.push(p.into());
        self.m.normals.push(n.into());
        self.m.uvs.push(uv.into());
        self.m.colors.push(c.into());
        i
    }

    pub fn tri(&mut self, a: u32, b: u32, c: u32) {
        self.m.indices.extend([a, b, c]);
    }

    /// Corners counter-clockwise as seen from the front.
    pub fn quad(&mut self, a: u32, b: u32, c: u32, d: u32) {
        self.m.indices.extend([a, b, c, a, c, d]);
    }

    /// A box turned by `rot` around its center; UVs are in metres divided by `tile`.
    pub fn oriented_box(&mut self, center: Vec3, half: Vec3, rot: Quat, tile: f32, color: Vec4) {
        let faces = [
            (Vec3::X, Vec3::NEG_Z, Vec3::Y),
            (Vec3::NEG_X, Vec3::Z, Vec3::Y),
            (Vec3::Y, Vec3::X, Vec3::NEG_Z),
            (Vec3::NEG_Y, Vec3::X, Vec3::Z),
            (Vec3::Z, Vec3::X, Vec3::Y),
            (Vec3::NEG_Z, Vec3::NEG_X, Vec3::Y),
        ];
        for (n, u, v) in faces {
            let (hu, hv, hn) = (u.abs().dot(half), v.abs().dot(half), n.abs().dot(half));
            let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
            let idx = corners.map(|(a, b): (f32, f32)| {
                let local = n * hn + u * (a * hu) + v * (b * hv);
                let world = center + rot * local;
                // Planar UVs from the world position keep neighbouring blocks continuous.
                let uv = Vec2::new((rot * u).dot(world), -(rot * v).dot(world)) / tile;
                self.vertex(world, rot * n, uv, color)
            });
            self.quad(idx[0], idx[1], idx[2], idx[3]);
        }
    }

    pub fn cuboid(&mut self, center: Vec3, half: Vec3, tile: f32, color: Vec4) {
        self.oriented_box(center, half, Quat::IDENTITY, tile, color);
    }

    /// A convex `profile` in the XY plane swept from one end to the other, flat-shaded and
    /// closed (hard-surface parts). An end is where the profile's origin lies there and how
    /// much it is scaled.
    pub fn prism(&mut self, profile: &[Vec2], ends: [(Vec3, f32); 2], tile: f32, color: Vec4) {
        let [near, far] = ends.map(|(at, scale)| {
            profile
                .iter()
                .map(|p| at + (*p * scale).extend(0.0))
                .collect::<Vec<_>>()
        });
        let middle = near.iter().chain(&far).sum::<Vec3>() / (near.len() * 2) as f32;
        let mut face = |corners: &[Vec3]| {
            let centre = corners.iter().sum::<Vec3>() / corners.len() as f32;
            let mut normal = (corners[1] - corners[0])
                .cross(corners[2] - corners[0])
                .normalize_or(Vec3::Y);
            let flipped = normal.dot(centre - middle) < 0.0;
            if flipped {
                normal = -normal;
            }
            let first = self.m.positions.len() as u32;
            for &p in corners {
                let uv = if normal.z.abs() > 0.7 {
                    Vec2::new(p.x, p.y)
                } else if normal.x.abs() > normal.y.abs() {
                    Vec2::new(p.z, p.y)
                } else {
                    Vec2::new(p.x, p.z)
                };
                // Off by half a tile, so the texture's edge does not run down the middle.
                self.vertex(p, normal, uv / tile + Vec2::splat(0.5), color);
            }
            for i in 1..corners.len() as u32 - 1 {
                if flipped {
                    self.tri(first, first + i + 1, first + i);
                } else {
                    self.tri(first, first + i, first + i + 1);
                }
            }
        };
        for i in 0..profile.len() {
            let j = (i + 1) % profile.len();
            face(&[near[i], near[j], far[j], far[i]]);
        }
        face(&near);
        face(&far);
    }

    /// A tube along `points` with the radius at each; `color(i, around)` colors its rings.
    /// `v_tile` metres of bark per texture repeat along it, `u_repeat` repeats around it.
    pub fn tube(
        &mut self,
        points: &[Vec3],
        radii: &[f32],
        sides: u32,
        u_repeat: f32,
        v_tile: f32,
        color: impl Fn(usize, f32) -> Vec4,
    ) {
        if points.len() < 2 {
            return;
        }
        let base = self.m.positions.len() as u32;
        let mut length = 0.0;
        let mut side = {
            let d = (points[1] - points[0]).normalize_or(Vec3::Y);
            d.any_orthonormal_vector()
        };
        for (i, &p) in points.iter().enumerate() {
            let prev = points[i.saturating_sub(1)];
            let next = points[(i + 1).min(points.len() - 1)];
            let dir = (next - prev).normalize_or(Vec3::Y);
            // Carry the frame along so the tube does not twist.
            side = (side - dir * side.dot(dir)).normalize_or(dir.any_orthonormal_vector());
            let bi = dir.cross(side);
            if i > 0 {
                length += p.distance(points[i - 1]);
            }
            for s in 0..=sides {
                let a = s as f32 / sides as f32 * std::f32::consts::TAU;
                let n = side * a.cos() + bi * a.sin();
                self.vertex(
                    p + n * radii[i],
                    n,
                    Vec2::new(s as f32 / sides as f32 * u_repeat, length / v_tile),
                    color(i, a),
                );
            }
        }
        let row = sides + 1;
        for i in 0..points.len() as u32 - 1 {
            for s in 0..sides {
                let a = base + i * row + s;
                self.quad(a, a + 1, a + row + 1, a + row);
            }
        }
        // Close the far end.
        let last = points.len() - 1;
        let dir = (points[last] - points[last - 1]).normalize_or(Vec3::Y);
        if radii[last] > 0.02 {
            let c = self.vertex(points[last], dir, Vec2::ZERO, color(last, 0.0));
            let ring = base + last as u32 * row;
            for s in 0..sides {
                self.tri(ring + s, ring + s + 1, c);
            }
        }
    }

    /// A flat leaf card. `normal` is what it is lit with (usually outward from the crown, so
    /// a crown shades like one soft volume).
    #[allow(clippy::too_many_arguments)]
    pub fn card(&mut self, center: Vec3, right: Vec3, up: Vec3, normal: Vec3, tint: Vec3) {
        let corners = [
            (-1.0, -1.0, 0.0, 1.0),
            (1.0, -1.0, 1.0, 1.0),
            (1.0, 1.0, 1.0, 0.0),
            (-1.0, 1.0, 0.0, 0.0),
        ];
        let idx = corners.map(|(a, b, u, v): (f32, f32, f32, f32)| {
            self.vertex(center + right * a + up * b, normal, Vec2::new(u, v), tint.extend(1.0))
        });
        self.quad(idx[0], idx[1], idx[2], idx[3]);
    }

    /// A leaf or frond that leaves `base` along `dir` and bends down under its weight: two
    /// strips meeting in a raised midrib. Texture: base at v = 1, tip at v = 0.
    #[allow(clippy::too_many_arguments)]
    pub fn frond(
        &mut self,
        base: Vec3,
        dir: Vec3,
        length: f32,
        width: f32,
        droop: f32,
        fold: f32,
        segments: u32,
        tint: Vec3,
    ) {
        let mut p = base;
        let mut d = dir.normalize_or(Vec3::Y);
        let step = length / segments as f32;
        let first = self.m.positions.len() as u32;
        for i in 0..=segments {
            let t = i as f32 / segments as f32;
            let side = d.cross(Vec3::Y).normalize_or(Vec3::X);
            let up = side.cross(d).normalize_or(Vec3::Y);
            let w = width * 0.5;
            let color = (tint * (0.78 + 0.22 * t)).extend(1.0);
            for (s, u) in [(-1.0f32, 0.0f32), (0.0, 0.5), (1.0, 1.0)] {
                let lift = if s == 0.0 { 0.0 } else { -fold * w };
                let n = (up + side * (s * 0.35)).normalize();
                self.vertex(p + side * (s * w) + up * lift, n, Vec2::new(u, 1.0 - t), color);
            }
            d = (d - Vec3::Y * (droop * step / length)).normalize_or(d);
            p += d * step;
        }
        for i in 0..segments {
            let a = first + i * 3;
            self.quad(a, a + 1, a + 4, a + 3);
            self.quad(a + 1, a + 2, a + 5, a + 4);
        }
    }

    /// A lumpy rock: a subdivided octahedron pushed in and out by noise.
    pub fn rock(&mut self, center: Vec3, radii: Vec3, detail: u32, seed: u32, color: impl Fn(Vec3) -> Vec4) {
        let faces = [
            [Vec3::Y, Vec3::Z, Vec3::X],
            [Vec3::Y, Vec3::X, Vec3::NEG_Z],
            [Vec3::Y, Vec3::NEG_Z, Vec3::NEG_X],
            [Vec3::Y, Vec3::NEG_X, Vec3::Z],
            [Vec3::NEG_Y, Vec3::X, Vec3::Z],
            [Vec3::NEG_Y, Vec3::NEG_Z, Vec3::X],
            [Vec3::NEG_Y, Vec3::NEG_X, Vec3::NEG_Z],
            [Vec3::NEG_Y, Vec3::Z, Vec3::NEG_X],
        ];
        let shape = |d: Vec3| {
            let k = 0.72 + 0.38 * noise3(d * 1.7, seed) + 0.18 * noise3(d * 5.1, seed + 9);
            center + d * radii * k
        };
        for [a, b, c] in faces {
            let n = detail;
            let first = self.m.positions.len() as u32;
            let row_start = |i: u32| i * (n + 1) - i * i.saturating_sub(1) / 2;
            for i in 0..=n {
                for j in 0..=(n - i) {
                    let k = n - i - j;
                    let d = (a * k as f32 + b * i as f32 + c * j as f32).normalize();
                    let p = shape(d);
                    // The normal of the displaced surface, from two neighbours.
                    let t = d.any_orthonormal_vector();
                    let s = d.cross(t);
                    let e = 0.08;
                    let px = shape((d + t * e).normalize());
                    let py = shape((d + s * e).normalize());
                    let mut normal = (px - p).cross(py - p).normalize_or(d);
                    if normal.dot(d) < 0.0 {
                        normal = -normal;
                    }
                    let uv = Vec2::new(p.x + p.z * 0.7, p.y + p.z * 0.7) * 0.5;
                    self.vertex(p, normal, uv, color(normal));
                }
            }
            for i in 0..n {
                for j in 0..(n - i) {
                    let v0 = first + row_start(i) + j;
                    let v1 = first + row_start(i + 1) + j;
                    self.tri(v0, v1, v0 + 1);
                    if j + 1 < n - i {
                        self.tri(v0 + 1, v1, v1 + 1);
                    }
                }
            }
        }
        fix_winding(&mut self.m);
    }

    /// An ellipsoid (machine bodies, eyes).
    pub fn ellipsoid(&mut self, center: Vec3, radii: Vec3, sectors: u32, stacks: u32, color: Vec4) {
        let first = self.m.positions.len() as u32;
        for i in 0..=stacks {
            let phi = std::f32::consts::PI * i as f32 / stacks as f32;
            for j in 0..=sectors {
                let th = std::f32::consts::TAU * j as f32 / sectors as f32;
                let d = Vec3::new(phi.sin() * th.cos(), phi.cos(), phi.sin() * th.sin());
                let n = (d / radii).normalize_or(Vec3::Y);
                let uv = Vec2::new(j as f32 / sectors as f32 * 2.0, i as f32 / stacks as f32);
                self.vertex(center + d * radii, n, uv, color);
            }
        }
        let row = sectors + 1;
        for i in 0..stacks {
            for j in 0..sectors {
                let a = first + i * row + j;
                let b = a + row;
                self.m.indices.extend([a, a + 1, b, a + 1, b + 1, b]);
            }
        }
    }

    /// Darken and tint vertex colors by position (baked occlusion, moss, dirt).
    pub fn shade(&mut self, f: impl Fn(Vec3, Vec3) -> Vec3) {
        for i in 0..self.m.positions.len() {
            let p = Vec3::from(self.m.positions[i]);
            let n = Vec3::from(self.m.normals[i]);
            let k = f(p, n);
            let c = &mut self.m.colors[i];
            c[0] = (c[0] * k.x).clamp(0.0, 1.0);
            c[1] = (c[1] * k.y).clamp(0.0, 1.0);
            c[2] = (c[2] * k.z).clamp(0.0, 1.0);
        }
    }

    pub fn finish(self) -> MeshData {
        self.m
    }
}

/// Turn every triangle so that it faces the way its vertex normals point.
pub fn fix_winding(m: &mut MeshData) {
    for t in m.indices.chunks_mut(3) {
        let p = |i: u32| Vec3::from(m.positions[i as usize]);
        let n = |i: u32| Vec3::from(m.normals[i as usize]);
        let face = (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0]));
        if face.dot(n(t[0]) + n(t[1]) + n(t[2])) < 0.0 {
            t.swap(1, 2);
        }
    }
}

/// A random tint around white-ish `base`.
pub fn jitter(rng: &mut Rng, base: Vec3, amount: f32) -> Vec3 {
    let k = 1.0 + rng.range(-amount, amount);
    Vec3::new(
        base.x * k * (1.0 + rng.range(-amount, amount) * 0.5),
        base.y * k,
        base.z * k * (1.0 + rng.range(-amount, amount) * 0.5),
    )
    .clamp(Vec3::ZERO, Vec3::ONE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn well_formed(m: &MeshData) {
        assert_eq!(m.positions.len(), m.normals.len());
        assert_eq!(m.positions.len(), m.uvs.len());
        assert_eq!(m.positions.len(), m.colors.len());
        assert_eq!(m.indices.len() % 3, 0);
        assert!(m.indices.iter().all(|&i| (i as usize) < m.positions.len()));
    }

    #[test]
    fn builders_are_well_formed_and_face_outward() {
        let mut m = Mesh::new();
        m.cuboid(Vec3::ZERO, Vec3::ONE, 1.0, WHITE);
        // Every face of a box points away from its center.
        for t in m.m.indices.chunks(3) {
            let p = |i: u32| Vec3::from(m.m.positions[i as usize]);
            let face = (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0]));
            assert!(face.dot(p(t[0]) + p(t[1]) + p(t[2])) > 0.0);
        }
        m.tube(
            &[Vec3::ZERO, Vec3::Y, Vec3::Y * 2.0],
            &[0.5, 0.4, 0.3],
            8,
            2.0,
            1.0,
            |_, _| WHITE,
        );
        // So does every face of a prism, whichever end is given first.
        let square = [
            Vec2::new(1.0, -1.0),
            Vec2::new(1.0, 1.0),
            Vec2::new(-1.0, 1.0),
            Vec2::new(-1.0, -1.0),
        ];
        for ends in [[1.0f32, -1.0], [-1.0, 1.0]] {
            let mut p = Mesh::new();
            p.prism(&square, ends.map(|z| (Vec3::Z * z, 1.0)), 1.0, WHITE);
            well_formed(&p.m);
            for t in p.m.indices.chunks(3) {
                let v = |i: u32| Vec3::from(p.m.positions[i as usize]);
                let face = (v(t[1]) - v(t[0])).cross(v(t[2]) - v(t[0]));
                assert!(face.dot(v(t[0]) + v(t[1]) + v(t[2])) > 0.0);
            }
        }
        m.card(Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z, Vec3::ONE);
        m.frond(Vec3::ZERO, Vec3::X, 2.0, 0.5, 1.0, 0.3, 4, Vec3::ONE);
        m.rock(Vec3::ZERO, Vec3::ONE, 4, 3, |_| WHITE);
        m.ellipsoid(Vec3::ZERO, Vec3::ONE, 8, 6, WHITE);
        well_formed(&m.m);
    }
}
