//! Flat-shaded hull meshes and texture coordinates for the tiling hull maps.

use super::*;

/// World units per hull-map tile (the maps repeat).
pub const HULL_TILE: f32 = 18.0;

/// A flat-shaded mesh built from polygons, lofts and boxes; UVs are projected along each
/// face's dominant axis (top faces get the hull maps in plan view).
struct Builder {
    m: MeshData,
}

impl Builder {
    fn new() -> Self {
        Self {
            m: MeshData {
                positions: Vec::new(),
                normals: Vec::new(),
                uvs: Vec::new(),
                colors: Vec::new(),
                indices: Vec::new(),
            },
        }
    }

    fn uv(v: Vec3, n: Vec3) -> [f32; 2] {
        let a = n.abs();
        let s = 1.0 / HULL_TILE;
        if a.y >= a.x && a.y >= a.z {
            [v.x * s + 0.5, v.z * s]
        } else if a.x >= a.z {
            [v.z * s + 0.37, -v.y * s + 0.21]
        } else {
            [v.x * s + 0.61, -v.y * s + 0.43]
        }
    }

    /// A planar polygon (fan), wound so its normal points along `outward`.
    fn polygon(&mut self, points: &[Vec3], outward: Vec3) {
        if points.len() < 3 {
            return;
        }
        let mut n = Vec3::ZERO;
        for i in 1..points.len() - 1 {
            n += (points[i] - points[0]).cross(points[i + 1] - points[0]);
        }
        if n.length_squared() < 1e-10 {
            return;
        }
        let flip = n.dot(outward) < 0.0;
        let n = if flip { -n } else { n }.normalize();
        let base = self.m.positions.len() as u32;
        for &p in points {
            self.m.positions.push(p.to_array());
            self.m.normals.push(n.to_array());
            self.m.uvs.push(Self::uv(p, n));
        }
        for i in 1..points.len() as u32 - 1 {
            if flip {
                self.m.indices.extend_from_slice(&[base, base + i + 1, base + i]);
            } else {
                self.m.indices.extend_from_slice(&[base, base + i, base + i + 1]);
            }
        }
    }

    /// Rings of equal point counts joined by quads (outward from the rings' centers), capped
    /// at both ends.
    fn loft(&mut self, rings: &[Vec<Vec3>]) {
        let center = |r: &[Vec3]| r.iter().copied().sum::<Vec3>() / r.len() as f32;
        let k = rings[0].len();
        for pair in rings.windows(2) {
            let mid = (center(&pair[0]) + center(&pair[1])) * 0.5;
            for j in 0..k {
                let q = [pair[0][j], pair[0][(j + 1) % k], pair[1][(j + 1) % k], pair[1][j]];
                let c = q.iter().copied().sum::<Vec3>() * 0.25;
                self.polygon(&q, c - mid);
            }
        }
        let (first, last) = (&rings[0], &rings[rings.len() - 1]);
        self.polygon(first, center(first) - center(&rings[1]));
        self.polygon(last, center(last) - center(&rings[rings.len() - 2]));
    }

    /// A box of half extents `h` at `c`.
    fn cuboid(&mut self, c: Vec3, h: Vec3) {
        let ring = |z: f32| {
            vec![
                c + Vec3::new(-h.x, h.y, z),
                c + Vec3::new(h.x, h.y, z),
                c + Vec3::new(h.x, -h.y, z),
                c + Vec3::new(-h.x, -h.y, z),
            ]
        };
        self.loft(&[ring(-h.z), ring(h.z)]);
    }
}

/// A chamfered octagon cross-section of half width `w`, half height `h` at `(x, y, z)`.
fn section(x: f32, y: f32, z: f32, w: f32, h: f32) -> Vec<Vec3> {
    let p = |px: f32, py: f32| Vec3::new(x + px, y + py, z);
    vec![
        p(-0.55 * w, h),
        p(0.55 * w, h),
        p(w, 0.3 * h),
        p(w, -0.35 * h),
        p(0.6 * w, -h),
        p(-0.6 * w, -h),
        p(-w, -0.35 * h),
        p(-w, 0.3 * h),
    ]
}

/// A lofted body along z at `x`: `(z, half width, half height, y)` stations.
fn body(b: &mut Builder, x: f32, stations: &[(f32, f32, f32, f32)]) {
    let rings: Vec<Vec<Vec3>> = stations
        .iter()
        .map(|&(z, w, h, y)| section(x, y, z, w.max(0.05), h.max(0.05)))
        .collect();
    b.loft(&rings);
}

/// An airfoil-like wing cross-section in the y-z plane at `x`: chord `z0..z1`, thickness `t`.
fn wing_section(x: f32, y: f32, z0: f32, z1: f32, t: f32) -> Vec<Vec3> {
    let c = z1 - z0;
    vec![
        Vec3::new(x, y, z0),
        Vec3::new(x, y + 0.5 * t, z0 + 0.25 * c),
        Vec3::new(x, y + 0.3 * t, z1),
        Vec3::new(x, y - 0.3 * t, z1),
        Vec3::new(x, y - 0.5 * t, z0 + 0.25 * c),
    ]
}

/// A mirrored pair of wings from `root` to `tip`, each `(x, y, z0, z1, thickness)`.
fn wings(b: &mut Builder, root: (f32, f32, f32, f32, f32), tip: (f32, f32, f32, f32, f32)) {
    for s in [-1.0, 1.0] {
        b.loft(&[
            wing_section(s * root.0, root.1, root.2, root.3, root.4),
            wing_section(s * tip.0, tip.1, tip.2, tip.3, tip.4),
        ]);
    }
}

/// Greebles: boxes `(x, z, width, length, height)` on a deck at height `y`, mirrored when
/// `x ≠ 0`.
fn greebles(b: &mut Builder, y: f32, items: &[(f32, f32, f32, f32, f32)]) {
    for &(x, z, w, l, h) in items {
        let xs: &[f32] = if x == 0.0 { &[0.0] } else { &[-x, x] };
        for &x in xs {
            b.cuboid(Vec3::new(x, y + h * 0.5, z), Vec3::new(w * 0.5, h * 0.5, l * 0.5));
        }
    }
}

/// Hull kinds: an interceptor, a frigate, a gunship.
pub const HULL_NAMES: [&str; 3] = ["interceptor", "frigate", "gunship"];

/// Hull `kind` (0 interceptor, 1 frigate, 2 gunship): about 40 units long, nose toward −Z,
/// engine nozzles at z ≈ +21 and x ∈ {−8, 0, 8} (where `ENGINE_EXHAUST` emitters sit), the
/// flight plane through its middle. Flat-shaded, UVs for the tiling [`HullMaps`].
pub fn hull_mesh(kind: usize) -> MeshData {
    let mut b = Builder::new();
    match kind % 3 {
        // Interceptor: an arrowhead fuselage, a canopy, swept wings with anhedral, two
        // nacelles.
        0 => {
            body(
                &mut b,
                0.0,
                &[
                    (-23.0, 0.3, 0.3, 0.3),
                    (-18.0, 2.4, 1.3, 0.3),
                    (-9.0, 4.0, 2.1, 0.3),
                    (1.0, 4.8, 2.4, 0.2),
                    (11.0, 5.0, 2.4, 0.0),
                    (17.0, 4.2, 2.0, 0.0),
                    (20.0, 3.0, 1.6, 0.0),
                ],
            );
            body(
                &mut b,
                0.0,
                &[
                    (-14.0, 0.3, 0.2, 2.1),
                    (-11.0, 1.5, 0.8, 2.4),
                    (-5.0, 1.8, 0.9, 2.5),
                    (-1.0, 1.1, 0.5, 2.3),
                ],
            );
            wings(&mut b, (4.0, 0.0, -5.0, 13.0, 1.4), (19.0, -0.8, 8.0, 15.0, 0.4));
            for x in [-8.0, 8.0] {
                body(
                    &mut b,
                    x,
                    &[
                        (5.0, 1.0, 1.0, 0.4),
                        (8.0, 2.0, 1.8, 0.4),
                        (18.0, 2.2, 1.9, 0.4),
                        (21.0, 1.8, 1.5, 0.4),
                    ],
                );
            }
            greebles(
                &mut b,
                2.2,
                &[
                    (0.0, 6.0, 3.0, 5.0, 0.6),
                    (2.2, 12.0, 1.2, 3.0, 0.5),
                    (0.0, 16.0, 2.0, 2.0, 0.4),
                ],
            );
        }
        // Frigate: a broad armoured hull, twin nose prongs, sponsons, a bridge tower, three
        // engines.
        1 => {
            body(
                &mut b,
                0.0,
                &[
                    (-20.0, 3.0, 1.2, 0.0),
                    (-15.0, 6.0, 2.4, 0.0),
                    (-5.0, 8.0, 3.0, 0.0),
                    (6.0, 9.0, 3.2, 0.0),
                    (15.0, 8.6, 3.0, 0.0),
                    (19.0, 7.0, 2.6, 0.0),
                ],
            );
            for x in [-5.0, 5.0] {
                body(
                    &mut b,
                    x,
                    &[
                        (-27.0, 0.4, 0.3, 0.0),
                        (-24.0, 1.4, 1.0, 0.0),
                        (-14.0, 1.8, 1.3, 0.0),
                        (-12.0, 1.2, 0.9, 0.0),
                    ],
                );
            }
            for x in [-13.0, 13.0] {
                body(
                    &mut b,
                    x,
                    &[
                        (-6.0, 0.8, 0.8, 0.0),
                        (-3.0, 2.4, 2.0, 0.0),
                        (12.0, 2.6, 2.0, 0.0),
                        (15.0, 1.6, 1.4, 0.0),
                    ],
                );
            }
            wings(&mut b, (8.0, 0.0, -1.0, 10.0, 1.6), (12.0, 0.0, -1.0, 10.0, 1.4));
            body(
                &mut b,
                0.0,
                &[
                    (2.0, 1.5, 0.6, 3.6),
                    (4.0, 3.2, 1.3, 4.3),
                    (10.0, 3.4, 1.4, 4.3),
                    (12.0, 2.4, 0.9, 3.8),
                ],
            );
            for x in [-8.0, 0.0, 8.0] {
                body(
                    &mut b,
                    x,
                    &[(14.0, 1.8, 1.6, 0.2), (16.0, 2.5, 2.2, 0.2), (21.0, 2.4, 2.0, 0.2)],
                );
            }
            greebles(
                &mut b,
                3.0,
                &[
                    (4.0, -8.0, 2.0, 4.0, 0.7),
                    (6.0, 0.0, 1.5, 3.0, 0.5),
                    (0.0, -12.0, 3.0, 2.5, 0.5),
                    (5.0, 12.0, 2.5, 3.0, 0.6),
                ],
            );
        }
        // Gunship: a long spine, a delta wing with engine pods, two turrets with barrels.
        _ => {
            body(
                &mut b,
                0.0,
                &[
                    (-25.0, 0.3, 0.3, 0.2),
                    (-19.0, 1.8, 1.1, 0.2),
                    (-8.0, 3.0, 1.8, 0.2),
                    (4.0, 3.8, 2.2, 0.2),
                    (14.0, 4.2, 2.4, 0.2),
                    (21.0, 3.2, 1.9, 0.2),
                ],
            );
            wings(&mut b, (2.5, 0.0, -11.0, 16.0, 1.8), (18.0, -0.4, 9.0, 16.0, 0.4));
            for x in [-8.0, 8.0] {
                body(
                    &mut b,
                    x,
                    &[
                        (6.0, 0.8, 0.8, 0.9),
                        (9.0, 1.8, 1.6, 0.9),
                        (18.0, 1.9, 1.7, 0.9),
                        (21.0, 1.5, 1.3, 0.9),
                    ],
                );
            }
            for z in [-9.0, 3.0] {
                b.cuboid(Vec3::new(0.0, 2.6, z), Vec3::new(1.4, 0.7, 1.6));
                for x in [-0.5, 0.5] {
                    b.cuboid(Vec3::new(x, 2.7, z - 3.2), Vec3::new(0.18, 0.18, 1.8));
                }
            }
            greebles(
                &mut b,
                2.0,
                &[
                    (2.4, -3.0, 1.2, 3.5, 0.5),
                    (0.0, 11.0, 2.5, 4.0, 0.6),
                    (2.0, 16.0, 1.0, 2.0, 0.4),
                ],
            );
        }
    }
    b.m
}
