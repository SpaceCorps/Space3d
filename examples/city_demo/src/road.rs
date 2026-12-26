//! Street relief. The central roads use half-metre triangles. Sample the
//! very same triangle under each hub, including the diagonal, at simulation time.
use crate::city::{LANE_LINE, PITCH, Rng};
use crate::procgen::{hash, smooth};
use space3d::prelude::*;
use std::sync::LazyLock;

pub const TILE: f32 = 7.5;
pub const N: usize = 15;
const STEP: f32 = TILE / N as f32;
type Profile = [[f32; N + 1]; N + 1];

// A small bank of damaged sections, shared across the street grid. Leave
// borders, lane paint and parked cars at grade, with runout into junctions.
static PROFILES: LazyLock<[Profile; 32]> = LazyLock::new(|| {
    std::array::from_fn(|seed| {
        let mut rng = Rng::new(9183 + seed as u32);
        let dips: [(f32, f32, f32, f32); 2] = std::array::from_fn(|_| {
            (
                rng.range(0.9, 4.9),
                rng.range(1.0, 6.5),
                rng.range(0.012, 0.038),
                rng.range(0.55, 1.35),
            )
        });
        std::array::from_fn(|j| {
            std::array::from_fn(|i| {
                let x = i as f32 * STEP;
                let z = j as f32 * STEP;
                let fade = smooth(0., 1., z.min(TILE - z))
                    * smooth(0.35, 0.9, x)
                    * smooth(0.20, 0.55, (x - LANE_LINE).abs())
                    * (1. - smooth(4.85, 5.5, x));
                let rut = (x - 0.8)
                    .abs()
                    .min((x - 2.4).abs())
                    .min((x - 3.3).abs())
                    .min((x - 4.9).abs());
                let mut depth = 0.006 * (1. - smooth(0., 0.46, rut)) + rng.range(-0.003, 0.004);
                for (u, v, d, r) in dips {
                    let r2 = ((x - u).powi(2) + ((z - v) * 0.72).powi(2)) / (r * r);
                    depth += d * (1. - r2).max(0.).powi(2);
                }
                -fade * depth
            })
        })
    })
});

pub struct Tile {
    profile: &'static Profile,
    along_z: bool,
    flip: bool,
}

impl Tile {
    pub fn at(x: f32, z: f32) -> Option<Self> {
        if x.abs() >= 300. || z.abs() >= 300. {
            return None;
        }
        let local = |v: f32| v - (v / PITCH).round() * PITCH;
        let (u, v) = (local(x), local(z));
        let along_z = u.abs() < TILE;
        let (across, along) = if along_z { (u, v) } else { (v, u) };
        if across.abs() >= TILE || along.abs() < 2. * TILE {
            return None;
        }
        let seed = hash((x / TILE).floor() as i32 as u32, (z / TILE).floor() as i32 as u32, 741);
        Some(Self {
            profile: &PROFILES[seed as usize % PROFILES.len()],
            along_z,
            flip: across < 0.,
        })
    }

    pub fn h(&self, i: usize, j: usize) -> f32 {
        let (u, v) = if self.along_z { (i, j) } else { (j, i) };
        self.profile[v][if self.flip { N - u } else { u }]
    }

    pub fn normal(&self, i: usize, j: usize) -> Vec3 {
        Vec3::new(
            self.h(i.saturating_sub(1), j) - self.h((i + 1).min(N), j),
            2. * STEP,
            self.h(i, j.saturating_sub(1)) - self.h(i, (j + 1).min(N)),
        )
        .normalize()
    }
}

pub fn height(x: f32, z: f32) -> f32 {
    let Some(tile) = Tile::at(x, z) else { return 0. };
    let u = x.rem_euclid(TILE) / STEP;
    let v = z.rem_euclid(TILE) / STEP;
    let (i, j) = ((u as usize).min(N - 1), (v as usize).min(N - 1));
    let (a, b) = (u - i as f32, v - j as f32);
    let h = |i, j| tile.h(i, j);
    let diagonal = if a > b { h(i + 1, j) } else { h(i, j + 1) };
    h(i, j) * (1. - a.max(b)) + h(i + 1, j + 1) * a.min(b) + diagonal * (a - b).abs()
}

// Bake once on the texture task. Use the road's unlit emissive slot as a
// mipmapped mask for fissures, exposed lips and resurfaced patches (RGB).
pub fn weather(mut set: crate::procgen::TextureSet) -> crate::procgen::TextureSet {
    const SIZE: i32 = 1024;
    let mut image = ImageData::filled(SIZE as u32, SIZE as u32, [0, 0, 0, 255]);
    let mut rng = Rng::new(851);
    let mut mark = |x: i32, y: i32, channel: usize, value: f32| {
        let i = (y.rem_euclid(SIZE) * SIZE + x.rem_euclid(SIZE)) as usize * 4 + channel;
        image.pixels[i] = image.pixels[i].max((255. * value) as u8);
    };
    for _ in 0..3 {
        let (x, y) = (rng.int(1024) as i32, rng.int(1024) as i32);
        let (w, h) = (rng.range(24., 72.), rng.range(47., 128.));
        for j in -135..136 {
            for i in -80..81 {
                let edge = (i as f32).abs() - w;
                let d = edge.max((j as f32).abs() - h) + rng.range(-1., 1.) + (j as f32 * 0.12).sin() * 0.8;
                if d < 0. {
                    mark(x + i, y + j, 2, 0.84);
                }
                mark(x + i, y + j, 0, 0.9 * (1. - smooth(0.7, 2.1, d.abs())));
            }
        }
    }
    // Wandering, tapered cracks with secondary splits and chipped edges.
    for _ in 0..9 {
        let origin = Vec2::new(rng.f(), rng.f()) * SIZE as f32;
        let mut branches = vec![(
            origin,
            rng.f() * std::f32::consts::TAU,
            rng.range(125., 420.) as i32,
            rng.range(1.0, 2.4),
        )];
        while let Some((mut p, mut heading, len, width)) = branches.pop() {
            for i in 0..len {
                if i % 7 == 0 {
                    heading += rng.range(-0.49, 0.49);
                }
                if len > 100 && rng.chance(0.016) {
                    let sign = if rng.chance(0.5) { 1. } else { -1. };
                    branches.push((
                        p,
                        heading + sign * rng.range(0.6, 1.35),
                        rng.range(28., 100.) as i32,
                        width * 0.58,
                    ));
                }
                let radius = width * (1. - i as f32 / len as f32).sqrt() * rng.range(0.6, 1.18);
                let angle = heading + rng.range(-0.7, 0.7);
                p += Vec2::from_angle(angle);
                let center = p.floor().as_ivec2();
                for j in -4..=4 {
                    for k in -4..=4 {
                        let q = center + IVec2::new(k, j);
                        let d = p.distance(q.as_vec2()) - radius;
                        mark(q.x, q.y, 0, (1. - smooth(-0.3, 1., d)) * 0.99);
                        mark(
                            q.x,
                            q.y,
                            1,
                            (1. - smooth(0., 1.4, (d - 0.8).abs())) * rng.range(0.42, 0.95),
                        );
                    }
                }
            }
        }
    }
    set.emissive = image;
    set
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tyre_height_matches_both_triangles_and_is_continuous_at_seams() {
        let mut deepest = 0f32;
        for (x, z) in [(0., 15.), (-7.5, -30.), (30., -7.5), (-22.5, 0.)] {
            let t = Tile::at(x + 1., z + 1.).unwrap();
            for j in 0..N {
                for i in 0..N {
                    let a = t.h(i, j);
                    let d = t.h(i + 1, j + 1);
                    deepest = deepest.min(a);
                    for (u, v, other) in [(0.75, 0.25, t.h(i + 1, j)), (0.25, 0.75, t.h(i, j + 1))] {
                        let sample = height(x + (i as f32 + u) * STEP, z + (j as f32 + v) * STEP);
                        assert!((sample - (a + d + 2. * other) * 0.25).abs() < 1e-6);
                    }
                    assert_eq!(t.h(0, j), 0.);
                    assert_eq!(t.h(N, j), 0.);
                    assert_eq!(t.h(i, 0), 0.);
                    assert_eq!(t.h(i, N), 0.);
                }
            }
        }
        assert!(deepest < -0.015);
    }
}
