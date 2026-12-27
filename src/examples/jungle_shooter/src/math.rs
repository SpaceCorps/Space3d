//! A small seeded random generator and the value noise everything is grown from. The world is
//! the same on every run and every platform.

use jungle_world::noise::smooth;
pub use jungle_world::noise::{fbm, hash, lerp, noise, noise_p, smoothstep};
use space3d::prelude::*;

/// Xorshift random numbers.
#[derive(Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        let mut r = Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        r.next();
        r.next();
        r
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// In `0..1`.
    pub fn f(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }

    pub fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.f()
    }

    pub fn int(&mut self, n: u32) -> u32 {
        if n == 0 { 0 } else { (self.next() % u64::from(n)) as u32 }
    }

    pub fn chance(&mut self, p: f32) -> bool {
        self.f() < p
    }

    /// An angle in `0..TAU`.
    pub fn angle(&mut self) -> f32 {
        self.f() * std::f32::consts::TAU
    }

    /// A point of the unit sphere.
    pub fn unit(&mut self) -> Vec3 {
        let y = self.range(-1.0, 1.0);
        let a = self.angle();
        let r = (1.0 - y * y).max(0.0).sqrt();
        Vec3::new(r * a.cos(), y, r * a.sin())
    }
}

/// Fractal noise over a unit tile with `cells` cells at the first octave; tiles seamlessly.
pub fn fbm_tile(u: f32, v: f32, cells: i32, octaves: u32, seed: u32) -> f32 {
    let (mut sum, mut amp, mut norm, mut c) = (0.0, 0.5, 0.0, cells);
    for o in 0..octaves {
        sum += amp * noise_p(u * c as f32, v * c as f32, c, seed + o * 31);
        norm += amp;
        amp *= 0.55;
        c *= 2;
    }
    sum / norm
}

/// Noise of a point in space (for rocks and other closed shapes).
pub fn noise3(p: Vec3, seed: u32) -> f32 {
    let z = p.z.floor();
    let t = smooth(p.z - z);
    let z = z as i32;
    let layer = |k: i32| noise(p.x + k as f32 * 37.7, p.y + k as f32 * 11.3, seed);
    lerp(layer(z), layer(z + 1), t)
}

/// A transform that only moves.
pub fn moved_to(translation: Vec3) -> Transform {
    Transform {
        translation,
        ..Transform::IDENTITY
    }
}
