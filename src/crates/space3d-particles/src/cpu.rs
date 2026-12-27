//! Pack the CPU particle pool and interpolated bridge particles for rendering.
//! Fixed-tick simulation and the pool layout live in `space3d-particle-sim`.

use crate::effect::{Facing, ParticleBlend};
use crate::pack::{f16_bits, oct_decode};
use crate::rng::{GOLDEN, pcg, range, rnd, stream};
use crate::runtime::{Entry, LayerSim, Runtime};
use space3d_core::glam::{Quat, Vec3, Vec4};
pub(crate) use space3d_particle_sim::cpu::{CpuSim, Particle, SUBTICKS, subtick_q};
use space3d_particle_sim::cpu::{spawn_particle, subtick};
use std::f32::consts::TAU;

/// A render instance (40 bytes, per-instance vertex attributes): written by the CPU pack (or
/// the GPU backend's scatter kernel), read by the sprite vertex shader only.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct ParticleInstance {
    /// `Float32x4`: world position, signed size (negative: mirrored).
    pub pos_size: [f32; 4],
    /// `Float16x4`: world velocity (the plane normal for plane facings), age / life.
    pub vel_age: [u16; 4],
    /// `Float16x4`: linear tint (HDR), alpha (coverage for premultiplied layers).
    pub tint: [u16; 4],
    /// `Uint32x2`: x = rotation (f32 bits, wrapped to ±π; for flipbooks played at frames per
    /// second two halves: rotation, age in seconds), y = random bits.
    pub rot_frame: [u32; 2],
}

/// Bytes per render instance.
pub(crate) const INSTANCE_SIZE: u64 = std::mem::size_of::<ParticleInstance>() as u64;

/// The in-plane basis of a plane-facing sprite (the sprite shader's `s3dp_plane_basis`).
pub(crate) fn plane_basis(n: Vec3) -> (Vec3, Vec3) {
    let helper = if n.y.abs() > 0.99 { Vec3::X } else { Vec3::Y };
    let bx = helper.cross(n).normalize_or(Vec3::X);
    (bx, n.cross(bx))
}

/// What the pack needs to know about a layer instance's render layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PackLayer {
    /// Render layer id (draw parameters, LUT rows).
    pub id: u32,
    /// All emitters of the layer draw in one call (unsorted additive layers).
    pub batched: bool,
    /// Half extent of a sprite per unit of size (size curve maximum × aspect / stretch / 2).
    pub extent: f32,
}

/// A draw of render instances: `count` instances from `first` (CPU backend), or at most `count`
/// from `first` with the instance count in the indirect args `args` (GPU backend).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PackItem {
    pub first: u32,
    pub count: u32,
    pub layer: u32,
    /// Allocation serial of the (first) layer instance: the deterministic tie-break.
    pub serial: u64,
    /// Culling bounds (exact on the CPU backend, conservative on the GPU backend).
    pub min: Vec3,
    pub max: Vec3,
    /// Where the item sorts by depth: the same on both backends and for any render cadence
    /// ([`Runtime::entry_center`]).
    pub center: Vec3,
    /// Index of the item's `DrawIndirectArgs` (GPU backend), `u32::MAX` for direct draws.
    pub args: u32,
}

/// `args` of a direct draw.
pub(crate) const DIRECT: u32 = u32::MAX;

/// Inputs of [`pack`].
pub(crate) struct PackInput<'a> {
    pub rt: &'a Runtime,
    pub pool: &'a [Particle],
    /// Render pose (position, rotation) of every instance (local-space layers).
    pub poses: &'a [(Vec3, Quat)],
    /// Seconds to extrapolate (`Time::alpha × dt`, 0 without extrapolation).
    pub extrapolate: f32,
}

/// Write the render instances of every live, visible layer instance (oldest → newest per ring)
/// into `out`, grouped into draw items, in (render layer, allocation serial) order. `keys` is
/// scratch.
pub(crate) fn pack(
    input: &PackInput<'_>,
    layer_of: &dyn Fn(&Entry) -> Option<PackLayer>,
    keys: &mut Vec<(u32, u64, u32)>,
    out: &mut Vec<ParticleInstance>,
    items: &mut Vec<PackItem>,
) {
    let rt = input.rt;
    keys.clear();
    out.clear();
    items.clear();
    for (i, e) in rt.entries.iter().enumerate() {
        if !e.live || rt.instances[e.instance as usize].hidden {
            continue;
        }
        if let Some(l) = layer_of(e) {
            keys.push((l.id, e.serial, i as u32));
        }
    }
    keys.sort_unstable();
    let mut k = 0;
    while k < keys.len() {
        let (id, serial, first_entry) = keys[k];
        let e0 = &rt.entries[first_entry as usize];
        let Some(layer) = layer_of(e0) else {
            k += 1;
            continue;
        };
        let end = if layer.batched {
            keys[k..]
                .iter()
                .position(|&(l, _, _)| l != id)
                .map_or(keys.len(), |n| k + n)
        } else {
            k + 1
        };
        let start = out.len() as u32;
        let mut bounds = Bounds::EMPTY;
        for &(_, _, ei) in &keys[k..end] {
            let e = &rt.entries[ei as usize];
            let pose = input
                .poses
                .get(e.instance as usize)
                .copied()
                .unwrap_or((Vec3::ZERO, Quat::IDENTITY));
            let (tint, scale) = rt.draw_tint_scale(e);
            pack_entry(input, ei, e, tint, scale, pose, out, &mut bounds);
        }
        let count = out.len() as u32 - start;
        if count > 0 {
            let r = Vec3::splat(bounds.radius * layer.extent);
            items.push(PackItem {
                first: start,
                count,
                layer: id,
                serial,
                min: bounds.min - r,
                max: bounds.max + r,
                center: rt.entry_center(e0, input.poses),
                args: DIRECT,
            });
        }
        k = end;
    }
}

/// Culling bounds of packed particles: positions and the largest sprite size.
struct Bounds {
    min: Vec3,
    max: Vec3,
    radius: f32,
}

impl Bounds {
    const EMPTY: Self = Self {
        min: Vec3::splat(f32::INFINITY),
        max: Vec3::splat(f32::NEG_INFINITY),
        radius: 0.0,
    };
}

#[allow(clippy::too_many_arguments)]
fn pack_entry(
    input: &PackInput<'_>,
    index: u32,
    e: &Entry,
    tint: Vec4,
    scale: f32,
    pose: (Vec3, Quat),
    out: &mut Vec<ParticleInstance>,
    bounds: &mut Bounds,
) {
    let cap = e.capacity as u64;
    let base = e.base as usize;
    for j in 0..cap {
        let slot = base + ((e.spawned + j) % cap) as usize;
        let Some(p) = input.pool.get(slot) else {
            continue;
        };
        // Dead, or a particle of the range's previous owner (dead too by construction).
        if p.vel_life[3] == 0.0 || p.misc[2] != index {
            continue;
        }
        pack_particle(&e.sim, p, input.extrapolate, tint, scale, pose, out, bounds);
    }
}

/// The render instance of live particle `p` of a layer `s`, `dt` seconds after its simulated
/// state (extrapolation), if it is visible then (born, not dead).
#[allow(clippy::too_many_arguments)]
fn pack_particle(
    s: &LayerSim,
    p: &Particle,
    dt: f32,
    tint: Vec4,
    scale: f32,
    (pose_pos, pose_rot): (Vec3, Quat),
    out: &mut Vec<ParticleInstance>,
    bounds: &mut Bounds,
) {
    let life = p.vel_life[3];
    let age = p.pos_age[3] + dt;
    if age < 0.0 || age >= life {
        return;
    }
    let t = age / life;
    let seed = p.misc[1];
    let moving = if p.pos_age[3] >= 0.0 { dt } else { age.max(0.0) };
    let v = p.vel();
    let mut pos = p.pos() + v * moving;
    let mut vel = v;
    if s.local {
        pos = pose_pos + pose_rot * pos;
        vel = pose_rot * vel;
    }
    let mut size = range(seed, stream::SIZE, s.size.0, s.size.1) * scale;
    bounds.radius = bounds.radius.max(size.abs());
    if s.mirror && rnd(seed, stream::MIRROR) < 0.5 {
        size = -size;
    }
    let mut rot = range(seed, stream::ROTATION, s.rotation.0, s.rotation.1)
        + range(seed, stream::ANGULAR, s.angular.0, s.angular.1) * age;
    let dir = match s.facing {
        Facing::Plane { normal } => {
            if s.local {
                pose_rot * normal
            } else {
                normal
            }
        }
        Facing::EmitterPlane => {
            let (mut x, mut n) = (oct_decode(p.misc[0]), oct_decode(p.misc[3]));
            if s.local {
                x = pose_rot * x;
                n = pose_rot * n;
            }
            let (bx, by) = plane_basis(n);
            rot += x.dot(by).atan2(x.dot(bx));
            n
        }
        _ => vel,
    };
    let start = s.color_a.lerp(s.color_b, rnd(seed, stream::COLOR));
    let mut rgb = tint.truncate() * start.truncate();
    if let Some(fl) = s.flicker {
        let phase = rnd(seed, stream::FLICKER);
        let wave = 0.5 + 0.5 * (TAU * (fl.frequency * age + phase)).sin();
        rgb *= 1.0 - fl.amplitude.clamp(0.0, 1.0) * wave;
    }
    let alpha = tint.w * start.w;
    let a = if s.blend == ParticleBlend::Premultiplied {
        rgb *= alpha;
        range(seed, stream::COVERAGE, s.coverage.0, s.coverage.1) * alpha
    } else {
        alpha
    };
    rot -= TAU * (rot / TAU).round();
    bounds.min = bounds.min.min(pos);
    bounds.max = bounds.max.max(pos);
    // Flipbooks at frames per second need the age in seconds: rotation and age as halves.
    let rot_bits = if s.pack_age {
        f16_bits(rot) as u32 | (f16_bits(age) as u32) << 16
    } else {
        rot.to_bits()
    };
    let (vel_age, tint) = pack_halves([dir.x, dir.y, dir.z, t], [rgb.x, rgb.y, rgb.z, a]);
    out.push(ParticleInstance {
        pos_size: [pos.x, pos.y, pos.z, size],
        vel_age,
        tint,
        rot_frame: [rot_bits, pcg(seed.wrapping_add(stream::BITS.wrapping_mul(GOLDEN)))],
    });
}

/// Pack both four-component vertex attributes in one conversion.
#[inline]
fn pack_halves(v: [f32; 4], tint: [f32; 4]) -> ([u16; 4], [u16; 4]) {
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("f16c") && std::is_x86_feature_detected!("avx") {
        // SAFETY: F16C and OS support for AVX were checked above.
        return unsafe { pack_f16c(v, tint) };
    }
    (v.map(f16_bits), tint.map(f16_bits))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx,f16c")]
unsafe fn pack_f16c(v: [f32; 4], tint: [f32; 4]) -> ([u16; 4], [u16; 4]) {
    use crate::pack::F16_MAX;
    use std::arch::x86_64::*;
    // SAFETY: both arrays contain four floats. Loads do not require alignment.
    let x = unsafe { _mm256_set_m128(_mm_loadu_ps(tint.as_ptr()), _mm_loadu_ps(v.as_ptr())) };
    let finite = _mm256_and_ps(x, _mm256_cmp_ps::<_CMP_ORD_Q>(x, x));
    let limited = _mm256_max_ps(_mm256_set1_ps(-F16_MAX), _mm256_min_ps(_mm256_set1_ps(F16_MAX), finite));
    let bits = _mm256_cvtps_ph::<_MM_FROUND_TO_NEAREST_INT>(limited);
    // SAFETY: 128 bits of packed integer lanes, all bit patterns valid.
    let [a, b] = unsafe { std::mem::transmute::<__m128i, [[u16; 4]; 2]>(bits) };
    (a, b)
}

#[test]
fn packed_attributes_match_scalar_rounding() {
    let mut seed = 42u32;
    for _ in 0..16384 {
        let mut sample = || {
            f32::from_bits({
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                seed
            })
        };
        let a = std::array::from_fn(|_| sample());
        let b = std::array::from_fn(|_| sample());
        assert_eq!(pack_halves(a, b), (a.map(f16_bits), b.map(f16_bits)));
    }
}

/// Inputs of [`pack_bridges`].
pub(crate) struct BridgeInput<'a> {
    pub rt: &'a Runtime,
    /// Render pose of every instance.
    pub poses: &'a [(Vec3, Quat)],
    /// Whether each instance's emitter moved since the last tick (its `Transform` chain gives
    /// another pose than the tick read).
    pub moved: &'a [bool],
    /// Tick length (seconds, × `time_scale`).
    pub dt: f32,
    /// Seconds from the last tick to the render time (`Time::alpha × dt`, 0 without
    /// extrapolation): the age of a bridge's oldest end.
    pub age: f32,
}

/// Append the render-time bridges ([`Runtime::bridge`]) of every live, visible world-space
/// layer instance whose emitter moved since the last tick to `out`, as direct draw items in
/// (render layer, allocation serial) order (one per render layer when batched); returns the
/// particles written. `keys` is scratch.
pub(crate) fn pack_bridges(
    input: &BridgeInput<'_>,
    layer_of: &dyn Fn(&Entry) -> Option<PackLayer>,
    keys: &mut Vec<(u32, u64, u32)>,
    out: &mut Vec<ParticleInstance>,
    items: &mut Vec<PackItem>,
) -> u32 {
    let rt = input.rt;
    keys.clear();
    for (i, e) in rt.entries.iter().enumerate() {
        let inst = e.instance as usize;
        if !e.live || e.sim.local || !input.moved.get(inst).copied().unwrap_or(false) || rt.instances[inst].hidden {
            continue;
        }
        if let Some(l) = layer_of(e) {
            keys.push((l.id, e.serial, i as u32));
        }
    }
    if keys.is_empty() {
        return 0;
    }
    keys.sort_unstable();
    let written = out.len();
    let age_step = input.age.max(0.0) * (1.0 / SUBTICKS as f32);
    let mut k = 0;
    while k < keys.len() {
        let (id, serial, first_entry) = keys[k];
        let e0 = &rt.entries[first_entry as usize];
        let Some(layer) = layer_of(e0) else {
            k += 1;
            continue;
        };
        let end = if layer.batched {
            keys[k..]
                .iter()
                .position(|&(l, _, _)| l != id)
                .map_or(keys.len(), |n| k + n)
        } else {
            k + 1
        };
        let start = out.len() as u32;
        let mut bounds = Bounds::EMPTY;
        for &(_, _, ei) in &keys[k..end] {
            let e = &rt.entries[ei as usize];
            let Some(b) = rt.bridge(e, input.poses, input.dt) else {
                continue;
            };
            let (tint, scale) = rt.draw_tint_scale(e);
            let (t0, t1) = (subtick_q(b.t0), subtick_q(b.t1));
            for j in 0..b.count {
                let fq = subtick(t0, t1, j, b.count);
                let p = spawn_particle(e, ei, &b.row, b.first + j as u64, fq, age_step, 0.0);
                pack_particle(&e.sim, &p, 0.0, tint, scale, (b.row.pos, b.row.rot), out, &mut bounds);
            }
        }
        let count = out.len() as u32 - start;
        if count > 0 {
            let r = Vec3::splat(bounds.radius * layer.extent);
            items.push(PackItem {
                first: start,
                count,
                layer: id,
                serial,
                min: bounds.min - r,
                max: bounds.max + r,
                center: rt.entry_center(e0, input.poses),
                args: DIRECT,
            });
        }
        k = end;
    }
    (out.len() - written) as u32
}
