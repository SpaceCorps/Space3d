//! Force-field sampling, curl noise and world attractors.

use crate::effect::{Falloff, Force};
use crate::rng::pcg;
use crate::runtime::{LayerSim, WorldAttractor, XformRow};
use space3d_core::glam::Vec3;

/// The step of [`curl_noise`]'s differences, in lattice cells.
const CURL_STEP: f32 = 0.1;

/// The curl of the vector field whose three components are [`value_noise`] of the three seeds
/// [`Force::Turbulence`] uses, by central differences [`CURL_STEP`] apart: a flow without
/// divergence. Each component is within ±3 (the noise's slope is at most 1.5 a cell).
/// `simulate.wgsl`'s `s3dp_curl_noise` is the same sum in the same order.
pub(super) fn curl_noise(p: Vec3) -> Vec3 {
    const SEEDS: [u32; 3] = [0x1f12_3bb5, 0x9e37_79b9, 0x7feb_352d];
    let (dx, dy, dz) = (Vec3::X * CURL_STEP, Vec3::Y * CURL_STEP, Vec3::Z * CURL_STEP);
    // d(component `c`) along `d`, times twice the step
    let diff = |c: usize, d: Vec3| value_noise(p + d, SEEDS[c]) - value_noise(p - d, SEEDS[c]);
    Vec3::new(
        diff(2, dy) - diff(1, dz),
        diff(0, dz) - diff(2, dx),
        diff(1, dx) - diff(0, dy),
    ) * (0.5 / CURL_STEP)
}

/// Value noise in 0..1 on the integer lattice (smoothstep-blended corners).
pub(super) fn value_noise(p: Vec3, seed: u32) -> f32 {
    let i = p.floor();
    let f = p - i;
    let w = f * f * (Vec3::splat(3.0) - 2.0 * f);
    let (x, y, z) = (i.x as i32, i.y as i32, i.z as i32);
    let h = |dx: i32, dy: i32, dz: i32| {
        let k = pcg((x + dx) as u32 ^ pcg((y + dy) as u32 ^ pcg((z + dz) as u32 ^ seed)));
        (k >> 8) as f32 * (1.0 / 16_777_216.0)
    };
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let x0 = lerp(
        lerp(h(0, 0, 0), h(1, 0, 0), w.x),
        lerp(h(0, 1, 0), h(1, 1, 0), w.x),
        w.y,
    );
    let x1 = lerp(
        lerp(h(0, 0, 1), h(1, 0, 1), w.x),
        lerp(h(0, 1, 1), h(1, 1, 1), w.x),
        w.y,
    );
    lerp(x0, x1, w.z)
}

fn attract(center: Vec3, x: Vec3, strength: f32, radius: f32, falloff: Falloff) -> Vec3 {
    let d = center - x;
    let dist = d.length();
    if dist < 1e-5 || (radius > 0.0 && dist > radius) {
        return Vec3::ZERO;
    }
    let k = match falloff {
        Falloff::Constant => 1.0,
        Falloff::Linear if radius > 0.0 => 1.0 - dist / radius,
        Falloff::Linear => 1.0,
        Falloff::InverseSquare => 1.0 / (dist * dist).max(0.01),
    };
    d * (strength * k / dist)
}

/// Acceleration from the layer's forces and the world attractors on a particle at `x`.
pub(super) fn forces(s: &LayerSim, x: Vec3, row: &XformRow, time: f32, world: &[WorldAttractor]) -> Vec3 {
    let mut a = Vec3::ZERO;
    for f in s.forces.iter().flatten() {
        a += match *f {
            Force::Attractor {
                position,
                strength,
                radius,
                falloff,
            } => {
                let c = if s.local {
                    position * row.scale
                } else {
                    row.pos + row.rot * (position * row.scale)
                };
                attract(c, x, strength, radius * row.scale, falloff)
            }
            Force::Vortex { axis, strength, pull } => {
                let (o, ax) = if s.local {
                    (Vec3::ZERO, axis.normalize_or(Vec3::Y))
                } else {
                    (row.pos, (row.rot * axis).normalize_or(Vec3::Y))
                };
                let r = x - o;
                let rp = r - ax * r.dot(ax);
                let d = rp.length();
                if d < 1e-5 {
                    Vec3::ZERO
                } else {
                    let out = rp / d;
                    ax.cross(out) * strength - out * pull
                }
            }
            Force::Turbulence {
                strength,
                frequency,
                speed,
            } => {
                let p = x * frequency + Vec3::splat(time * speed);
                Vec3::new(
                    value_noise(p, 0x1f12_3bb5),
                    value_noise(p, 0x9e37_79b9),
                    value_noise(p, 0x7feb_352d),
                ) * (2.0 * strength)
                    - Vec3::splat(strength)
            }
            Force::Curl {
                strength,
                frequency,
                speed,
            } => curl_noise(x * frequency + Vec3::splat(time * speed)) * strength,
        };
    }
    if s.world_forces != 0 {
        for w in world.iter().filter(|w| w.mask & s.world_forces != 0) {
            let c = if s.local {
                row.rot.inverse() * (w.position - row.pos)
            } else {
                w.position
            };
            a += attract(c, x, w.strength, w.radius, w.falloff);
        }
    }
    a
}
