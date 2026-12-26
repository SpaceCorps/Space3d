//! Tree crowns, trunks and buttress roots, vine strips and palm fronds.

use super::*;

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

pub(super) struct Giant {
    pub(super) parts: Vec<(Mat, MeshData)>,
    pub(super) radius: f32,
    /// Buttress angle and length.
    pub(super) roots: Vec<(f32, f32)>,
}

pub(super) fn giant(seed: u64) -> Giant {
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
pub(super) fn tree(seed: u64, leaf: Mat) -> (Vec<(Mat, MeshData)>, f32) {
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

pub(super) fn palm(seed: u64) -> Vec<(Mat, MeshData)> {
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
