//! Deterministic sprite particle simulation shared with the Space3d runtime.
//!
//! [`spawn`] schedules emissions into a [`log::TickLog`] on fixed ticks. A
//! [`cpu::CpuSim`] can replay several ticks in one frame. The host chooses the
//! handle type `H` for [`Entry`]. Simulation never resolves assets or touches a GPU.

#![warn(missing_docs)]

pub mod cpu;
pub mod layer;
pub mod log;
pub mod pack;
pub mod rng;
pub mod spawn;

use layer::LayerSim;
use space3d_particle_data::{curve, effect};

/// A layer instance: one sprite layer of one effect instance and its ring of pool slots.
#[derive(Clone, Copy, Debug)]
pub struct Entry<H> {
    /// Whether this slot belongs to an active layer.
    pub live: bool,
    /// Allocation order (never reused, unlike the entry index, whose reuse depends on when the
    /// log is replayed): orders the draws deterministically.
    pub serial: u64,
    /// Index of the emitter transform in the frame.
    pub instance: u32,
    /// Opaque effect identifier supplied by the host.
    pub effect: H,
    /// Index of the sprite layer within the effect.
    pub layer: u16,
    /// First pool slot of the ring.
    pub base: u32,
    /// Ring size (after a budget shrink).
    pub capacity: u32,
    /// Ring size the layer asked for (hot reload compares it).
    pub full_capacity: u32,
    /// Particles spawned so far (the next spawn index).
    pub spawned: u64,
    /// Last tick this layer instance emitted on (its particles are all dead
    /// `window_ticks(sim.window)` ticks later).
    pub last_spawn_tick: u64,
    /// Continuous emission accumulator (32.32 fixed point; time and distance rates together).
    pub acc: u64,
    /// Base seed for deterministic per-particle streams.
    pub seed: u32,
    /// Budget shrink (`capacity / ` the ring asked for) applied to spawn counts.
    pub rate_mul: f32,
    /// `ParticleSettings::quality` the ring was sized for (`lod` layers; 1 for the others): the
    /// quality × LOD multiplier never exceeds it, so the ring always holds its particles.
    pub quality_cap: f32,
    /// Parameters compiled from the layer definition.
    pub sim: LayerSim,
}

impl<H> Entry<H> {
    /// Initialize a ring with a half-period emission offset.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        instance: u32,
        effect: H,
        layer: u16,
        base: u32,
        capacity: u32,
        seed: u32,
        sim: LayerSim,
        rate_mul: f32,
    ) -> Self {
        Self {
            live: true,
            serial: 0,
            instance,
            effect,
            layer,
            base,
            capacity,
            full_capacity: capacity,
            spawned: 0,
            last_spawn_tick: 0,
            // Half a period: the first particle of a rate comes half its interval in.
            acc: 1 << 31,
            seed,
            rate_mul,
            quality_cap: 1.0,
            sim,
        }
    }
}

/// Grow `v` to hold `n` elements (no-op when it does).
pub fn reserve_to<T>(v: &mut Vec<T>, n: usize) {
    if v.capacity() < n {
        v.reserve(n - v.len());
    }
}
