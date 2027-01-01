//! CPU particle pool and fixed-tick kernels. Slot layout and seed streams match
//! the simulation shaders. The caller supplies the log and owns the effect registry.

use crate::effect::{EmitDirection, EmitShape, Facing};
use crate::pack::oct_encode;
use crate::rng::{particle_seed, range, range_exact, rnd, sample24, stream};
use crate::{
    Entry,
    layer::LayerSim,
    log::{SpawnRecord, TickLog, WorldAttractor, XformRow},
};
use space3d_core::glam::{Quat, Vec3};
use std::f32::consts::TAU;

/// A pool slot (48 bytes, the GPU backend's storage layout, `S3dpParticle` in `gpu.wgsl`). Zero
/// = dead.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Particle {
    /// Position (simulation space), age in seconds (< 0: delayed, hidden).
    pub pos_age: [f32; 4],
    /// Velocity (simulation space), lifetime in seconds (0 = dead). A particle dies on the tick
    /// its age reaches its lifetime: `age >= life`, two exactly computed values, so the CPU and
    /// GPU backends agree on every death.
    pub vel_life: [f32; 4],
    /// Octahedral emitter X axis at spawn, seed, layer instance (entry), octahedral emitter Y
    /// axis at spawn (`Facing::EmitterPlane`).
    pub misc: [u32; 4],
}

impl Particle {
    /// Whether this slot holds a particle, including a delayed one.
    pub fn alive(&self) -> bool {
        self.vel_life[3] != 0.0
    }
    /// Position in the layer's simulation space.
    #[inline]
    pub fn pos(&self) -> Vec3 {
        Vec3::new(self.pos_age[0], self.pos_age[1], self.pos_age[2])
    }
    /// Velocity in the layer's simulation space.
    #[inline]
    pub fn vel(&self) -> Vec3 {
        Vec3::new(self.vel_life[0], self.vel_life[1], self.vel_life[2])
    }
}

/// Sub-tick resolution of emission times: a spawn record's span is quantized to 1/16384 of a
/// tick (about 1 µs at 60 Hz), so both backends derive identical spawn times and ages with
/// integer arithmetic.
pub const SUBTICKS: u32 = 16_384;

/// `t` (a fraction of the tick, 0..=1) in sub-tick units.
#[inline]
pub fn subtick_q(t: f32) -> u32 {
    (t.clamp(0.0, 1.0) * SUBTICKS as f32).round() as u32
}

/// Sub-tick time of particle `k` of `count` emitted evenly from `t0` to `t1` (sub-tick units;
/// the first particle at `t0`, the last at `t1`): `t0 + (t1 − t0)·k / (count − 1)` rounded to
/// the nearest, in integers (`t1 − t0 ≤ 2¹⁴` and `k < 2¹⁶`, so the product fits a `u32`). The
/// scheduler gives a continuous record the times its first and last particles cross the rate
/// accumulator's integers (`crate::spawn::continuous`), so the stream is evenly spaced across
/// ticks at any rate; bursts have `t0 == t1`.
#[inline]
pub fn subtick(t0: u32, t1: u32, k: u32, count: u32) -> u32 {
    if t1 > t0 && count > 1 {
        let n = count - 1;
        t0 + ((t1 - t0) * k.min(n) + n / 2) / n
    } else {
        t0
    }
}

/// `(sin, cos)` of `TAU × t` for a turn fraction `t` in 0..1 (a random spawn angle): the nearest
/// quarter turn and minimax polynomials on ±π/4 (Cephes `sinf` / `cosf`), within 2 ulp of libm
/// for about a quarter of its cost (the render-time bridges spawn thousands of particles a
/// frame), with the same bits on every platform.
// Inline the sampling chain into the render-time bridge's target-feature
// loop so that it can use the same hardware rounding instructions.
#[inline(always)]
pub fn sin_cos_turns(t: f32) -> (f32, f32) {
    let x = 4.0 * t;
    let q = x.round();
    let r = (x - q) * std::f32::consts::FRAC_PI_2;
    quadrant_sin_cos(q as i32 as u32, r)
}

// A random turn has exactly 24 fractional bits. Each quarter has 2^22
// steps. Adding half a quarter before shifting gives round-to-nearest
// with ties up, just like (4 * t).round() on these nonnegative samples.
// The signed remainder fits exactly in f32. Scaling by a power of two
// before or after conversion gives the same reduced angle, including +0.
#[inline(always)]
fn sample_sin_cos(bits: u32) -> (f32, f32) {
    const QUARTER: u32 = 1 << 22;
    let q = (bits + QUARTER / 2) >> 22;
    let offset = bits as i32 - (q * QUARTER) as i32;
    quadrant_sin_cos(q, offset as f32 * (std::f32::consts::FRAC_PI_2 / QUARTER as f32))
}

#[inline(always)]
fn quadrant_sin_cos(q: u32, r: f32) -> (f32, f32) {
    let r2 = r * r;
    let s = r + r * r2 * (-1.666_665_5e-1 + r2 * (8.332_161e-3 + r2 * -1.951_529_6e-4));
    let c = 1.0 - 0.5 * r2 + r2 * r2 * (4.166_664_6e-2 + r2 * (-1.388_731_6e-3 + r2 * 2.443_315_7e-5));
    // Spawn angles are random. Swap on odd quarter turns. Bit 1 of
    // the quarter turn controls the sine sign, one turn step ahead for
    // cosine. XOR preserves the sign of zero at the quadrant boundaries.
    let quadrant = q & 3;
    let (sin, cos) = if quadrant & 1 == 0 { (s, c) } else { (c, s) };
    let signed = |v: f32, quarter: u32| f32::from_bits(v.to_bits() ^ ((quarter & 2) << 30));
    (signed(sin, quadrant), signed(cos, quadrant + 1))
}

/// A uniformly distributed unit vector from two uniforms.
#[inline(always)]
fn uniform_dir(u: f32, angle: u32) -> Vec3 {
    let z = 1.0 - 2.0 * u;
    let r = (1.0 - z * z).max(0.0).sqrt();
    let (sin, cos) = sample_sin_cos(angle);
    Vec3::new(r * cos, r * sin, z)
}

/// A direction in the cone around the unit `axis` whose half-angle has the cosine `cos_half`
/// ([`LayerSim`] keeps it per layer).
fn cone_dir(axis: Vec3, cos_half: f32, u: f32, angle: u32) -> Vec3 {
    let (bx, by) = axis.any_orthonormal_pair();
    cone_dir_in(axis, (bx, by), cos_half, u, angle)
}

/// [`cone_dir`] with the basis `(bx, by)` of the axis' normal plane given.
#[inline(always)]
fn cone_dir_in(axis: Vec3, (bx, by): (Vec3, Vec3), cos_half: f32, u: f32, angle: u32) -> Vec3 {
    let cos_t = 1.0 - u * (1.0 - cos_half);
    let sin_t = (1.0 - cos_t * cos_t).max(0.0).sqrt();
    let (sin, cos) = sample_sin_cos(angle);
    (axis * cos_t + (bx * cos + by * sin) * sin_t).normalize_or(axis)
}

#[inline(always)]
fn flatten(s: &LayerSim, v: Vec3) -> Vec3 {
    v - s.flatten_axis * (v.dot(s.flatten_axis) * s.flatten)
}

#[inline(always)]
fn cone_offset(seed: u32, radius: f32, scale: f32) -> Vec3 {
    let (sin, cos) = sample_sin_cos(sample24(seed, stream::SHAPE_A));
    let r = radius * rnd(seed, stream::SHAPE_B).sqrt() * scale;
    Vec3::new(r * cos, r * sin, 0.0)
}

#[inline(always)]
fn fixed_spread(s: &LayerSim, seed: u32) -> Vec3 {
    let (dir, x, y) = s.fixed_dir;
    cone_dir_in(
        dir,
        (x, y),
        s.spread_cos,
        rnd(seed, stream::SPREAD_A),
        sample24(seed, stream::SPREAD_B),
    )
}

// A fixed direction and cone are common for jets. Sample the disk and the
// independent spread together, without constructing an outward direction.
#[inline(always)]
fn emission(s: &LayerSim, seed: u32, scale: f32, moving: bool) -> (Vec3, Vec3) {
    if let EmitShape::Cone { radius, .. } = s.shape
        && matches!(s.direction, EmitDirection::Fixed(_))
        && s.flatten == 0.0
        && s.spread > 0.0
        && moving
    {
        return (cone_offset(seed, radius, scale), fixed_spread(s, seed));
    }
    general_emission(s, seed, scale, moving)
}

#[inline(always)]
fn general_emission(s: &LayerSim, seed: u32, scale: f32, moving: bool) -> (Vec3, Vec3) {
    let needs_outward = moving
        && matches!(
            s.direction,
            EmitDirection::Shape | EmitDirection::Inward | EmitDirection::Tangent
        );
    let (offset, outward) = sample_shape(s, seed, scale, needs_outward);
    if !moving {
        return (offset, Vec3::ZERO);
    }
    let fixed = matches!(s.direction, EmitDirection::Fixed(_));
    let mut dir = match s.direction {
        EmitDirection::Fixed(_) => s.fixed_dir.0,
        EmitDirection::Random => uniform_dir(rnd(seed, stream::DIR_A), sample24(seed, stream::DIR_B)),
        EmitDirection::Inward => -outward,
        EmitDirection::Tangent => Vec3::Y.cross(outward).try_normalize().unwrap_or(Vec3::X),
        _ => outward,
    };
    if s.flatten > 0.0 {
        dir = flatten(s, dir).try_normalize().unwrap_or(dir);
    }
    if s.spread > 0.0 {
        dir = if fixed && s.flatten == 0.0 {
            // The layer's fixed direction: its basis is computed once.
            fixed_spread(s, seed)
        } else {
            cone_dir(
                dir,
                s.spread_cos,
                rnd(seed, stream::SPREAD_A),
                sample24(seed, stream::SPREAD_B),
            )
        };
    }
    (offset, dir)
}

/// Emitter-local offset and "outward" direction of a spawn point of layer `s`'s shape at
/// `scale`. Without `outward` (a fixed or random direction) the shapes that draw it only for
/// the direction skip it (its random streams are its own: nothing else changes).
#[inline(always)]
fn sample_shape(s: &LayerSim, seed: u32, scale: f32, outward: bool) -> (Vec3, Vec3) {
    let (u, v, w) = (
        rnd(seed, stream::SHAPE_A),
        rnd(seed, stream::SHAPE_B),
        rnd(seed, stream::SHAPE_C),
    );
    match s.shape {
        EmitShape::Sphere { radius, inner } => {
            let d = uniform_dir(u, sample24(seed, stream::SHAPE_B));
            let i3 = inner.clamp(0.0, 1.0).powi(3);
            (d * radius * (i3 + (1.0 - i3) * w).cbrt() * scale, d)
        }
        EmitShape::Cone { radius, .. } => {
            let dir = if outward {
                cone_dir(Vec3::NEG_Z, s.cone_cos, w, sample24(seed, stream::DIR_B))
            } else {
                Vec3::NEG_Z
            };
            (cone_offset(seed, radius, scale), dir)
        }
        EmitShape::Ring { radius, width, arc } => {
            let arc = if arc > 0.0 { arc } else { TAU };
            let a = arc * u;
            let r = (radius + (v - 0.5) * width) * scale;
            let out = Vec3::new(a.cos(), 0.0, a.sin());
            (out * r, out)
        }
        EmitShape::Box { half_extents } => {
            let p = Vec3::new(u * 2.0 - 1.0, v * 2.0 - 1.0, w * 2.0 - 1.0) * half_extents * scale;
            let out = p
                .try_normalize()
                .unwrap_or_else(|| uniform_dir(rnd(seed, stream::DIR_A), sample24(seed, stream::DIR_B)));
            (p, out)
        }
        EmitShape::Line { length } => (Vec3::new((u - 0.5) * length * scale, 0.0, 0.0), Vec3::NEG_Z),
        // Point emission is also the GPU fallback for a shape unknown to this runtime.
        _ if !outward => (Vec3::ZERO, Vec3::NEG_Z),
        _ => (Vec3::ZERO, uniform_dir(u, sample24(seed, stream::SHAPE_B))),
    }
}

/// Position and velocity after `t` seconds under constant `gravity` and exponential `drag`
/// (closed form; the pre-aging of particles emitted within a tick or synthesized by prewarm).
///
/// With `k = (1 − e^(−drag·t)) / drag` the position is `x + v·k + gravity·(t − k) / drag`. For a
/// small `drag·t` that difference cancels catastrophically in `f32` (`t − k` is ~1e-9 of `t`,
/// below the rounding of `k`, and the division by `drag` multiplies the error: a particle with
/// drag 5.6e-5 and gravity 8.8 was born 47 m from its emitter), so below [`PRE_AGE_SERIES`] both
/// are the series `k = t·(1 − x/2 + x²/6 − x³/24)` and
/// `(t − k)/drag = t²·(1/2 − x/6 + x²/24 − x³/120)` with `x = drag·t` (truncation below 1e-7
/// relative). `simulate.wgsl`'s `s3dp_pre_age` is the same sum in the same order.
#[inline(always)]
fn pre_age(x: Vec3, v: Vec3, gravity: Vec3, drag: f32, t: f32) -> (Vec3, Vec3) {
    // With no drag the series gives k = t and c = t²/2 exactly.
    // Keep the multiplication and addition order of the general case.
    if drag == 0.0 {
        return (x + v * t + gravity * (t * t * 0.5), v + gravity * t);
    }
    let u = drag * t;
    let e = (-u).exp();
    let (k, c) = if u < PRE_AGE_SERIES {
        let kp = u.mul_add(u.mul_add(u.mul_add(-1.0 / 24.0, 1.0 / 6.0), -0.5), 1.0);
        let cp = u.mul_add(u.mul_add(u.mul_add(-1.0 / 120.0, 1.0 / 24.0), -1.0 / 6.0), 0.5);
        (t * kp, t * t * cp)
    } else {
        let k = (1.0 - e) / drag;
        (k, (t - k) / drag)
    };
    (x + v * k + gravity * c, v * e + gravity * k)
}

/// `drag·t` below which [`pre_age`] uses its series (the WGSL constant `S3DP_PRE_AGE_SERIES`).
const PRE_AGE_SERIES: f32 = 0.05;

mod forces;
use forces::forces;
#[cfg(test)]
use forces::{curl_noise, value_noise};

/// A borrowed tick log and the storage limits decided by the host.
pub struct Replay<'a, H> {
    /// Pending ticks. Replay clears these while retaining the buffers.
    pub log: &'a mut TickLog,
    /// Layer instances indexed by spawn records.
    pub entries: &'a [Entry<H>],
    /// Number of emitter frames to reserve to avoid growing during playback.
    pub instance_capacity: usize,
    /// Number of per-layer drag factors to reserve.
    pub entry_capacity: usize,
    /// High-water mark of the pool in particle slots.
    pub pool_size: u32,
}

/// The CPU simulation state (owned by the render node).
#[derive(Debug, Default)]
pub struct CpuSim {
    /// Slots shared by all layer rings, indexed by base plus wrapped spawn index.
    pub pool: Vec<Particle>,
    /// Emitter frames of the tick being replayed, by instance index.
    xf: Vec<XformRow>,
    /// Drag factor of every entry for the current substep.
    drag: Vec<f32>,
    /// Ticks replayed by the last `replay`.
    pub ticks: u32,
    /// Pool resets (catch-up windows exceeded) since the start.
    pub resets: u32,
    /// Emissions that overwrote a particle still alive (a ring smaller than the layer's peak).
    pub overwrites: u64,
    warned_catchup: bool,
    warned_overwrite: bool,
}

impl CpuSim {
    fn capacities(&self) -> [usize; 3] {
        [self.pool.capacity(), self.xf.capacity(), self.drag.capacity()]
    }

    /// Replay every logged tick (at most `max_catchup`) into the pool; returns the collections
    /// that grew.
    pub fn replay<H>(&mut self, input: Replay<'_, H>, max_catchup: u32) -> u32 {
        let before = self.capacities();
        // By instance and by entry: sized with the runtime's (grown on the frame it grew).
        crate::reserve_to(&mut self.xf, input.instance_capacity);
        crate::reserve_to(&mut self.drag, input.entry_capacity);
        self.ticks = 0;
        let log = input.log;
        if log.frames.is_empty() {
            return 0;
        }
        if log.reset {
            self.pool.fill(Particle::default());
            self.resets += 1;
        }
        let max = max_catchup.max(1) as usize;
        let skip = log.frames.len().saturating_sub(max);
        if skip > 0 {
            if !self.warned_catchup {
                self.warned_catchup = true;
                tracing::warn!(
                    ticks = log.frames.len(),
                    max_catchup,
                    "particles: more pending ticks than ParticleSettings::max_catchup_ticks; the simulation restarts from the last ones (approximate)"
                );
            }
            self.pool.fill(Particle::default());
            self.resets += 1;
        }
        let need = input.pool_size as usize;
        if self.pool.len() < need {
            self.pool.resize(need, Particle::default());
        }
        if self.drag.len() < input.entries.len() {
            self.drag.resize(input.entries.len(), 1.0);
        }
        for f in &log.frames[skip..] {
            for row in &log.rows[f.rows.0 as usize..f.rows.1 as usize] {
                let i = row.instance as usize;
                if self.xf.len() <= i {
                    self.xf.resize(i + 1, XformRow::IDENTITY);
                }
                self.xf[i] = *row;
            }
            let attractors = &log.attractors[f.attractors.0 as usize..f.attractors.1 as usize];
            let substeps = f.substeps.max(1);
            let sub = f.dt / substeps as f32;
            if sub > 0.0 {
                for (d, e) in self.drag.iter_mut().zip(input.entries) {
                    *d = if e.sim.drag > 0.0 {
                        (-e.sim.drag * sub).exp()
                    } else {
                        1.0
                    };
                }
                for s in 0..substeps {
                    let time = (f.time + (s as f32 * sub) as f64) as f32;
                    simulate(
                        &mut self.pool,
                        sub,
                        time,
                        input.entries,
                        &self.drag,
                        &self.xf,
                        attractors,
                    );
                }
            }
            for &(start, len) in &log.clears[f.clears.0 as usize..f.clears.1 as usize] {
                let end = (start + len).min(self.pool.len() as u32);
                self.pool[start.min(end) as usize..end as usize].fill(Particle::default());
            }
            for r in &log.records[f.records.0 as usize..f.records.1 as usize] {
                self.overwrites += emit(&mut self.pool, r, f.dt, input.entries, &self.xf);
            }
            self.ticks += 1;
        }
        log.clear();
        if self.overwrites > 0 && !self.warned_overwrite {
            self.warned_overwrite = true;
            tracing::warn!(
                "particles: a layer emitted faster than its ring holds, the oldest particles were replaced early (set ParticleLayer::capacity or raise Spawn::max_rate_scale)"
            );
        }
        let after = self.capacities();
        before.iter().zip(&after).filter(|(a, b)| a != b).count() as u32
    }
}

/// One substep of every live particle: age, death, forces, `v = (v + a·dt)·drag`, `x += v·dt`.
fn simulate<H>(
    pool: &mut [Particle],
    dt: f32,
    time: f32,
    entries: &[Entry<H>],
    drag: &[f32],
    xf: &[XformRow],
    attractors: &[WorldAttractor],
) {
    for p in pool.iter_mut() {
        let life = p.vel_life[3];
        if life == 0.0 {
            continue;
        }
        let age0 = p.pos_age[3];
        let age = age0 + dt;
        p.pos_age[3] = age;
        if age0 < 0.0 {
            continue; // delayed: only ages
        }
        if age >= life {
            p.vel_life[3] = 0.0;
            continue;
        }
        let e = p.misc[2] as usize;
        let Some(entry) = entries.get(e) else {
            p.vel_life[3] = 0.0;
            continue;
        };
        let s = &entry.sim;
        let mut x = p.pos();
        let mut v = p.vel();
        let mut a = s.gravity;
        if s.forces[0].is_some() || s.world_forces != 0 {
            let row = xf.get(entry.instance as usize).unwrap_or(&XformRow::IDENTITY);
            a += forces(s, x, row, time, attractors);
        }
        v = (v + a * dt) * drag[e];
        x += v * dt;
        p.pos_age = [x.x, x.y, x.z, age];
        p.vel_life = [v.x, v.y, v.z, life];
    }
}

/// Emit the particles of one spawn record into their ring slots; returns how many replaced a
/// particle that was still alive.
fn emit<H>(pool: &mut [Particle], r: &SpawnRecord, dt: f32, entries: &[Entry<H>], xf: &[XformRow]) -> u64 {
    let Some(e) = entries.get(r.entry as usize) else {
        return 0;
    };
    let mut overwrites = 0;
    let row = xf.get(e.instance as usize).unwrap_or(&XformRow::IDENTITY);
    let cap = e.capacity.max(1) as u64;
    let (t0, t1) = (subtick_q(r.t0), subtick_q(r.t1));
    let tick_step = dt * (1.0 / SUBTICKS as f32);
    for k in 0..r.count {
        let index = r.first + k as u64;
        let slot = e.base as usize + (index % cap) as usize;
        if slot >= pool.len() {
            continue;
        }
        let old = &pool[slot];
        if old.vel_life[3] != 0.0 && old.misc[2] == r.entry && old.pos_age[3] < old.vel_life[3] {
            overwrites += 1;
        }
        let fq = subtick(t0, t1, k, r.count);
        pool[slot] = spawn_particle(e, r.entry, row, index, fq, tick_step, r.extra_age);
    }
    overwrites
}

/// Particle `index` of layer instance `e` (entry `entry`), emitted at sub-tick `fq` of the
/// emitter motion `row` (`prev_*` → current pose), aged `(SUBTICKS − fq) × tick_step +
/// extra_age` minus its delay (pre-aged under gravity and drag). The GPU `emit` kernel computes
/// the same particle.
#[inline(always)]
pub fn spawn_particle<H>(
    e: &Entry<H>,
    entry: u32,
    row: &XformRow,
    index: u64,
    fq: u32,
    tick_step: f32,
    extra_age: f32,
) -> Particle {
    let s = &e.sim;
    let seed = particle_seed(e.seed, index);
    let f = fq as f32 * (1.0 / SUBTICKS as f32);
    let (origin, rot) = if s.local {
        (Vec3::ZERO, Quat::IDENTITY)
    } else if row.prev_rot == row.rot {
        (row.prev_pos.lerp(row.pos, f), row.rot)
    } else {
        (row.prev_pos.lerp(row.pos, f), row.prev_rot.lerp(row.rot, f))
    };
    let scale = row.scale;
    // A layer that emits at rest (speed 0, like a trail's glows) needs no direction: its
    // random streams are its own, nothing else changes (the render-time bridges spawn
    // thousands of trail glows a frame).
    let moving = s.speed != (0.0, 0.0);
    let (offset, dir) = emission(s, seed, scale, moving);
    let offset = flatten(s, offset + s.offset * scale);
    let mut vel = Vec3::ZERO;
    if moving {
        let mut speed_mul = crate::layer::power_factor(scale, s.speed_exponent);
        if s.throttle.speed != 0.0 {
            speed_mul *= s.speed_throttle(row.throttle);
        }
        let speed = range(seed, stream::SPEED, s.speed.0, s.speed.1) * speed_mul;
        vel = rot * dir * speed;
    }
    let mut pos = origin + rot * offset;
    if !s.local {
        vel += row.velocity * s.inherit;
    }
    let life = range_exact(seed, stream::LIFETIME, s.lifetime.0, s.lifetime.1);
    let delay = range_exact(seed, stream::DELAY, s.delay.0, s.delay.1);
    // Identical on both backends: one fused multiply-add of an integer, a power-of-two
    // fraction of `dt` and one difference (the GPU `emit` kernel's explicit `fma`: a shader
    // compiler may contract or reassociate a plain `a·b + c − d`).
    let age = ((SUBTICKS - fq) as f32).mul_add(tick_step, extra_age - delay);
    if age > 0.0 {
        (pos, vel) = pre_age(pos, vel, s.gravity, s.drag, age);
    }
    let (x_axis, y_axis) = if matches!(s.facing, Facing::EmitterPlane) {
        (oct_encode(rot * Vec3::X), oct_encode(rot * Vec3::Y))
    } else {
        (0, 0)
    };
    Particle {
        pos_age: [pos.x, pos.y, pos.z, age],
        vel_life: [vel.x, vel.y, vel.z, life.max(0.0)],
        misc: [x_axis, seed, entry, y_axis],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use space3d_particle_data::ParticleLayer;

    #[test]
    fn replaying_two_ticks_at_once_matches_two_frames() {
        let mut layer = ParticleLayer::continuous(1.0, 3.0);
        layer.gravity = Vec3::NEG_Y;
        let entries = [Entry::new(0, (), 0, 0, 2, 7, LayerSim::new(&layer), 1.0)];
        let replay = |sim: &mut CpuSim, log: &mut TickLog| {
            sim.replay(
                Replay {
                    entries: &entries,
                    log,
                    instance_capacity: 1,
                    entry_capacity: 1,
                    pool_size: 2,
                },
                2,
            );
            assert!(log.frames.is_empty());
        };
        let mut log = TickLog::default();
        let mut frame = TickLog::default();
        let mut single = CpuSim::default();
        let mut batched = CpuSim::default();
        for tick in 0..2 {
            for pending in [&mut frame, &mut log] {
                pending.begin(tick, 1.0, 1, tick as f64);
                pending.record(SpawnRecord {
                    entry: 0,
                    first: tick,
                    count: 1,
                    t0: 0.5,
                    t1: 0.5,
                    extra_age: 0.0,
                });
            }
            replay(&mut single, &mut frame);
        }
        replay(&mut batched, &mut log);
        assert_eq!(batched.pool, single.pool);
        assert_eq!(batched.ticks, 2);
        assert_eq!(batched.overwrites, 0);
        assert_eq!(batched.pool[0].vel(), Vec3::NEG_Y * 1.5);
        assert_eq!(batched.pool[1].vel(), Vec3::NEG_Y * 0.5);
    }

    /// `pre_age` against an `f64` reference over the whole range of drags (zero, tiny, around the
    /// series switch, large) and ages: no catastrophic cancellation (a drag of 5.6e-5 once put a
    /// particle 47 m from its emitter).
    #[test]
    fn pre_age_matches_an_f64_reference_for_every_drag() {
        let reference = |x: f64, v: f64, g: f64, drag: f64, t: f64| -> (f64, f64) {
            if drag * t < 1e-9 {
                (x + v * t + g * 0.5 * t * t, v + g * t)
            } else {
                let e = (-drag * t).exp();
                let k = -(-drag * t).exp_m1() / drag;
                (x + v * k + g * (t - k) / drag, v * e + g * k)
            }
        };
        let mut worst = 0.0f64;
        for drag in [0.0f32, 1e-8, 1e-6, 5.5877004e-5, 1e-3, 0.02, 0.1, 1.0, 5.0] {
            for t in [0.0f32, 0.0125, 0.05, 0.3, 1.2, 4.0, 10.0] {
                let (p, v) = pre_age(
                    Vec3::new(1.0, 2.0, 3.0),
                    Vec3::new(4.0, -5.0, 6.0),
                    Vec3::new(0.0, -8.845601, 2.0),
                    drag,
                    t,
                );
                for (i, (x, vel, g)) in [(1.0f64, 4.0f64, 0.0f64), (2.0, -5.0, -8.845601), (3.0, 6.0, 2.0)]
                    .into_iter()
                    .enumerate()
                {
                    let (rp, rv) = reference(x, vel, g, f64::from(drag), f64::from(t));
                    let (gp, gv) = ([p.x, p.y, p.z][i] as f64, [v.x, v.y, v.z][i] as f64);
                    let scale = 1.0 + rp.abs().max(rv.abs());
                    worst = worst.max(((gp - rp).abs() / scale).max((gv - rv).abs() / scale));
                }
            }
        }
        assert!(worst < 2e-4, "worst relative error {worst}");
    }

    /// The curl-noise flow has no sources or sinks: what flows into a small box flows out of it, where the noise the turbulence
    /// uses does not balance. And it stays within its bound.
    #[test]
    fn curl_noise_has_no_divergence() {
        let h = 0.05;
        let turbulence = |p: Vec3| {
            Vec3::new(
                value_noise(p, 0x1f12_3bb5),
                value_noise(p, 0x9e37_79b9),
                value_noise(p, 0x7feb_352d),
            )
        };
        let divergence = |field: &dyn Fn(Vec3) -> Vec3, p: Vec3| {
            ((field(p + Vec3::X * h).x - field(p - Vec3::X * h).x)
                + (field(p + Vec3::Y * h).y - field(p - Vec3::Y * h).y)
                + (field(p + Vec3::Z * h).z - field(p - Vec3::Z * h).z))
                / (2.0 * h)
        };
        let (mut curl, mut plain, mut largest) = (0.0f32, 0.0f32, 0.0f32);
        for i in 0..400 {
            // (points inside lattice cells, away from their faces, where the differences of both span one cell)
            let cell = Vec3::new((i % 7) as f32, (i % 11) as f32, (i % 5) as f32);
            let p = cell
                + Vec3::new(
                    0.3 + 0.4 * (i as f32 * 0.37).fract(),
                    0.3 + 0.4 * (i as f32 * 0.61).fract(),
                    0.5,
                );
            curl += divergence(&curl_noise, p).abs();
            plain += divergence(&turbulence, p).abs();
            largest = largest.max(curl_noise(p).abs().max_element());
        }
        assert!(curl < plain * 0.2, "curl {curl}, the plain noise {plain}");
        assert!(largest > 0.5 && largest <= 3.0, "{largest}");
    }

    #[test]
    fn fixed_cones_match_general_emission() {
        let mut layer = ParticleLayer::continuous(120.0, 0.3);
        layer.shape = EmitShape::Cone {
            radius: 0.6,
            angle: 0.06,
        };
        for axis in [Vec3::Z, Vec3::NEG_Y, Vec3::new(0.1, -0.5, 0.4)] {
            layer.direction = EmitDirection::Fixed(axis);
            for (spread, flatten) in [(0.06, 0.0), (0.1, 0.0), (0.0, 0.0), (0.3, 0.5)] {
                layer.spread = spread;
                layer.flatten = flatten;
                let sim = LayerSim::new(&layer);
                for i in 0..2048 {
                    let seed = particle_seed(7, i);
                    let scale = (i % 31) as f32 * 0.125;
                    let moving = i % 4 != 0;
                    let bits = |(offset, dir): (Vec3, Vec3)| [offset, dir].map(|v| v.to_array().map(f32::to_bits));
                    assert_eq!(
                        bits(emission(&sim, seed, scale, moving)),
                        bits(general_emission(&sim, seed, scale, moving))
                    );
                }
            }
        }
    }

    #[test]
    fn random_angles_match_float_reduction_bit_for_bit() {
        // Cover every representable random turn in release, including the
        // samples immediately on either side of all four rounding boundaries.
        let stride = if cfg!(debug_assertions) { 4096 } else { 1 };
        let check = |bits: u32| {
            let t = bits as f32 * (1.0 / 16_777_216.0);
            let (s, c) = sin_cos_turns(t);
            let (a, b) = sample_sin_cos(bits);
            assert_eq!([a.to_bits(), b.to_bits()], [s.to_bits(), c.to_bits()], "{bits}");
        };
        for bits in (0..1 << 24).step_by(stride) {
            check(bits);
        }
        for eighth in 0..8 {
            let bits = eighth << 21;
            check(bits + 1);
            check((bits + 0xff_ffff) & 0xff_ffff);
        }
    }

    /// `sin_cos_turns` agrees with the f64 reference within 2.5e-7 (2 ulp of 1) over the turn,
    /// and its quadrants are exact at the quarter turns.
    #[test]
    fn sin_cos_turns_is_accurate() {
        let mut worst = 0.0f64;
        for i in 0..=1_000_000u32 {
            let t = i as f32 / 1_000_000.0;
            let (s, c) = sin_cos_turns(t);
            let a = std::f64::consts::TAU * t as f64;
            worst = worst.max((s as f64 - a.sin()).abs()).max((c as f64 - a.cos()).abs());
        }
        assert!(worst < 2.5e-7, "{worst:e}");
        // Floating-point equality alone cannot catch a swapped zero sign.
        for (i, expected) in [[0.0f32, 1.0], [1.0, -0.0], [-0.0, -1.0], [-1.0, 0.0], [0.0, 1.0]]
            .into_iter()
            .enumerate()
        {
            let (s, c) = sin_cos_turns(i as f32 * 0.25);
            assert_eq!([s, c].map(f32::to_bits), expected.map(f32::to_bits));
        }
    }
}
