//! Pack the CPU particle pool and interpolated bridge particles for rendering.
//! Fixed-tick simulation and the pool layout live in `space3d-particle-sim`.

use crate::effect::{Facing, ParticleBlend};
use crate::order::DrawOrder;
use crate::pack::{f16_bits, oct_decode};
use crate::rng::{GOLDEN, pcg, range, rnd, stream};
use crate::runtime::{Bridge, Entry, LayerSim, Runtime};
use space3d_core::glam::{Quat, Vec3, Vec4};
pub(crate) use space3d_particle_sim::cpu::{CpuSim, Particle, SUBTICKS, subtick_q};
use space3d_particle_sim::cpu::{spawn_particle, subtick};
use std::f32::consts::TAU;

pub(crate) use space3d_particle_material::{INSTANCE_SIZE, ParticleInstance};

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
/// into `out`, grouped into draw items, in (render layer, allocation serial) order. `order` is
/// scratch.
pub(crate) fn pack(
    input: &PackInput<'_>,
    layer_of: &dyn Fn(&Entry) -> Option<PackLayer>,
    order: &mut DrawOrder,
    out: &mut Vec<ParticleInstance>,
    items: &mut Vec<PackItem>,
) {
    let rt = input.rt;
    out.clear();
    items.clear();
    let keys = order.update(rt.entries.iter().enumerate().filter_map(|(i, e)| {
        if !e.live || rt.instances[e.instance as usize].hidden {
            return None;
        }
        layer_of(e).map(|l| (l.id, e.serial, i as u32))
    }));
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
            let source = Source::Pool {
                pool: input.pool,
                dt: input.extrapolate,
                pose,
            };
            Batch {
                e,
                ei,
                tint,
                scale,
                source,
            }
            .pack(out, &mut bounds);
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

/// Visit a ring oldest first, even when the pool ends partway through it.
/// Keep the logical capacity when locating the first particle.
#[inline]
fn spawn_order<T>(pool: &[T], base: u32, capacity: u32, spawned: u64) -> impl Iterator<Item = &T> {
    let tail = pool.get(base as usize..).unwrap_or_default();
    let ring = &tail[..tail.len().min(capacity as usize)];
    let start = spawned.checked_rem(u64::from(capacity)).unwrap_or(0) as usize;
    let (front, back) = ring.split_at(start.min(ring.len()));
    back.iter().chain(front)
}

/// The render instance of live particle `p` of a layer `s`, `dt` seconds after its simulated
/// state (extrapolation), if it is visible then (born, not dead).
#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn pack_particle(
    s: &LayerSim,
    plain: bool,
    p: &Particle,
    dt: f32,
    tint: Vec4,
    scale: f32,
    (pose_pos, pose_rot): (Vec3, Quat),
    out: &mut Vec<ParticleInstance>,
    bounds: &mut Bounds,
    halves: impl Fn([f32; 4], [f32; 4]) -> ([u16; 4], [u16; 4]),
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
    let (rot, dir, color) = if plain {
        (0.0, vel, tint)
    } else {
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
        (rot, dir, rgb.extend(a))
    };
    bounds.min = bounds.min.min(pos);
    bounds.max = bounds.max.max(pos);
    // Flipbooks at frames per second need the age in seconds: rotation and age as halves.
    let rot_bits = if s.pack_age {
        f16_bits(rot) as u32 | (f16_bits(age) as u32) << 16
    } else {
        rot.to_bits()
    };
    let (vel_age, tint) = halves([dir.x, dir.y, dir.z, t], color.to_array());
    out.push(ParticleInstance {
        pos_size: [pos.x, pos.y, pos.z, size],
        vel_age,
        tint,
        rot_frame: [rot_bits, pcg(seed.wrapping_add(stream::BITS.wrapping_mul(GOLDEN)))],
    });
}

/// Pack both four-component vertex attributes in one conversion.
#[inline(always)]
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
/// particles written. `order` is scratch.
pub(crate) fn pack_bridges(
    input: &BridgeInput<'_>,
    layer_of: &dyn Fn(&Entry) -> Option<PackLayer>,
    order: &mut DrawOrder,
    out: &mut Vec<ParticleInstance>,
    items: &mut Vec<PackItem>,
) -> u32 {
    let rt = input.rt;
    // No bridge is possible without motion since the tick. Keep the previous order
    // for the next moving frame, when every key will be checked again.
    if !input.moved.contains(&true) {
        return 0;
    }
    let keys = order.update(rt.entries.iter().enumerate().filter_map(|(i, e)| {
        let inst = e.instance as usize;
        if !e.live || e.sim.local || !input.moved.get(inst).copied().unwrap_or(false) || rt.instances[inst].hidden {
            return None;
        }
        layer_of(e).map(|l| (l.id, e.serial, i as u32))
    }));
    if keys.is_empty() {
        return 0;
    }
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
            let source = Source::Bridge { b: &b, age_step };
            Batch {
                e,
                ei,
                tint,
                scale,
                source,
            }
            .pack(out, &mut bounds);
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

enum Source<'a> {
    Pool {
        pool: &'a [Particle],
        dt: f32,
        pose: (Vec3, Quat),
    },
    Bridge {
        b: &'a Bridge,
        age_step: f32,
    },
}

struct Batch<'a> {
    e: &'a Entry,
    ei: u32,
    tint: Vec4,
    scale: f32,
    source: Source<'a>,
}

#[cfg(target_arch = "x86_64")]
fn supports_fast_pack() -> bool {
    std::is_x86_feature_detected!("avx")
        && std::is_x86_feature_detected!("fma")
        && std::is_x86_feature_detected!("f16c")
}

impl Batch<'_> {
    // With plain camera-facing glows, lerping white to white returns exactly
    // white and both angles are zero. Random streams are independently keyed.
    fn plain(&self) -> bool {
        let s = &self.e.sim;
        matches!(s.facing, Facing::Camera)
            && !s.mirror
            && s.flicker.is_none()
            && s.blend != ParticleBlend::Premultiplied
            && s.rotation == (0.0, 0.0)
            && s.angular == (0.0, 0.0)
            && s.color_a == Vec4::ONE
            && s.color_b == Vec4::ONE
    }

    fn pack(&self, out: &mut Vec<ParticleInstance>, bounds: &mut Bounds) {
        #[cfg(target_arch = "x86_64")]
        if supports_fast_pack() {
            // SAFETY: the CPU and OS support all three features.
            return unsafe { self.pack_x86(out, bounds) };
        }
        self.pack_inner(out, bounds, self.plain(), pack_halves);
    }

    // Specialize the whole loop so explicit mul_add operations can use
    // hardware FMA without changing rounding or dispatching per particle.
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx,fma,f16c")]
    unsafe fn pack_x86(&self, out: &mut Vec<ParticleInstance>, bounds: &mut Bounds) {
        // This whole batch has F16C and AVX. Avoid feature checks on every sprite.
        // SAFETY: this method requires both features and the closure runs synchronously here.
        self.pack_inner(out, bounds, self.plain(), |v, tint| unsafe { pack_f16c(v, tint) });
    }

    #[inline(always)]
    fn pack_inner(
        &self,
        out: &mut Vec<ParticleInstance>,
        bounds: &mut Bounds,
        plain: bool,
        halves: impl Fn([f32; 4], [f32; 4]) -> ([u16; 4], [u16; 4]) + Copy,
    ) {
        let Self {
            e,
            ei,
            tint,
            scale,
            ref source,
        } = *self;
        match *source {
            Source::Pool { pool, dt, pose } => {
                for p in spawn_order(pool, e.base, e.capacity, e.spawned) {
                    // Ignore dead slots and the range's previous owner.
                    if p.vel_life[3] != 0.0 && p.misc[2] == ei {
                        pack_particle(&e.sim, plain, p, dt, tint, scale, pose, out, bounds, halves);
                    }
                }
            }
            Source::Bridge { b, age_step } => {
                let (t0, t1) = (subtick_q(b.t0), subtick_q(b.t1));
                for j in 0..b.count {
                    let fq = subtick(t0, t1, j, b.count);
                    let p = spawn_particle(e, ei, &b.row, b.first + j as u64, fq, age_step, 0.0);
                    pack_particle(
                        &e.sim,
                        plain,
                        &p,
                        0.0,
                        tint,
                        scale,
                        (b.row.pos, b.row.rot),
                        out,
                        bounds,
                        halves,
                    );
                }
            }
        }
    }
}

#[test]
fn spawn_order_matches_wrapped_slots_for_partial_pools() {
    let slots = [0, 1, 2, 3, 4, 5, 6];
    for base in 0..=8 {
        for capacity in 0..=9 {
            for spawned in [0, 1, 3, 5, 9, 47, u64::MAX - 10] {
                let expected = (0..capacity).filter_map(|j| {
                    let slot = (spawned + u64::from(j)) % u64::from(capacity);
                    slots.get(base as usize + slot as usize)
                });
                assert!(spawn_order(&slots, base, capacity, spawned).eq(expected));
            }
        }
    }
}

#[test]
fn specialized_packing_preserves_instances_and_bounds() {
    use crate::{registry::builtin, runtime::XformRow};
    let exhaust = builtin::effect(builtin::ENGINE_EXHAUST).unwrap();
    let row = XformRow {
        prev_pos: Vec3::new(0.125, -5.0, 3.0),
        pos: Vec3::new(4.0, 3.5, 0.125),
        rot: Quat::from_rotation_y(0.3),
        velocity: Vec3::new(-1.25, 30.0, 7.0),
        ..XformRow::IDENTITY
    };
    let bridge = Bridge {
        first: u64::from(u32::MAX) - 28,
        count: 67,
        t0: 0.03,
        t1: 0.98,
        row,
    };
    let step = (1.0 / 60.0) / SUBTICKS as f32;
    for drag in [0.0, 0.0625, 12.0] {
        let mut sim = LayerSim::new(&exhaust.layers[0]);
        sim.drag = drag;
        sim.gravity = Vec3::new(0.2, -4.5, 1.0);
        sim.delay = (0.0, 0.003);
        let mut e = Entry::new(0, builtin::ENGINE_EXHAUST, 0, 0, bridge.count, 19, sim, 1.0);
        e.spawned = 103;
        let pool: Vec<_> = (0..bridge.count)
            .map(|i| {
                spawn_particle(
                    &e,
                    3,
                    &row,
                    bridge.first + u64::from(i),
                    subtick(0, SUBTICKS, i, bridge.count),
                    step,
                    0.0,
                )
            })
            .collect();
        for source in [
            Source::Bridge {
                b: &bridge,
                age_step: step,
            },
            Source::Pool {
                pool: &pool,
                dt: 0.002,
                pose: (row.pos, row.rot),
            },
        ] {
            let batch = Batch {
                e: &e,
                ei: 3,
                tint: Vec4::new(0.53, 1.0, 0.75, 0.8),
                scale: 1.75,
                source,
            };
            let (mut reference, mut actual) = (Vec::new(), Vec::new());
            let (mut a, mut b) = (Bounds::EMPTY, Bounds::EMPTY);
            assert!(batch.plain());
            batch.pack_inner(&mut reference, &mut a, false, pack_halves);
            batch.pack(&mut actual, &mut b);
            assert!(!reference.is_empty());
            assert_eq!(
                bytemuck::cast_slice::<_, u8>(&reference),
                bytemuck::cast_slice::<_, u8>(&actual)
            );
            assert_eq!((a.min, a.max, a.radius), (b.min, b.max, b.radius));
        }
    }
}
