//! A small seeded random generator and the value noise everything is grown from. The world is
//! the same on every run and every platform.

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

pub fn hash(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32)
        .wrapping_mul(0x8DA6_B343)
        .wrapping_add((y as u32).wrapping_mul(0xD816_3841))
        .wrapping_add(seed.wrapping_mul(0xCB1A_B31F));
    h ^= h >> 13;
    h = h.wrapping_mul(0x5BD1_E995);
    h ^= h >> 15;
    (h & 0x00FF_FFFF) as f32 / 16_777_215.0
}

pub fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

pub fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    smooth(((x - a) / (b - a)).clamp(0.0, 1.0))
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Value noise in `0..1` that repeats every `period` cells (0: never).
pub fn noise_p(x: f32, y: f32, period: i32, seed: u32) -> f32 {
    let (xf, yf) = (x.floor(), y.floor());
    let (tx, ty) = (smooth(x - xf), smooth(y - yf));
    let (mut x0, mut y0) = (xf as i32, yf as i32);
    let (mut x1, mut y1) = (x0 + 1, y0 + 1);
    if period > 0 {
        x0 = x0.rem_euclid(period);
        y0 = y0.rem_euclid(period);
        x1 = x1.rem_euclid(period);
        y1 = y1.rem_euclid(period);
    }
    let a = lerp(hash(x0, y0, seed), hash(x1, y0, seed), tx);
    let b = lerp(hash(x0, y1, seed), hash(x1, y1, seed), tx);
    lerp(a, b, ty)
}

pub fn noise(x: f32, y: f32, seed: u32) -> f32 {
    noise_p(x, y, 0, seed)
}

/// Fractal noise in `0..1`.
pub fn fbm(x: f32, y: f32, octaves: u32, seed: u32) -> f32 {
    let (mut sum, mut amp, mut norm, mut f) = (0.0, 0.5, 0.0, 1.0);
    for o in 0..octaves {
        sum += amp * noise(x * f, y * f, seed + o * 17);
        norm += amp;
        amp *= 0.5;
        f *= 2.03;
    }
    sum / norm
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
