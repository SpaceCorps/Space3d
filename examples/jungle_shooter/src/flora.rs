//! The vegetation. Every plant is a handful of meshes built once; the forest is tens of
//! thousands of instances of them, placed by jittered grids that keep out of the plaza, the
//! stream, the ruins and each other's trunks.

use crate::collide::{Solid, Surface};
use crate::materials::Mat;
use crate::math::{Rng, fbm, smoothstep};
use crate::mesh::{Mesh, WHITE, fix_winding, jitter};
use crate::{ruins, terrain};
use space3d::prelude::*;
use space3d::render::InstancePacked;
use std::f32::consts::TAU;

/// One kind of plant and every place it grows.
pub struct Kind {
    pub name: &'static str,
    pub parts: Vec<(Mat, MeshData)>,
    pub placed: Vec<InstancePacked>,
    pub shadows: bool,
}

pub struct Flora {
    pub kinds: Vec<Kind>,
    /// Meshes that exist once (lianas strung between the great trees).
    pub statics: Vec<(Mat, MeshData)>,
    pub solids: Vec<Solid>,
}

const GOLDEN: f32 = 2.399_963;

/// A soft ball of leaf cards. Cards are lit as the surface of the ball, so a crown reads as
/// one volume rather than as confetti.
pub(crate) fn clump(m: &mut Mesh, rng: &mut Rng, center: Vec3, radii: Vec3, cards: u32, size: f32) {
    for _ in 0..cards {
        let d = rng.unit();
        let p = center + d * radii * rng.range(0.4, 1.0);
        let out = ((p - center) / radii + Vec3::Y * 0.55).normalize_or(Vec3::Y);
        let facing = (out + rng.unit() * 0.8).normalize_or(out);
        let a = rng.angle();
        let t = facing.any_orthonormal_vector();
        let s = facing.cross(t);
        let mut right = t * a.cos() + s * a.sin();
        let up = facing.cross(right);
        // The front of the card looks outward.
        if right.cross(up).dot(out) < 0.0 {
            right = -right;
        }
        let h = size * rng.range(0.72, 1.18);
        let height = ((p.y - center.y) / radii.y.max(0.01)).clamp(-1.0, 1.0);
        let k = 0.64 + 0.36 * smoothstep(-0.9, 0.7, height);
        let tint = jitter(rng, Vec3::splat(k), 0.14);
        m.card(p, right * h, up * h, out, tint);
    }
}

/// A vine hanging from `top`, in cards of a few metres each.
pub(crate) fn hanging_vine(m: &mut Mesh, rng: &mut Rng, top: Vec3, length: f32, width: f32) {
    let n = (length / 3.0).ceil().max(1.0) as u32;
    let seg = length / n as f32;
    let a = rng.angle();
    let right = Vec3::new(a.cos(), 0.0, a.sin()) * width * 0.5;
    let normal = right.cross(Vec3::Y).normalize_or(Vec3::Z);
    for k in 0..n {
        let c = top - Vec3::Y * (seg * (k as f32 + 0.5) * 0.97);
        let tint = jitter(rng, Vec3::splat(0.85), 0.12);
        let taper = 1.0 - 0.5 * (k as f32 / n as f32);
        m.card(c, right * taper, Vec3::Y * seg * 0.5, normal, tint);
        // A second spray remains visible when looking along the first.
        m.card(
            c + right * 0.15,
            normal * width * 0.36 * taper,
            Vec3::Y * seg * 0.43,
            -right.normalize_or(Vec3::X),
            tint * 0.8,
        );
    }
}

/// A buttress root: a thin fin leaving the trunk.
fn buttress(m: &mut Mesh, angle: f32, from: f32, length: f32, height: f32) {
    let out = Vec3::new(angle.cos(), 0.0, angle.sin());
    let side = Vec3::new(-angle.sin(), 0.0, angle.cos());
    let n = 7;
    let first = m.m.positions.len() as u32;
    let mut along = 0.0;
    for k in 0..=n {
        let t = k as f32 / n as f32;
        let d = from + t * length;
        let top = height * (1.0 - t).powf(2.2) + 0.12 * (1.0 - t);
        let w = 0.34 * (1.0 - t) + 0.07;
        // A little snake in the root.
        let bend = side * ((t * 4.0 + angle * 3.0).sin() * 0.28 * t);
        let base = out * d + bend;
        let color = Vec4::new(0.72, 0.84, 0.62, 1.0);
        along = d / 3.0;
        let corners = [
            (side * (w * 1.5) - Vec3::Y * 0.9, side, 0.0),
            (side * (w * 0.5) + Vec3::Y * top, side, 0.35),
            (side * (w * 0.5) + Vec3::Y * top, (side + Vec3::Y).normalize(), 0.35),
            (-side * (w * 0.5) + Vec3::Y * top, (-side + Vec3::Y).normalize(), 0.65),
            (-side * (w * 0.5) + Vec3::Y * top, -side, 0.65),
            (-side * (w * 1.5) - Vec3::Y * 0.9, -side, 1.0),
        ];
        for (offset, normal, u) in corners {
            m.vertex(base + offset, normal, Vec2::new(u * 2.0, along), color);
        }
    }
    let _ = along;
    for k in 0..n {
        let a = first + k * 6;
        for pair in [0u32, 2, 4] {
            m.quad(a + pair, a + pair + 1, a + pair + 7, a + pair + 6);
        }
    }
}

struct Giant {
    parts: Vec<(Mat, MeshData)>,
    radius: f32,
    /// Buttress angle and length.
    roots: Vec<(f32, f32)>,
}

fn giant(seed: u64) -> Giant {
    let mut rng = Rng::new(seed);
    let height = rng.range(46.0, 60.0);
    let radius = rng.range(1.35, 1.9);
    let mut bark = Mesh::new();
    let mut leaves = Mesh::new();
    let mut vines = Mesh::new();
    let mut ferns = Mesh::new();

    let n = 12;
    let mut drift = Vec2::ZERO;
    let mut trunk = Vec::new();
    let mut radii = Vec::new();
    for i in 0..n {
        let t = i as f32 / (n - 1) as f32;
        if i > 1 {
            drift += Vec2::new(rng.range(-0.45, 0.45), rng.range(-0.45, 0.45));
        }
        // More rings near the ground, where the trunk flares.
        let y = -1.0 + (height * 0.84 + 1.0) * t.powf(1.25);
        trunk.push(Vec3::new(drift.x, y, drift.y));
        radii.push(radius * (1.0 - 0.55 * t) + radius * 0.55 * (1.0 - y / 6.0).max(0.0).powi(2));
    }
    let around = (TAU * radius / 2.2).round();
    bark.tube(&trunk, &radii, 18, around, 3.2, |i, _| {
        let low = 1.0 - smoothstep(0.0, 5.0, i as f32);
        Vec4::new(1.0 - 0.3 * low, 1.0 - 0.12 * low, 1.0 - 0.42 * low, 1.0)
    });
    let at = |h: f32| {
        let mut i = 0;
        while i + 2 < trunk.len() && trunk[i + 1].y < h {
            i += 1;
        }
        let t = ((h - trunk[i].y) / (trunk[i + 1].y - trunk[i].y)).clamp(0.0, 1.0);
        (trunk[i].lerp(trunk[i + 1], t), radii[i] + (radii[i + 1] - radii[i]) * t)
    };

    let mut roots = Vec::new();
    let count = 5 + rng.int(3);
    for k in 0..count {
        let angle = k as f32 / count as f32 * TAU + rng.range(-0.3, 0.3);
        let length = rng.range(2.6, 5.2);
        let high = rng.range(3.2, 6.5);
        buttress(&mut bark, angle, radius * 0.75, length, high);
        roots.push((angle, length));
    }

    let branches = 9 + rng.int(4);
    for k in 0..branches {
        let t = k as f32 / branches as f32;
        let h = height * (0.56 + 0.27 * t) + rng.range(-1.0, 1.0);
        let (start, r) = at(h);
        let a = k as f32 * GOLDEN + rng.range(-0.3, 0.3);
        let dir = Vec3::new(a.cos(), 0.0, a.sin());
        let len = rng.range(8.0, 15.0) * (1.15 - t * 0.45);
        let mid = start + dir * len * 0.5 + Vec3::Y * rng.range(1.0, 3.0);
        let end = start + dir * len + Vec3::Y * rng.range(2.5, 6.0);
        let q = start.lerp(mid, 0.5) + Vec3::Y * 0.7;
        bark.tube(
            &[start, q, mid, end],
            &[r * 0.58, r * 0.45, r * 0.34, 0.09],
            8,
            2.0,
            2.4,
            |_, _| WHITE,
        );
        clump(&mut leaves, &mut rng, end, Vec3::new(4.6, 2.3, 4.6), 30, 1.55);
        clump(
            &mut leaves,
            &mut rng,
            mid + Vec3::Y * 1.6,
            Vec3::new(3.0, 1.6, 3.0),
            12,
            1.35,
        );
        for _ in 0..rng.int(3) + 1 {
            let p = mid.lerp(end, rng.f());
            let long = rng.range(5.0, 22.0).min(p.y - 3.0);
            hanging_vine(&mut vines, &mut rng, p, long, rng_width(k));
        }
    }
    let (top, _) = at(height * 0.84);
    clump(
        &mut leaves,
        &mut rng,
        top + Vec3::Y * 4.5,
        Vec3::new(6.5, 4.0, 6.5),
        64,
        1.9,
    );

    // Creepers climbing the trunk.
    for _ in 0..3 {
        let a = rng.angle();
        let top = rng.range(9.0, 24.0);
        let mut h = 1.4;
        let mut k = 0.0;
        while h < top {
            let (c, r) = at(h);
            let a = a + k * 0.28;
            let n = Vec3::new(a.cos(), 0.0, a.sin());
            let right = Vec3::new(-a.sin(), 0.0, a.cos()) * 0.85;
            let tint = jitter(&mut rng, Vec3::splat(0.8), 0.12);
            vines.card(c + n * (r + 0.1), -right, Vec3::Y * 1.5, n, tint);
            h += 2.8;
            k += 1.0;
        }
    }
    // Perched ferns.
    for _ in 0..5 {
        let h = rng.range(7.0, height * 0.55);
        let (c, r) = at(h);
        let a = rng.angle();
        let n = Vec3::new(a.cos(), 0.0, a.sin());
        let root = c + n * r * 0.9;
        for j in 0..7 {
            let spread = (j as f32 - 3.0) * 0.42 + rng.range(-0.15, 0.15);
            let d = Quat::from_rotation_y(spread) * n + Vec3::Y * rng.range(0.1, 0.9);
            let tint = jitter(&mut rng, Vec3::splat(0.9), 0.12);
            ferns.frond(root, d, rng.range(1.2, 2.0), 0.65, 2.0, 0.2, 5, tint);
        }
    }

    Giant {
        parts: vec![
            (Mat::Bark, {
                let mut m = bark.finish();
                fix_winding(&mut m);
                m
            }),
            (Mat::LeafA, leaves.finish()),
            (Mat::Vine, vines.finish()),
            (Mat::Fern, ferns.finish()),
        ],
        radius,
        roots,
    }
}

fn rng_width(k: u32) -> f32 {
    0.9 + 0.2 * (k % 3) as f32
}

/// A mid-story tree.
fn tree(seed: u64, leaf: Mat) -> (Vec<(Mat, MeshData)>, f32) {
    let mut rng = Rng::new(seed);
    let height = rng.range(13.0, 22.0);
    let radius = rng.range(0.24, 0.42);
    let mut bark = Mesh::new();
    let mut leaves = Mesh::new();
    let mut vines = Mesh::new();
    let lean = Vec3::new(rng.range(-1.2, 1.2), 0.0, rng.range(-1.2, 1.2));
    let n = 7;
    let points: Vec<Vec3> = (0..n)
        .map(|i| {
            let t = i as f32 / (n - 1) as f32;
            lean * t * t + Vec3::Y * (-0.6 + (height + 0.6) * t)
        })
        .collect();
    let radii: Vec<f32> = (0..n)
        .map(|i| radius * (1.0 - 0.7 * i as f32 / (n - 1) as f32) + if i == 0 { radius * 0.6 } else { 0.0 })
        .collect();
    bark.tube(&points, &radii, 12, 1.0, 2.2, |i, _| {
        if i == 0 {
            Vec4::new(0.48, 0.59, 0.32, 1.0)
        } else {
            Vec4::new(0.92, 0.95, 0.85, 1.0)
        }
    });
    // The spreading roots use their own seed so the branches keep their layout.
    let mut roots = Rng::new(seed + 711);
    for k in 0..5 {
        let angle = k as f32 * GOLDEN + roots.range(-0.2, 0.2);
        let dir = Vec3::new(angle.cos(), 0.0, angle.sin());
        let length = roots.range(0.85, 1.75);
        bark.tube(
            &[
                Vec3::Y * 1.1,
                dir * radius + Vec3::Y * 0.36,
                dir * length * 0.64 + Vec3::Y * 0.16,
                dir * length - Vec3::Y * 0.22,
            ],
            &[radius * 0.48, radius * 0.51, 0.105, 0.035],
            5,
            1.0,
            1.3,
            |_, _| Vec4::new(0.63, 0.72, 0.43, 1.0),
        );
    }
    let branches = 5 + rng.int(3);
    for k in 0..branches {
        let t = 0.5 + 0.46 * k as f32 / branches as f32;
        let start = lean * t * t + Vec3::Y * (height * t);
        let a = k as f32 * GOLDEN;
        let len = rng.range(2.4, 5.4) * (1.3 - t * 0.5);
        let end = start + Vec3::new(a.cos(), rng.range(0.2, 0.7), a.sin()) * len;
        bark.tube(
            &[start, start.lerp(end, 0.55) + Vec3::Y * 0.4, end],
            &[radius * 0.45, radius * 0.25, 0.04],
            5,
            1.0,
            1.8,
            |_, _| WHITE,
        );
        clump(&mut leaves, &mut rng, end, Vec3::new(2.3, 1.4, 2.3), 18, 0.95);
        if rng.chance(0.4) {
            let long = rng.range(3.0, 9.0).min(end.y - 2.5);
            hanging_vine(&mut vines, &mut rng, end, long, 0.8);
        }
    }
    clump(
        &mut leaves,
        &mut rng,
        lean + Vec3::Y * (height + 0.6),
        Vec3::new(3.0, 2.2, 3.0),
        30,
        1.1,
    );
    let mut parts = vec![(Mat::Bark, bark.finish()), (leaf, leaves.finish())];
    if !vines.is_empty() {
        parts.push((Mat::Vine, vines.finish()));
    }
    (parts, radius)
}

fn palm(seed: u64) -> Vec<(Mat, MeshData)> {
    let mut rng = Rng::new(seed);
    let height = rng.range(6.5, 11.5);
    let a = rng.angle();
    let lean = Vec3::new(a.cos(), 0.0, a.sin()) * rng.range(0.8, 2.6);
    let n = 22;
    let points: Vec<Vec3> = (0..n)
        .map(|i| {
            let t = i as f32 / (n - 1) as f32;
            lean * t * t + Vec3::Y * (-0.4 + (height + 0.4) * t)
        })
        .collect();
    let radii: Vec<f32> = (0..n)
        .map(|i| 0.25 - 0.11 * i as f32 / (n - 1) as f32 + if i % 2 == 0 { 0.028 } else { 0.0 })
        .collect();
    let mut bark = Mesh::new();
    bark.tube(&points, &radii, 8, 1.0, 1.1, |i, _| {
        if i % 2 == 0 {
            Vec4::new(0.7, 0.68, 0.5, 1.0)
        } else {
            Vec4::new(1.0, 0.95, 0.75, 1.0)
        }
    });
    let mut fronds = Mesh::new();
    let top = lean + Vec3::Y * height;
    for k in 0..15 {
        let yaw = k as f32 * GOLDEN;
        let pitch = -0.25 + 1.35 * (k as f32 / 15.0) + rng.range(-0.15, 0.15);
        let dir = Vec3::new(yaw.cos() * pitch.cos(), pitch.sin(), yaw.sin() * pitch.cos());
        let tint = jitter(&mut rng, Vec3::new(0.9, 0.95, 0.8), 0.14);
        fronds.frond(top, dir, rng.range(3.2, 4.8), 1.7, rng.range(1.3, 2.4), 0.28, 9, tint);
    }
    vec![(Mat::Bark, bark.finish()), (Mat::Palm, fronds.finish())]
}

/// GLBs contain only local-space geometry. The three variants share one
/// material and get instanced in spatial cells just like the tall trees.
fn botanical<const N: usize>(bytes: &[u8]) -> [MeshData; N] {
    use space3d::assets::{LoadContext, loaders::load_gltf};
    let model = load_gltf(bytes, &LoadContext::new("plant.glb"), false).expect("embedded botanical mesh");
    let mut shapes = model.meshes.into_iter();
    std::array::from_fn(|_| {
        let mut mesh = shapes.next().expect("plant variant").primitives.remove(0).mesh;
        let height = mesh.positions.iter().map(|p| p[1]).fold(0.01_f32, f32::max);
        mesh.colors = mesh
            .positions
            .iter()
            .map(|p| {
                let tip = smoothstep(0.0, 0.94, p[1] / height);
                let shade = 0.32 + 0.78 * tip;
                [shade * (0.78 + 0.36 * tip), shade, shade * (1.12 - 0.31 * tip), 1.0]
            })
            .collect();
        mesh
    })
}

/// Assemble short stolons into two tussocks using the original blade shapes
/// and UVs. Share one texture, shader and instance buffer per patch.
fn tuft(stems: &[MeshData], seed: u64) -> MeshData {
    let mut rng = Rng::new(seed);
    let mut m = Mesh::new();
    for i in 0..5 {
        let stem = &stems[i % stems.len()];
        let yaw = Quat::from_rotation_y(rng.angle());
        let delta = Vec3::new(rng.range(-0.2, 0.2), -0.007, rng.range(-0.2, 0.2));
        let scale = rng.range(1.2, 1.95);
        let first = m.m.positions.len() as u32;
        for (k, p) in stem.positions.iter().enumerate() {
            let v = Vec3::from_array(*p);
            let normal = yaw * Vec3::from_array(stem.normals[k]);
            m.vertex(
                delta + yaw * v * scale,
                (normal + Vec3::Y * 0.68).normalize_or(Vec3::Y),
                Vec2::from_array(stem.uvs[k]),
                Vec4::from_array(stem.colors[k]),
            );
        }
        m.m.indices.extend(stem.indices.iter().map(|i| i + first));
    }
    m.finish()
}

/// Curved sprays cross at different heights and angles to fill gaps at the
/// base of the taller plants. All strips share one instanced draw per cell.
fn sprays(seed: u64, size: f32) -> MeshData {
    let mut m = Mesh::new();
    let mut rng = Rng::new(seed);
    for i in 0..7 {
        let a = i as f32 * GOLDEN;
        let dir = Vec3::new(a.sin(), 0., a.cos());
        let across = dir.cross(Vec3::Y);
        let width = size * rng.range(0.46, 0.68);
        let h = size * rng.range(0.8, 1.29);
        let offset = size * rng.range(0.03, 0.37);
        let start = m.m.positions.len() as u32;
        for row in 0..=2 {
            let t = row as f32 * 0.5;
            let root = dir * (offset + size * 0.29 * t * t) + Vec3::Y * (h * (t - 0.123));
            for side in [-1., 1.] {
                let normal = (dir * 0.5 + across * (0.39 * side) + Vec3::Y).normalize();
                m.vertex(
                    root + across * (side * width),
                    normal,
                    Vec2::new(0.5 + side * 0.5, 1.0 - t),
                    Vec3::splat(0.61 + 0.63 * t).extend(1.0),
                );
            }
        }
        for a in [start, start + 2] {
            m.quad(a, a + 2, a + 3, a + 1);
        }
    }
    m.finish()
}

fn boulder(seed: u32) -> Vec<(Mat, MeshData)> {
    let mut m = Mesh::new();
    m.rock(Vec3::Y * 0.22, Vec3::new(1.0, 0.72, 0.9), 6, seed, |n| {
        let moss = smoothstep(0.25, 0.75, n.y);
        let c = Vec3::new(0.82, 0.78, 0.72).lerp(Vec3::new(0.5, 0.88, 0.3), moss);
        c.extend(1.0)
    });
    vec![(Mat::Rock, m.finish())]
}

/// A fallen trunk along +X, 10 m long.
fn log(seed: u64) -> Vec<(Mat, MeshData)> {
    let mut rng = Rng::new(seed);
    let mut m = Mesh::new();
    let n = 8;
    let points: Vec<Vec3> = (0..n)
        .map(|i| {
            let t = i as f32 / (n - 1) as f32;
            Vec3::new(-5.0 + 10.0 * t, 0.4 + rng.range(-0.08, 0.08), rng.range(-0.18, 0.18))
        })
        .collect();
    let radii: Vec<f32> = (0..n)
        .map(|i| 0.58 - 0.022 * i as f32 + rng.range(-0.03, 0.03))
        .collect();
    m.tube(&points, &radii, 12, 2.0, 2.4, |_, _| WHITE);
    m.ellipsoid(
        points[0],
        Vec3::new(0.1, radii[0], radii[0]),
        12,
        6,
        Vec4::new(0.9, 0.7, 0.45, 1.0),
    );
    for _ in 0..4 {
        let p = points[1 + rng.int(n as u32 - 2) as usize];
        let end = p + Vec3::new(rng.range(-0.7, 0.7), rng.range(0.5, 1.3), rng.range(-1.1, 1.1));
        m.tube(&[p, end], &[0.14, 0.05], 5, 1.0, 1.5, |_, _| WHITE);
    }
    m.shade(|_, n| {
        let moss = smoothstep(0.1, 0.7, n.y);
        Vec3::ONE.lerp(Vec3::new(0.55, 0.95, 0.3), moss)
    });
    vec![(Mat::Bark, m.finish())]
}

fn mushrooms(seed: u64) -> Vec<(Mat, MeshData)> {
    let mut rng = Rng::new(seed);
    let mut m = Mesh::new();
    for _ in 0..9 {
        let base = Vec3::new(rng.range(-0.45, 0.45), -0.02, rng.range(-0.45, 0.45));
        let h = rng.range(0.07, 0.28);
        let r = rng.range(0.035, 0.11);
        let top = base + Vec3::new(rng.range(-0.03, 0.03), h, rng.range(-0.03, 0.03));
        m.tube(&[base, top], &[r * 0.25, r * 0.18], 5, 1.0, 1.0, |_, _| {
            Vec4::new(0.55, 0.6, 0.5, 1.0)
        });
        m.ellipsoid(top, Vec3::new(r, r * 0.45, r), 9, 5, WHITE);
    }
    vec![(Mat::Glow, m.finish())]
}

/// A tree only ever seen from afar.
fn far_tree(seed: u64) -> Vec<(Mat, MeshData)> {
    let mut rng = Rng::new(seed);
    let h = rng.range(22.0, 40.0);
    let mut bark = Mesh::new();
    bark.tube(
        &[Vec3::Y * -2.0, Vec3::Y * h * 0.5, Vec3::Y * h],
        &[1.0, 0.7, 0.3],
        5,
        2.0,
        4.0,
        |_, _| WHITE,
    );
    let mut leaves = Mesh::new();
    clump(&mut leaves, &mut rng, Vec3::Y * h, Vec3::new(7.0, 4.5, 7.0), 18, 4.2);
    for _ in 0..3 {
        let c = Vec3::new(rng.range(-5.0, 5.0), rng.range(h * 0.3, h * 0.8), rng.range(-5.0, 5.0));
        clump(&mut leaves, &mut rng, c, Vec3::new(5.0, 4.0, 5.0), 9, 3.8);
    }
    vec![(Mat::Bark, bark.finish()), (Mat::LeafA, leaves.finish())]
}

/// Calls `f` at jittered grid points between two radii around the middle.
fn scatter(rng: &mut Rng, inner: f32, outer: f32, spacing: f32, mut f: impl FnMut(&mut Rng, f32, f32)) {
    let n = (outer / spacing).ceil() as i32;
    for j in -n..=n {
        for i in -n..=n {
            let x = (i as f32 + rng.range(-0.45, 0.45)) * spacing;
            let z = (j as f32 + rng.range(-0.45, 0.45)) * spacing;
            let r = (x * x + z * z).sqrt();
            if r >= inner && r < outer {
                f(rng, x, z);
            }
        }
    }
}

/// How far into a flattened place a point is (> 0 inside).
fn in_pad(x: f32, z: f32) -> f32 {
    terrain::PADS
        .iter()
        .map(|&(px, pz, r, ..)| r - ((x - px).powi(2) + (z - pz).powi(2)).sqrt())
        .fold(f32::MIN, f32::max)
}

fn near_stream(x: f32, z: f32) -> f32 {
    (z - terrain::stream_z(x)).abs()
}

/// Trunks already standing.
#[derive(Default)]
struct Taken(Vec<(Vec2, f32)>);

impl Taken {
    fn free(&self, p: Vec2, r: f32) -> bool {
        self.0.iter().all(|&(q, s)| p.distance_squared(q) > (r + s) * (r + s))
    }
}

fn place(x: f32, z: f32, sink: f32, rot: Quat, scale: f32, tint: Vec3) -> InstancePacked {
    InstancePacked::new(
        Vec3::new(x, terrain::height(x, z) - sink, z),
        rot,
        scale,
        tint.extend(1.0),
        0,
    )
}

fn yaw(rng: &mut Rng) -> Quat {
    Quat::from_rotation_y(rng.angle())
}

/// Upright-ish on a slope: leaning half way toward the ground's normal.
fn on_ground(rng: &mut Rng, x: f32, z: f32) -> Quat {
    let n = Vec3::Y.lerp(terrain::normal(x, z), 0.6).normalize();
    Quat::from_rotation_arc(Vec3::Y, n) * yaw(rng)
}

/// Match the two triangles of each metre of walkable terrain. Sampling
/// the continuous height field instead leaves small debris in mid-air.
fn soil(x: f32, z: f32) -> Vec3 {
    let (a, b) = (x.floor(), z.floor());
    let (u, v) = (x - a, z - b);
    let mid = if u > v {
        terrain::height(a + 1.0, b)
    } else {
        terrain::height(a, b + 1.0)
    };
    let y =
        terrain::height(a, b) * (1.0 - u.max(v)) + mid * (u - v).abs() + terrain::height(a + 1.0, b + 1.0) * u.min(v);
    Vec3::new(x, y, z)
}

/// Heliconia bracts on alternating sides of an arched stem, in the same
/// opaque batch as the fallen leaves.
fn flowers(m: &mut Mesh, rng: &mut Rng, root: Vec3) {
    for _ in 0..3 {
        let a = rng.angle();
        let outward = Vec3::new(a.sin(), 0.0, a.cos());
        let h = rng.range(0.65, 1.28);
        let at = |t: f32| root + Vec3::Y * h * t + outward * 0.36 * t * t;
        m.tube(
            &[at(0.0), at(0.35), at(0.7), at(1.0)],
            &[0.014, 0.011, 0.009, 0.004],
            5,
            1.0,
            1.0,
            |_, _| Vec4::new(0.15, 0.26, 0.04, 1.0),
        );
        for j in 0..6 {
            let t = j as f32 / 6.0;
            let base = at(0.66 + 0.34 * t);
            let dir = outward.cross(Vec3::Y) * if j % 2 == 0 { 1.0 } else { -1.0 };
            let size = 1.0 - 0.42 * t;
            let end = base + (dir * 0.15 + Vec3::Y * (0.1 + 0.12 * t)) * size;
            let points = [
                base,
                base.lerp(end, 0.31) - Vec3::Y * 0.015,
                base.lerp(end, 0.72) - Vec3::Y * 0.022,
                end,
            ];
            m.tube(
                &points,
                &[0.012, 0.035 * size, 0.021 * size, 0.001],
                6,
                1.0,
                1.0,
                |i, _| {
                    let k = i as f32 / 3.0;
                    Vec4::new(0.97, 0.028 + 0.53 * k * k, 0.004, 1.0)
                },
            );
        }
    }
}

/// Windrows of folded leaves and twigs on the margins of the trails.
/// The midrib rests on the soil, with raised tips and torn, curling edges.
fn windrows(density: f32) -> Vec<(Mat, MeshData)> {
    let mut leaves = Mesh::new();
    let mut wood = Mesh::new();
    let mut bloom = Rng::new(0xACED);
    for (x, z) in [(-2.6, 48.2), (3.1, 46.6), (-3.3, 40.5)] {
        flowers(&mut leaves, &mut bloom, soil(x, z));
    }
    let mut rng = Rng::new(0x71A1);
    scatter(&mut rng, 0.0, 106.0, 1.56, |rng, x, z| {
        let d = terrain::trail_distance(x, z);
        if (d > 5.0 && near_stream(x, z) > 10.0)
            || near_stream(x, z) < 4.0
            || ruins::occupied(x, z, 0.75)
            || !rng.chance(0.25 + density * 0.55)
        {
            return;
        }
        if d > 2.2 && bloom.chance(0.026) {
            flowers(&mut leaves, &mut bloom, soil(x, z));
        }
        if rng.chance(0.32) {
            let a = rng.angle();
            let dir = Vec2::new(a.sin(), a.cos()) * rng.range(0.10, 0.32);
            let spine =
                [-1.0, 0.0, 1.0].map(|s| soil(x + s * dir.x + rng.range(-0.04, 0.04), z + s * dir.y) + Vec3::Y * 0.009);
            wood.tube(&spine, &[0.021, 0.016, 0.005], 5, 0.2, 0.55, |_, _| {
                Vec4::new(0.57, 0.39, 0.26, 1.0)
            });
        }
        // Most litter sits just outside the worn centre. Beyond the
        // verge the fern cover hides small details almost completely.
        let count = if d < 0.8 {
            2
        } else if d < 2.8 {
            4 + rng.int(6)
        } else {
            2 + rng.int(4)
        };
        for _ in 0..count {
            let c = Vec2::new(x + rng.range(-0.65, 0.65), z + rng.range(-0.65, 0.65));
            let a = rng.angle();
            let axis = Vec2::new(a.cos(), a.sin());
            let side = Vec2::new(-axis.y, axis.x);
            let length = rng.range(0.06, 0.21);
            let width = length * rng.range(0.26, 0.53);
            let base = Vec3::new(0.14, 0.046, 0.013).lerp(Vec3::new(0.56, 0.28, 0.046), rng.f().powi(2));
            let tint = if rng.chance(0.24) {
                Vec3::new(0.14, 0.18, 0.039)
            } else {
                base
            };
            for (k, w) in [0.03, 1.0, 0.8, 0.02].into_iter().enumerate() {
                let t = k as f32 * (2.0 / 3.0) - 1.0;
                for s in [-1.0_f32, 0.0, 1.0] {
                    let p = c + axis * (length * t) + side * (width * (w * s + 0.19 * t * t));
                    let h = 0.005 + width * (0.39 * t * t + s.abs() * rng.range(0.05, 0.45));
                    let n = (Vec3::Y - Vec3::new(side.x, 0.0, side.y) * s * 0.57).normalize();
                    let i = leaves.vertex(
                        soil(p.x, p.y) + Vec3::Y * h,
                        n,
                        Vec2::new(s, t),
                        (tint * (1.12 - 0.48 * s.abs())).extend(1.0),
                    );
                    if k > 0 && s > -1.0 {
                        leaves.quad(i - 4, i - 3, i, i - 1);
                    }
                }
            }
        }
    });
    vec![(Mat::FallenLeaf, leaves.finish()), (Mat::Bark, wood.finish())]
}

impl Flora {
    /// Grows the forest. `density` thins or thickens the small plants; the trees (and so the
    /// collisions) are the same at every setting.
    pub fn grow(density: f32) -> Self {
        let mut rng = Rng::new(0xF0_2E57);
        let mut kinds: Vec<Kind> = Vec::new();
        let mut solids = Vec::new();
        let mut taken = Taken::default();
        let play = terrain::PLAY_RADIUS + 6.0;
        let solid_here = |x: f32, z: f32| x * x + z * z < play * play;
        let kind = |kinds: &mut Vec<Kind>, name, parts, shadows| {
            kinds.push(Kind {
                name,
                parts,
                placed: Vec::new(),
                shadows,
            });
            kinds.len() - 1
        };

        // The giants.
        let giants: Vec<Giant> = (0..4).map(|i| giant(1000 + i)).collect();
        let first_giant = kinds.len();
        for g in &giants {
            kind(&mut kinds, "giant", g.parts.clone(), true);
        }
        let mut crowns: Vec<(Vec3, f32)> = Vec::new();
        scatter(&mut rng, 0.0, 168.0, 21.0, |rng, x, z| {
            let which = rng.int(giants.len() as u32) as usize;
            let g = &giants[which];
            let scale = rng.range(0.82, 1.15);
            let keep = in_pad(x, z) > -4.0
                || near_stream(x, z) < 7.5
                || terrain::trail_distance(x, z) < 4.0
                || ruins::occupied(x, z, 7.0);
            if keep || !taken.free(Vec2::new(x, z), 6.0) {
                return;
            }
            let turn = rng.angle();
            let rot = Quat::from_rotation_y(turn);
            let tint = jitter(rng, Vec3::splat(0.9), 0.1);
            kinds[first_giant + which]
                .placed
                .push(place(x, z, 0.3, rot, scale, tint));
            taken.0.push((Vec2::new(x, z), g.radius * scale * 2.0));
            let base = Vec3::new(x, terrain::height(x, z) - 1.0, z);
            if solid_here(x, z) {
                solids.push(Solid::column(base, g.radius * scale * 1.08, 40.0, Surface::Wood));
                for &(angle, length) in &g.roots {
                    let a = angle - turn;
                    let d = Vec3::new(a.cos(), 0.0, a.sin());
                    let from = g.radius * 0.8 * scale;
                    let half = length * scale * 0.34;
                    let c = base + d * (from + half) + Vec3::Y * 1.9;
                    solids.push(Solid::block(c, Vec3::new(half, 1.0, 0.22), -a, Surface::Wood));
                }
                crowns.push((base, g.radius * scale));
            }
        });

        // Mid-story trees.
        let first_tree = kinds.len();
        let trees: Vec<(Vec<(Mat, MeshData)>, f32)> = [
            (2001, Mat::LeafA),
            (2002, Mat::LeafB),
            (2003, Mat::LeafA),
            (2004, Mat::LeafB),
        ]
        .into_iter()
        .map(|(s, m)| tree(s, m))
        .collect();
        for (parts, _) in &trees {
            kind(&mut kinds, "tree", parts.clone(), true);
        }
        scatter(&mut rng, 0.0, 172.0, 8.6, |rng, x, z| {
            let which = rng.int(trees.len() as u32) as usize;
            let scale = rng.range(0.7, 1.2);
            if in_pad(x, z) > -2.0
                || near_stream(x, z) < 5.5
                || terrain::trail_distance(x, z) < 2.8
                || ruins::occupied(x, z, 3.0)
                || !taken.free(Vec2::new(x, z), 1.6)
            {
                return;
            }
            let rot = yaw(rng);
            let tint = jitter(rng, Vec3::splat(0.88), 0.14);
            kinds[first_tree + which]
                .placed
                .push(place(x, z, 0.15, rot, scale, tint));
            let r = trees[which].1 * scale;
            taken.0.push((Vec2::new(x, z), r + 0.3));
            if solid_here(x, z) {
                let base = Vec3::new(x, terrain::height(x, z) - 0.5, z);
                solids.push(Solid::column(base, r + 0.1, 14.0 * scale, Surface::Wood));
            }
        });

        // Palms, thickest along the stream and around the plaza.
        let first_palm = kinds.len();
        for s in [3001, 3002, 3003] {
            kind(&mut kinds, "palm", palm(s), true);
        }
        scatter(&mut rng, 0.0, 130.0, 9.5, |rng, x, z| {
            let wet = near_stream(x, z) < 14.0;
            let plaza = in_pad(x, z) > -9.0;
            let wanted = if wet {
                0.8
            } else if plaza {
                0.6
            } else {
                0.18
            };
            if !rng.chance(wanted)
                || in_pad(x, z) > -1.0
                || near_stream(x, z) < 4.6
                || terrain::trail_distance(x, z) < 2.2
                || ruins::occupied(x, z, 2.5)
                || !taken.free(Vec2::new(x, z), 1.0)
            {
                return;
            }
            let which = rng.int(3) as usize;
            let scale = rng.range(0.75, 1.2);
            let rot = yaw(rng);
            let tint = jitter(rng, Vec3::splat(0.92), 0.1);
            kinds[first_palm + which]
                .placed
                .push(place(x, z, 0.1, rot, scale, tint));
            taken.0.push((Vec2::new(x, z), 0.5));
            if solid_here(x, z) {
                let base = Vec3::new(x, terrain::height(x, z) - 0.5, z);
                solids.push(Solid::column(base, 0.27 * scale, 8.0 * scale, Surface::Wood));
            }
        });

        // Logs.
        let first_log = kinds.len();
        for s in [3501, 3502] {
            kind(&mut kinds, "log", log(s), true);
        }
        scatter(&mut rng, 6.0, 112.0, 24.0, |rng, x, z| {
            let turn = rng.angle();
            let scale = rng.range(0.7, 1.15);
            let along = Vec2::new(turn.cos(), -turn.sin()) * 5.0 * scale;
            let c = Vec2::new(x, z);
            let clear = [c - along, c, c + along].iter().all(|p| {
                in_pad(p.x, p.y) < -1.0
                    && near_stream(p.x, p.y) > 4.0
                    && terrain::trail_distance(p.x, p.y) > 1.8
                    && !ruins::occupied(p.x, p.y, 1.5)
                    && taken.free(*p, 0.6)
            });
            if !clear {
                return;
            }
            // Lie along the ground between its two ends.
            let y = |p: Vec2| terrain::height(p.x, p.y);
            let (a, b) = (c - along, c + along);
            let slope = ((y(b) - y(a)) / (10.0 * scale)).atan();
            let rot = Quat::from_rotation_y(turn) * Quat::from_rotation_z(slope);
            let mid = (y(a) + y(b)) * 0.5;
            let which = rng.int(2) as usize;
            kinds[first_log + which].placed.push(InstancePacked::new(
                Vec3::new(x, mid - 0.12, z),
                rot,
                scale,
                Vec4::ONE,
                0,
            ));
            if solid_here(x, z) {
                solids.push(Solid::block(
                    Vec3::new(x, mid - 0.12 + 0.4 * scale, z),
                    Vec3::new(5.0 * scale, 0.5 * scale, 0.5 * scale),
                    turn,
                    Surface::Wood,
                ));
            }
        });

        // Boulders.
        let first_rock = kinds.len();
        for s in [61, 62, 63] {
            kind(&mut kinds, "rock", boulder(s), true);
        }
        scatter(&mut rng, 0.0, 128.0, 6.5, |rng, x, z| {
            let wet = (near_stream(x, z) - 4.5).abs() < 2.5 || near_stream(x, z) < 3.0;
            if !rng.chance(if wet { 0.75 } else { 0.13 })
                || in_pad(x, z) > -0.5
                || terrain::trail_distance(x, z) < 1.8
                || ruins::occupied(x, z, 1.0)
            {
                return;
            }
            let size = rng.f();
            let scale = 0.25 + 1.5 * size * size * size;
            if !taken.free(Vec2::new(x, z), scale * 0.7) {
                return;
            }
            let which = rng.int(3) as usize;
            let rot = on_ground(rng, x, z);
            let tint = jitter(rng, Vec3::splat(0.85), 0.12);
            kinds[first_rock + which]
                .placed
                .push(place(x, z, scale * 0.15, rot, scale, tint));
            if scale > 0.7 && solid_here(x, z) {
                let base = Vec3::new(x, terrain::height(x, z) - 0.5, z);
                solids.push(Solid::column(base, scale * 0.82, 0.5 + scale * 0.72, Surface::Stone));
            }
        });

        // The understory. From here on only what one looks at.
        let thin = 1.0 / density.max(0.1).sqrt();
        let first_calathea = kinds.len();
        for mesh in botanical::<3>(include_bytes!("../assets/calathea.glb")) {
            kind(&mut kinds, "calathea", vec![(Mat::BigLeaf, mesh)], true);
        }
        scatter(&mut rng, 0.0, 125.0, 6.4 * thin, |rng, x, z| {
            let patch = fbm(x * 0.05, z * 0.05, 3, 71);
            if patch < 0.44
                || in_pad(x, z) > -1.0
                || near_stream(x, z) < 3.8
                || terrain::trail_distance(x, z) < 2.4
                || ruins::occupied(x, z, 1.5)
                || !taken.free(Vec2::new(x, z), 0.6)
            {
                return;
            }
            let which = rng.int(3) as usize;
            let scale = rng.range(0.7, 1.25);
            let rot = yaw(rng);
            let tint = jitter(rng, Vec3::splat(0.9), 0.12);
            kinds[first_calathea + which]
                .placed
                .push(place(x, z, 0.05, rot, scale, tint));
        });

        let first_bush = kinds.len();
        for (i, mesh) in botanical::<3>(include_bytes!("../assets/shrubs.glb"))
            .into_iter()
            .enumerate()
        {
            let mut parts = vec![(Mat::Shrub, mesh)];
            if i == 0 {
                parts.push((Mat::LeafA, sprays(4501, 1.35)));
            }
            kind(&mut kinds, "shrubs", parts, true);
        }
        scatter(&mut rng, 0.0, 150.0, 4.6 * thin, |rng, x, z| {
            let patch = fbm(x * 0.06 + 3.0, z * 0.06, 3, 73);
            let rim = x * x + z * z > 95.0 * 95.0;
            if (patch < 0.46 && !rim)
                || in_pad(x, z) > -0.5
                || near_stream(x, z) < 3.8
                || terrain::trail_distance(x, z) < 1.8
                || ruins::occupied(x, z, 0.8)
            {
                return;
            }
            let which = rng.int(3) as usize;
            let scale = rng.range(0.6, 1.5);
            let rot = yaw(rng);
            let tint = jitter(rng, Vec3::splat(0.86), 0.16);
            kinds[first_bush + which]
                .placed
                .push(place(x, z, 0.12 * scale, rot, scale, tint));
        });

        let first_fern = kinds.len();
        for mesh in botanical::<3>(include_bytes!("../assets/ferns.glb")) {
            kind(&mut kinds, "ferns", vec![(Mat::FieldFern, mesh)], false);
        }
        scatter(&mut rng, 0.0, 112.0, 2.35 * thin, |rng, x, z| {
            let patch = fbm(x * 0.09, z * 0.09 + 7.0, 3, 79);
            let trail = terrain::trail_distance(x, z);
            if patch < 0.43 || near_stream(x, z) < 2.9 || trail < 1.5 || ruins::occupied(x, z, 0.2) {
                return;
            }
            if in_pad(x, z) > 0.0 && !rng.chance(0.02) {
                return;
            }
            let which = rng.int(3) as usize;
            let scale = rng.range(0.55, 1.35) * (0.7 + 0.3 * smoothstep(1.5, 4.0, trail));
            let rot = on_ground(rng, x, z);
            let tint = jitter(rng, Vec3::splat(0.9), 0.16);
            kinds[first_fern + which]
                .placed
                .push(place(x, z, 0.04, rot, scale, tint));
        });

        let first_grass = kinds.len();
        let grass = botanical::<5>(include_bytes!("../assets/bermuda.glb"));
        kind(&mut kinds, "grass", vec![(Mat::Grass, tuft(&grass, 5501))], false);
        kind(&mut kinds, "grass", vec![(Mat::SeedHeads, sprays(5502, 0.85))], false);
        scatter(&mut rng, 0.0, 88.0, 1.25 * thin, |rng, x, z| {
            let patch = fbm(x * 0.13 + 11.0, z * 0.13, 3, 83);
            let trail = terrain::trail_distance(x, z);
            if patch < 0.45 || near_stream(x, z) < 3.1 || ruins::occupied(x, z, 0.0) {
                return;
            }
            if (trail < 1.2 && !rng.chance(0.1)) || (in_pad(x, z) > 0.0 && !rng.chance(0.07)) {
                return;
            }
            let which = rng.int(2) as usize;
            let scale = rng.range(0.6, 1.3) * (0.55 + 0.45 * smoothstep(0.8, 2.6, trail));
            let rot = on_ground(rng, x, z);
            let tint = jitter(rng, Vec3::splat(0.92), 0.14);
            kinds[first_grass + which]
                .placed
                .push(place(x, z, 0.02, rot, scale, tint));
        });

        let first_shroom = kinds.len();
        for s in [6001, 6002] {
            kind(&mut kinds, "mushroom", mushrooms(s), false);
        }
        scatter(&mut rng, 0.0, 96.0, 8.0 * thin, |rng, x, z| {
            if !rng.chance(0.35) || near_stream(x, z) < 3.2 || in_pad(x, z) > -1.0 || ruins::occupied(x, z, 0.2) {
                return;
            }
            let which = rng.int(2) as usize;
            let scale = rng.range(0.7, 1.8);
            let rot = on_ground(rng, x, z);
            kinds[first_shroom + which]
                .placed
                .push(place(x, z, 0.0, rot, scale, Vec3::ONE));
        });

        // Small irregular clusters at the feet of trees. Reuse existing
        // instance batches and leave collision and the rest of the layout alone.
        let mut understory = Rng::new(0x5EED);
        for &(centre, radius) in &taken.0 {
            if centre.length_squared() > 95.0 * 95.0 {
                continue;
            }
            for _ in 0..(density * 13.0).round() as usize {
                let a = understory.angle();
                let p = centre + Vec2::new(a.sin(), a.cos()) * (radius + understory.range(0.1, 1.4));
                let index = if understory.chance(0.28) {
                    first_fern + understory.int(3) as usize
                } else {
                    first_grass + understory.int(2) as usize
                };
                let turn = on_ground(&mut understory, p.x, p.y);
                let scale = understory.range(0.45, 1.08);
                let tint = jitter(&mut understory, Vec3::new(0.81, 0.86, 0.68), 0.12);
                kinds[index].placed.push(place(p.x, p.y, 0.035, turn, scale, tint));
            }
        }

        // Dense, irregular banks at the trail edges and waterline. The
        // landing pad is intentionally kept clear of solids, so dress it
        // with soft vegetation too. Reuse the scanned plant batches.
        let mut verge = Rng::new(0xDA71);
        scatter(&mut verge, 0.0, 106.0, 0.76, |rng, x, z| {
            let trail = terrain::trail_distance(x, z);
            let bank = near_stream(x, z);
            let landing = (z - 52.0).abs() < 9.0 && x.abs() < 8.0;
            if (trail > 5.5 && bank > 9.5 && !landing) || bank < 3.65 || ruins::occupied(x, z, 0.35) {
                return;
            }
            let edge = if landing { x.abs().min(trail + 0.8) } else { trail };
            if edge < 1.05 || (landing && x.abs() < 1.55) {
                return;
            }
            let patch = fbm(x * 0.32, z * 0.32, 2, 760);
            if !rng.chance(if landing {
                0.92
            } else {
                (0.3 + density * 0.6) * smoothstep(0.18, 0.53, patch)
            }) {
                return;
            }
            let tall = edge > 2.65 && taken.free(Vec2::new(x, z), 0.25);
            let (index, scale) = if tall && rng.chance(0.12) {
                (first_calathea + rng.int(3) as usize, rng.range(0.55, 1.13))
            } else if rng.chance(0.55) {
                (first_fern + rng.int(3) as usize, rng.range(0.83, 1.65))
            } else {
                (first_grass + rng.int(2) as usize, rng.range(0.64, 1.35))
            };
            let scale = scale * (0.42 + 0.58 * smoothstep(1.1, 2.4, edge));
            let turn = on_ground(rng, x, z);
            let tint = jitter(rng, Vec3::new(0.78, 0.89, 0.78), 0.16);
            kinds[index].placed.push(place(x, z, 0.04, turn, scale, tint));
        });

        // The wall of forest around it all.
        let first_far = kinds.len();
        for s in [7001, 7002, 7003] {
            kind(&mut kinds, "far", far_tree(s), false);
        }
        scatter(&mut rng, 166.0, 262.0, 10.5, |rng, x, z| {
            let which = rng.int(3) as usize;
            let scale = rng.range(0.7, 1.35);
            let rot = yaw(rng);
            let tint = jitter(rng, Vec3::splat(0.85), 0.14);
            kinds[first_far + which].placed.push(place(x, z, 1.0, rot, scale, tint));
        });

        Self {
            kinds,
            statics: lianas(&crowns).into_iter().chain(windrows(density)).collect(),
            solids,
        }
    }

    pub fn instances(&self) -> usize {
        self.kinds.iter().map(|k| k.placed.len()).sum()
    }
}

/// Ropes sagging from great tree to great tree.
fn lianas(trunks: &[(Vec3, f32)]) -> Vec<(Mat, MeshData)> {
    let mut rng = Rng::new(0x0001_1A4A);
    let mut ropes = Mesh::new();
    let mut leaves = Mesh::new();
    for (i, &(a, ra)) in trunks.iter().enumerate() {
        for &(b, rb) in &trunks[i + 1..] {
            let d = Vec2::new(b.x - a.x, b.z - a.z).length();
            if !(12.0..34.0).contains(&d) || !rng.chance(0.55) {
                continue;
            }
            let flat = Vec3::new(b.x - a.x, 0.0, b.z - a.z).normalize_or(Vec3::X);
            let p0 = a + flat * ra * 0.7 + Vec3::Y * rng.range(12.0, 28.0);
            let p1 = b - flat * rb * 0.7 + Vec3::Y * rng.range(12.0, 28.0);
            let sag = rng.range(2.0, 6.0);
            let n = 16;
            let points: Vec<Vec3> = (0..=n)
                .map(|k| {
                    let t = k as f32 / n as f32;
                    p0.lerp(p1, t) - Vec3::Y * (4.0 * sag * t * (1.0 - t))
                })
                .collect();
            let radii = vec![rng.range(0.05, 0.12); points.len()];
            ropes.tube(&points, &radii, 5, 1.0, 1.5, |_, _| Vec4::new(0.8, 0.9, 0.6, 1.0));
            for p in points.iter().skip(1).step_by(2) {
                if rng.chance(0.6) {
                    let long = rng.range(1.5, 6.0);
                    hanging_vine(&mut leaves, &mut rng, *p, long, 0.8);
                }
            }
        }
    }
    vec![(Mat::Bark, ropes.finish()), (Mat::Vine, leaves.finish())]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn botanical_variants_fit_the_instance_budget() {
        for (meshes, limit) in [
            (botanical::<3>(include_bytes!("../assets/ferns.glb")), 280),
            (botanical::<3>(include_bytes!("../assets/shrubs.glb")), 700),
            (botanical::<3>(include_bytes!("../assets/calathea.glb")), 640),
        ] {
            for m in meshes {
                assert!(!m.indices.is_empty() && m.indices.len() <= 3 * limit);
                assert_eq!(m.positions.len(), m.uvs.len());
                assert!(m.positions.iter().all(|p| Vec3::from_array(*p).is_finite()));
                assert!(m.uvs.iter().any(|uv| uv[0] > 0.1 && uv[1] > 0.1));
            }
        }
        let grass = botanical::<5>(include_bytes!("../assets/bermuda.glb"));
        assert!(tuft(&grass, 5501).indices.len() / 3 <= 110);
    }

    #[test]
    fn the_forest_is_dense_and_the_same_every_time() {
        let a = Flora::grow(1.0);
        let b = Flora::grow(1.0);
        assert_eq!(a.instances(), b.instances());
        assert!(a.instances() > 15_000, "{}", a.instances());
        assert!(a.kinds.iter().all(|k| !k.placed.is_empty()), "every kind grows");
    }

    #[test]
    fn trail_details_fit_the_budget_and_keep_ground_contact() {
        let detail = windrows(1.15);
        let triangles = detail.iter().map(|(_, m)| m.triangle_count()).sum::<usize>();
        assert!(triangles < 240_000, "{triangles} triangles");
        for (_, m) in detail {
            assert!(m.positions.len() > 100 && m.positions.iter().all(|p| Vec3::from_array(*p).is_finite()));
        }
        for (x, z) in [(1.0, 43.0), (-14.0, 6.0), (-41.0, -32.0)] {
            assert_eq!(soil(x, z).y, terrain::height(x, z));
            assert!(
                (soil(x + 0.5, z + 0.5).y - (terrain::height(x, z) + terrain::height(x + 1.0, z + 1.0)) * 0.5).abs()
                    < 0.0001
            );
        }
    }

    #[test]
    fn collisions_do_not_depend_on_the_density() {
        assert_eq!(Flora::grow(0.35).solids.len(), Flora::grow(1.0).solids.len());
    }
}
