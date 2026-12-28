//! Merged meshes: everything static is one of a handful of draw calls.
//!
//! The engine stores vertex colors as 8-bit fractions, so whatever a shader reads from one is kept
//! within 0..1 here.

use space3d::prelude::*;
use std::f32::consts::TAU;

/// Walls are cut every so many metres up, so that the ripples can bend their mirror image.
const STOREY_CUT: f32 = 14.0;

/// Collects triangles with positions, normals, UVs (metres on walls and roads) and colors.
#[derive(Default)]
pub struct MeshBuilder {
    pub data: MeshData,
}

impl MeshBuilder {
    fn vertex(&mut self, p: Vec3, n: Vec3, uv: Vec2, color: Vec4) -> u32 {
        let d = &mut self.data;
        d.positions.push(p.to_array());
        d.normals.push(n.to_array());
        d.uvs.push(uv.to_array());
        d.colors.push(color.to_array());
        d.positions.len() as u32 - 1
    }

    /// A quad, counter-clockwise seen from the side `n` points to.
    pub fn quad(&mut self, p: [Vec3; 4], n: Vec3, uv: [Vec2; 4], color: Vec4) {
        let i = [0, 1, 2, 3].map(|k| self.vertex(p[k], n, uv[k], color));
        self.data.indices.extend([i[0], i[1], i[2], i[0], i[2], i[3]]);
    }

    /// The walls of `outline` (counter-clockwise seen from above, XZ) from `y0` to `y1`, and its
    /// roof. `scale` shrinks the outline toward `centre` at the top. Wall UVs are metres along
    /// the wall and metres above the ground.
    pub fn prism(&mut self, outline: &[Vec2], centre: Vec2, y0: f32, y1: f32, scale: f32, color: Vec4) {
        self.walls(outline, centre, y0, y1, scale, color);
        let at = |p: Vec2| {
            let q = centre + (p - centre) * scale;
            Vec3::new(q.x, y1, q.y)
        };
        let top = self.vertex(at(centre), Vec3::Y, Vec2::ZERO, color);
        let rim: Vec<u32> = outline
            .iter()
            .map(|&p| self.vertex(at(p), Vec3::Y, p - centre, color))
            .collect();
        for i in 0..rim.len() {
            self.data.indices.extend([top, rim[i], rim[(i + 1) % rim.len()]]);
        }
    }

    /// The walls of [`Self::prism`] without the roof.
    pub fn walls(&mut self, outline: &[Vec2], centre: Vec2, y0: f32, y1: f32, scale: f32, color: Vec4) {
        let cuts = ((y1 - y0) / STOREY_CUT).ceil().max(1.0) as u32;
        let at = |p: Vec2, t: f32| {
            let q = centre + (p - centre) * (1.0 + (scale - 1.0) * t);
            Vec3::new(q.x, y0 + (y1 - y0) * t, q.y)
        };
        let mut along = 0.0;
        for (i, &a) in outline.iter().enumerate() {
            let b = outline[(i + 1) % outline.len()];
            let len = a.distance(b);
            let side = (b - a) / len.max(1e-4);
            let n = Vec3::new(-side.y, 0.0, side.x);
            for c in 0..cuts {
                let (t0, t1) = (c as f32 / cuts as f32, (c + 1) as f32 / cuts as f32);
                let (v0, v1) = (y0 + (y1 - y0) * t0, y0 + (y1 - y0) * t1);
                self.quad(
                    [at(a, t0), at(b, t0), at(b, t1), at(a, t1)],
                    n,
                    [
                        Vec2::new(along, v0),
                        Vec2::new(along + len, v0),
                        Vec2::new(along + len, v1),
                        Vec2::new(along, v1),
                    ],
                    color,
                );
            }
            along += len;
        }
    }

    /// A triangle seen from both sides, with a color per corner.
    pub fn leaf(&mut self, p: [Vec3; 3], color: [Vec4; 3]) {
        let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or(Vec3::Y);
        for (n, order) in [(n, [0, 1, 2]), (-n, [0, 2, 1])] {
            let i = order.map(|k: usize| self.vertex(p[k], n, Vec2::ZERO, color[k]));
            self.data.indices.extend(i);
        }
    }

    /// A flat ribbon along `path`: U runs across in metres from the middle, V along in metres. The
    /// color's blue becomes each segment's direction (turns, from +X toward +Z).
    pub fn ribbon(&mut self, path: &[Vec2], closed: bool, width: f32, y: f32, color: Vec4) {
        let n = path.len();
        let side = |i: usize| {
            let (prev, next) = if closed {
                (path[(i + n - 1) % n], path[(i + 1) % n])
            } else {
                (path[i.saturating_sub(1)], path[(i + 1).min(n - 1)])
            };
            let d = (next - prev).normalize_or_zero();
            Vec2::new(-d.y, d.x) * width * 0.5
        };
        let mut along = 0.0;
        for i in 0..if closed { n } else { n - 1 } {
            let j = (i + 1) % n;
            let (a, b, sa, sb) = (path[i], path[j], side(i), side(j));
            let next = along + a.distance(b);
            let p = |q: Vec2| Vec3::new(q.x, y, q.y);
            let h = width * 0.5;
            let color = color.with_z((b - a).to_angle().rem_euclid(TAU) / TAU);
            self.quad(
                [p(a - sa), p(a + sa), p(b + sb), p(b - sb)],
                Vec3::Y,
                [
                    Vec2::new(-h, along),
                    Vec2::new(h, along),
                    Vec2::new(h, next),
                    Vec2::new(-h, next),
                ],
                color,
            );
            along = next;
        }
    }

    /// A small box, `size` around `centre`.
    pub fn cuboid(&mut self, centre: Vec3, size: Vec3, color: Vec4) {
        let c = Vec2::new(centre.x, centre.z);
        let outline = rectangle(c, Vec2::new(size.x, size.z), 0.0);
        self.prism(
            &outline,
            c,
            centre.y - size.y * 0.5,
            centre.y + size.y * 0.5,
            1.0,
            color,
        );
    }
}

/// `mesh` mirrored in the horizontal plane at `y`, its triangles turned to face outward again.
pub fn mirrored(mesh: &MeshData, y: f32) -> MeshData {
    let mut m = mesh.clone();
    for p in &mut m.positions {
        p[1] = 2.0 * y - p[1];
    }
    for n in &mut m.normals {
        n[1] = -n[1];
    }
    for t in m.indices.as_chunks_mut::<3>().0 {
        t.swap(1, 2);
    }
    m
}

/// Light as a vertex color: `glow.wgsl` squares it and multiplies by 10.
pub fn light(r: f32, g: f32, b: f32) -> Vec4 {
    let code = |c: f32| (c / 10.0).sqrt().min(1.0);
    Vec4::new(code(r), code(g), code(b), 1.0)
}

/// A rectangle turned by `yaw`.
pub fn rectangle(centre: Vec2, size: Vec2, yaw: f32) -> Vec<Vec2> {
    let (h, turn) = (size * 0.5, Vec2::from_angle(yaw));
    [(-1.0, -1.0), (-1.0, 1.0), (1.0, 1.0), (1.0, -1.0)]
        .map(|(x, z)| centre + turn.rotate(Vec2::new(x * h.x, z * h.y)))
        .to_vec()
}

/// A regular polygon standing in for a round plan.
pub fn round(centre: Vec2, radius: f32, sides: u32) -> Vec<Vec2> {
    (0..sides)
        .map(|i| centre + Vec2::from_angle(-(i as f32) / sides as f32 * TAU) * radius)
        .collect()
}

/// A repeatable pseudo-random number in 0..1.
pub fn random(x: i32, y: i32, seed: u32) -> f32 {
    let mut h =
        (x as u32).wrapping_mul(0x8da6_b343) ^ (y as u32).wrapping_mul(0xd816_3841) ^ seed.wrapping_mul(0x9e37_79b9);
    h = (h ^ (h >> 16)).wrapping_mul(0x7feb_352d);
    h = (h ^ (h >> 15)).wrapping_mul(0x846c_a68b);
    ((h ^ (h >> 16)) >> 8) as f32 / (1u32 << 24) as f32
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Every triangle winds the way its normal points (else it would be culled away).
    pub fn faces_outward(m: &MeshData) {
        for t in m.indices.as_chunks::<3>().0 {
            let [a, b, c] = t.map(|i| Vec3::from_array(m.positions[i as usize]));
            let n = Vec3::from_array(m.normals[t[0] as usize]);
            assert!((b - a).cross(c - a).dot(n) >= 0.0, "{a} {b} {c} against {n}");
        }
    }

    #[test]
    fn prisms_ribbons_and_their_mirror_image_face_outward() {
        let mut m = MeshBuilder::default();
        m.prism(
            &round(Vec2::new(5.0, 3.0), 10.0, 12),
            Vec2::new(5.0, 3.0),
            0.0,
            40.0,
            0.8,
            Vec4::ONE,
        );
        m.cuboid(Vec3::Y, Vec3::ONE, Vec4::ONE);
        m.ribbon(&round(Vec2::ZERO, 50.0, 24), true, 8.0, 0.0, Vec4::ONE);
        faces_outward(&m.data);
        faces_outward(&mirrored(&m.data, -1.0));
    }
}
