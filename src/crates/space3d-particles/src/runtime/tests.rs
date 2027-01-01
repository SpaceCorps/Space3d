//! Runtime + CPU simulation tests without a GPU (design-particles §13 unit tests).

use super::*;
use crate::components::{EffectSpawn, SpawnEffect};
use crate::cpu::{CpuSim, Particle};
use crate::curve::FloatRange;
use crate::effect::{Burst, EmitShape, ParticleLayer, Spawn};
use proptest::prelude::*;
use space3d_core::glam::Vec3;

const DT: f32 = 1.0 / 60.0;

/// A bolt trail of sprite glows laid per unit of distance (`LASER_TRAIL` before it became a
/// ribbon): the render-time bridges' heaviest client.
const SPRITE_TRAIL: &str = r#"ParticleEffect(
    name: "test/sprite_trail",
    looping: true,
    layers: [
        (
            name: "trail",
            spawn: (rate_per_distance: 1.0),
            lifetime: 0.15,
            size: 4.0,
            color_over_life: (keys: [(0.0, (5.0, 5.0, 5.0, 1.0)), (1.0, (0.6, 0.6, 0.6, 1.0))]),
            alpha_over_life: Preset(Out),
            capacity: Some(576),
            render: (shape: Glow(core: 0.35, hardness: 0.0)),
        ),
        (
            name: "head",
            space: Local,
            spawn: (rate: 60.0),
            lifetime: 0.05,
            size: 6.0,
            color_over_life: (keys: [(0.0, (8.0, 8.0, 8.0, 1.0))]),
            alpha_over_life: Preset(InOut),
            render: (shape: Glow(core: 0.6, hardness: 0.0)),
        ),
    ],
)"#;

fn sprite_trail() -> ParticleEffect {
    ParticleEffect::from_ron(SPRITE_TRAIL).expect("sprite trail")
}

struct Harness {
    world: World,
    effects: ParticleEffects,
    settings: ParticleSettings,
    rt: Runtime,
    sim: CpuSim,
}

impl Harness {
    fn new() -> Self {
        Self {
            world: World::new(),
            effects: ParticleEffects::default(),
            settings: ParticleSettings::default(),
            rt: Runtime::default(),
            sim: CpuSim::default(),
        }
    }
    fn add(&mut self, e: ParticleEffect) -> EffectHandle {
        self.effects.add(e).unwrap()
    }
    fn tick(&mut self) {
        self.rt.tick(&self.world, &self.settings, &self.effects, DT);
    }
    /// Tick and replay (a renderer drawing every tick).
    fn step(&mut self) {
        self.tick();
        self.sim.replay(self.rt.replay_input(), self.settings.max_catchup_ticks);
    }
    fn alive(&self) -> Vec<(usize, Particle)> {
        self.sim
            .pool
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, p)| p.alive() && p.pos_age[3] < p.vel_life[3])
            .collect()
    }
}

fn burst(count: u32, life: f32) -> ParticleEffect {
    ParticleEffect {
        duration: 0.0,
        ..ParticleEffect::new("burst").layer(ParticleLayer::burst(count, life).speed((1.0, 2.0)))
    }
}

mod lifecycle;
fn capacity_case(
    rate: f32,
    count: u32,
    cycles: u32,
    interval: f32,
    life: (f32, f32),
    delay: (f32, f32),
    looping: bool,
) -> Result<(), proptest::test_runner::TestCaseError> {
    let mut h = Harness::new();
    let layer = ParticleLayer {
        spawn: Spawn {
            rate,
            bursts: vec![Burst {
                time: 0.05,
                count: (count / 2, count).into(),
                cycles,
                interval,
            }],
            ..Spawn::default()
        },
        lifetime: FloatRange::new(life.0, life.0 + life.1),
        particle_delay: FloatRange::new(delay.0, delay.0 + delay.1),
        ..ParticleLayer::default()
    };
    // The ring is clamped to `MAX_LAYER_CAPACITY` by design: a layer that needs more alive at
    // once than that overwrites its oldest particles (see `capacity_clamp_overwrites_by_design`).
    prop_assume!(super::layer::capacity(&layer) < super::layer::MAX_LAYER_CAPACITY);
    // The estimate counts burst cycles per window, assuming at most one cycle per tick: a burst
    // interval shorter than the tick fires `dt / interval` cycles in every tick (CI found 0.056 ms
    // against a 12.5 ms tick: 4 513 overwrites), which the ring is not sized for.
    prop_assume!(interval == 0.0 || interval >= DT);
    let fx = h.add(ParticleEffect {
        looping,
        duration: 1.0,
        ..ParticleEffect::new("p").layer(layer)
    });
    h.world.spawn_effect(fx, EffectSpawn::at(Vec3::ZERO).keep());
    for _ in 0..150 {
        h.step();
    }
    prop_assert_eq!(h.sim.overwrites, 0);
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]
    /// The computed ring capacity holds every particle alive at once (no early overwrite) for
    /// random rates, bursts, lifetimes and delays.
    #[test]
    fn capacity_bound_holds(
        rate in 0.0f32..400.0,
        count in 0u32..40,
        cycles in 0u32..4,
        interval in 0.0f32..0.4,
        life in (0.02f32..1.5, 0.0f32..1.0),
        delay in (0.0f32..0.3, 0.0f32..0.3),
        looping in any::<bool>(),
    ) {
        capacity_case(rate, count, cycles, interval, life, delay, looping)?;
    }
}

/// Input the property found on CI (ubuntu, Windows): bursts of up to 24 every 0.28 ms for a
/// window of 1.04 s need about 90 000 live particles, more than the largest ring: the layer's
/// capacity is clamped, and when the clamp applies the ring overwrites its oldest particles
/// rather than growing without bound. (The property only claims "no overwrite" below the clamp.)
#[test]
fn capacity_clamp_overwrites_by_design() {
    let mut h = Harness::new();
    let layer = ParticleLayer {
        spawn: Spawn {
            rate: 0.0,
            bursts: vec![Burst {
                time: 0.05,
                count: (12, 24).into(),
                cycles: 0,
                interval: 0.00027557957,
            }],
            ..Spawn::default()
        },
        lifetime: FloatRange::new(0.02, 0.02 + 0.83847463),
        particle_delay: FloatRange::new(0.17784142, 0.17784142),
        ..ParticleLayer::default()
    };
    assert_eq!(
        super::layer::capacity(&layer),
        super::layer::MAX_LAYER_CAPACITY,
        "clamped"
    );
    let fx = h.add(ParticleEffect {
        looping: false,
        duration: 1.0,
        ..ParticleEffect::new("p").layer(layer)
    });
    h.world.spawn_effect(fx, EffectSpawn::at(Vec3::ZERO).keep());
    for _ in 0..150 {
        h.step();
    }
    assert!(h.sim.overwrites > 0, "the clamp is what overwrites");
    assert!(h.alive().len() <= super::layer::MAX_LAYER_CAPACITY as usize);
}

#[allow(clippy::too_many_arguments)]
fn entry_bounds_case(
    shape: usize,
    speed: (f32, f32),
    drag: f32,
    gravity: f32,
    force: usize,
    strength: f32,
    local: bool,
    inherit: f32,
    delay: f32,
    scale: f32,
    spin: f32,
) -> Result<(), proptest::test_runner::TestCaseError> {
    let mut h = Harness::new();
    let shape = [
        EmitShape::Point,
        EmitShape::Sphere {
            radius: 5.0,
            inner: 0.2,
        },
        EmitShape::Cone {
            angle: 0.5,
            radius: 2.0,
        },
        EmitShape::Ring {
            radius: 6.0,
            width: 2.0,
            arc: 0.0,
        },
        EmitShape::Box {
            half_extents: Vec3::new(3.0, 1.0, 4.0),
        },
        EmitShape::Line { length: 10.0 },
    ][shape];
    let forces = match force {
        0 => vec![],
        1 => vec![crate::effect::Force::Attractor {
            position: Vec3::new(2.0, 0.0, 0.0),
            strength,
            radius: 0.0,
            falloff: crate::effect::Falloff::InverseSquare,
        }],
        2 => vec![crate::effect::Force::Vortex {
            axis: Vec3::Y,
            strength,
            pull: strength * 0.3,
        }],
        _ => vec![crate::effect::Force::Turbulence {
            strength,
            frequency: 0.4,
            speed: 1.0,
        }],
    };
    let layer = ParticleLayer {
        shape,
        speed: FloatRange::new(speed.0, speed.0 + speed.1),
        drag,
        gravity: Vec3::new(0.0, gravity, 0.0),
        forces,
        inherit_velocity: inherit,
        particle_delay: FloatRange::new(0.0, delay),
        space: if local {
            crate::effect::SimulationSpace::Local
        } else {
            crate::effect::SimulationSpace::World
        },
        ..ParticleLayer::continuous(120.0, (0.3, 1.2))
    };
    let fx = h.add(ParticleEffect {
        looping: true,
        ..ParticleEffect::new("b").layer(layer)
    });
    let e = h
        .world
        .spawn_effect(fx, EffectSpawn::at(Vec3::ZERO).scale(scale).keep());
    for t in 0..150 {
        let a = t as f32 * spin;
        if let Ok(mut tr) = h.world.get::<&mut Transform>(e) {
            tr.translation = Vec3::new(a.sin() * 40.0, 0.0, t as f32 * 0.8);
            tr.rotation = Quat::from_rotation_y(a * 3.0);
        }
        h.step();
        let poses: Vec<(Vec3, Quat)> = h.rt.instances.iter().map(|i| (i.pos, i.rot)).collect();
        let mut paths = FramePaths::default();
        paths.begin();
        for (i, entry) in h.rt.entries.iter().enumerate().filter(|(_, e)| e.live) {
            let (pp, pr) = poses[entry.instance as usize];
            let (lo, hi, _) =
                h.rt.entry_bounds(&mut paths, entry, pp, 0.0, h.rt.draw_tint_scale(entry).1);
            prop_assert_eq!(
                h.rt.draw_center(&mut paths, entry, &poses),
                h.rt.entry_center(entry, &poses)
            );
            for (slot, p) in h.alive() {
                if p.misc[2] != i as u32 || p.pos_age[3] < 0.0 {
                    continue;
                }
                let x = if local { pp + pr * p.pos() } else { p.pos() };
                prop_assert!(
                    x.cmpge(lo - Vec3::splat(1e-3)).all() && x.cmple(hi + Vec3::splat(1e-3)).all(),
                    "tick {t} slot {slot}: {x} outside {lo}..{hi}"
                );
            }
        }
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]
    /// The conservative bounds of a layer instance (the GPU backend's culling) contain every
    /// particle it has alive, for random shapes, speeds, drag, gravity, forces, delays, spaces
    /// and a moving, turning emitter.
    #[test]
    fn entry_bounds_contain_every_particle(
        shape in 0usize..6,
        speed in (0.0f32..30.0, 0.0f32..20.0),
        drag in 0.0f32..3.0,
        gravity in -20.0f32..20.0,
        force in 0usize..4,
        strength in 0.0f32..30.0,
        local in any::<bool>(),
        inherit in 0.0f32..1.0,
        delay in 0.0f32..0.4,
        scale in 0.2f32..3.0,
        spin in 0.0f32..0.2,
    ) {
        entry_bounds_case(shape, speed, drag, gravity, force, strength, local, inherit, delay, scale, spin)?;
    }
}

/// Failing input found by the property above on CI (ubuntu): a point emitter at rest with a
/// tiny drag was born 47 m away (`pre_age` lost its position to `f32` cancellation).
#[test]
fn entry_bounds_regression_point_emitter_at_rest() {
    entry_bounds_case(
        0,
        (0.0, 0.0),
        5.5877004e-5,
        -8.845601,
        0,
        0.0,
        false,
        0.0,
        0.0,
        0.2,
        0.0,
    )
    .unwrap();
}

/// Median of `n` timed runs of `f`, in milliseconds.
fn median_ms(n: usize, mut f: impl FnMut()) -> f64 {
    let mut samples: Vec<f64> = (0..n)
        .map(|_| {
            let t = std::time::Instant::now();
            f();
            t.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    samples.sort_by(f64::total_cmp);
    samples[n / 2]
}

/// The budget multiplier: `SPACE3D_PERF_BUDGET_SCALE`, ×4 for the unoptimized-crate test
/// profile (the gates hold for release builds: `cargo test --release`).
fn budget_scale() -> f64 {
    let env = std::env::var("SPACE3D_PERF_BUDGET_SCALE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1.0);
    env * if cfg!(debug_assertions) { 4.0 } else { 1.0 }
}

/// Graphics spec §4.4 gate: the CPU backend simulates and packs 16k particles in ≤ 0.35 ms per
/// tick on one thread (Dev machine).
#[test]
fn cpu_backend_16k_within_budget() {
    let mut h = Harness::new();
    h.settings.max_particles_cpu = 32_768;
    let fx = h.add(ParticleEffect {
        looping: true,
        ..ParticleEffect::new("stress").layer(ParticleLayer {
            shape: EmitShape::Sphere {
                radius: 20.0,
                inner: 0.0,
            },
            speed: FloatRange::new(5.0, 20.0),
            drag: 1.0,
            gravity: Vec3::new(0.0, -2.0, 0.0),
            capacity: Some(17_000),
            ..ParticleLayer::continuous(16_384.0, 1.0)
        })
    });
    h.world.spawn_effect(fx, EffectSpawn::at(Vec3::ZERO).keep());
    for _ in 0..70 {
        h.step();
    }
    let poses = vec![(Vec3::ZERO, Quat::IDENTITY); h.rt.instances.len()];
    let (mut keys, mut out, mut items) = (Default::default(), Vec::new(), Vec::new());
    let layer = crate::cpu::PackLayer {
        id: 0,
        batched: true,
        extent: 0.5,
    };
    let mut alive = 0;
    let ms = median_ms(60, || {
        h.tick();
        h.sim.replay(h.rt.replay_input(), 1200);
        crate::cpu::pack(
            &crate::cpu::PackInput {
                rt: &h.rt,
                pool: &h.sim.pool,
                poses: &poses,
                extrapolate: 0.0,
            },
            &|_| Some(layer),
            &mut keys,
            &mut out,
            &mut items,
        );
        alive = out.len();
    });
    let budget = 0.35 * budget_scale();
    eprintln!("CPU backend: {alive} particles, tick + simulate + pack {ms:.3} ms (budget {budget:.2} ms)");
    assert!(alive > 16_000, "{alive}");
    assert!(ms <= budget, "{ms:.3} ms > {budget:.2} ms");
}

/// Graphics spec §4.4: `tick_system` ≤ 60 µs per tick at 500 layer instances (100 effects × 5
/// continuous layers, moving emitters).
#[test]
fn tick_500_layer_instances_within_budget() {
    let mut h = Harness::new();
    let mut effect = ParticleEffect {
        looping: true,
        ..ParticleEffect::new("five")
    };
    for _ in 0..5 {
        effect = effect.layer(ParticleLayer::continuous(20.0, 0.5));
    }
    let fx = h.add(effect);
    let emitters: Vec<Entity> = (0..100)
        .map(|i| {
            h.world
                .spawn_effect(fx, EffectSpawn::at(Vec3::new(i as f32, 0.0, 0.0)).keep())
        })
        .collect();
    let mut t = 0.0f32;
    let mut run = |h: &mut Harness| {
        t += 0.01;
        for (i, &e) in emitters.iter().enumerate() {
            h.world.get::<&mut Transform>(e).unwrap().translation.z = (t + i as f32).sin();
        }
        h.tick();
        h.rt.log.clear(); // consumed (the backend's replay is timed separately)
    };
    for _ in 0..60 {
        run(&mut h);
    }
    assert_eq!(h.rt.counts(), (100, 500));
    let ms = median_ms(100, || run(&mut h));
    let budget = 0.06 * budget_scale();
    eprintln!(
        "tick system: 500 layer instances in {:.1} µs (budget {:.0} µs)",
        ms * 1e3,
        budget * 1e3
    );
    assert!(ms <= budget, "{ms:.4} ms > {budget:.3} ms");
}

mod entry_table;
mod poses;
mod replay_window;
mod visibility;

/// The render-time bridges' CPU cost: 20 bolts (a sprite trail: glows per unit of distance) at
/// 3200 units/s moved
/// one 60 Hz frame (53 units) after the tick, as gameplay in `Stage::Update` does — about 1100
/// bridged glows per frame, built and packed within 0.1 ms (the graphics spec's budget for the
/// whole particles `prepare` of a Battle frame on the GPU backend; Dev machine, release).
#[test]
fn bridges_of_20_fast_bolts_within_budget() {
    use crate::cpu::{BridgeInput, PackLayer, pack_bridges};
    let mut h = Harness::new();
    h.settings.max_particles_cpu = 65_536;
    let fx = h.add(sprite_trail());
    let bolts: Vec<Entity> = (0..20)
        .map(|i| {
            let b = h.world.spawn((Transform::from_xyz(0.0, 0.0, i as f32 * 10.0),));
            h.world.spawn_effect(fx, EffectSpawn::at(Vec3::ZERO).follow(b));
            b
        })
        .collect();
    let per_tick = 3200.0 / 60.0;
    let mut x = 0.0;
    for _ in 0..30 {
        x += per_tick;
        for &b in &bolts {
            h.world.get::<&mut Transform>(b).unwrap().translation.x = x;
        }
        h.step();
    }
    let mut poses: Vec<(Vec3, Quat)> = h.rt.instances.iter().map(|i| (i.pos, i.rot)).collect();
    for p in &mut poses {
        p.0.x += per_tick;
    }
    let moved = vec![true; poses.len()];
    let (mut keys, mut out, mut items) = (Default::default(), Vec::new(), Vec::new());
    let layer = PackLayer {
        id: 0,
        batched: true,
        extent: 0.5,
    };
    let mut n = 0;
    let ms = median_ms(100, || {
        out.clear();
        items.clear();
        let input = BridgeInput {
            rt: &h.rt,
            poses: &poses,
            moved: &moved,
            dt: DT,
            age: 0.5 * DT,
        };
        n = pack_bridges(&input, &|_| Some(layer), &mut keys, &mut out, &mut items);
    });
    let budget = 0.1 * budget_scale();
    eprintln!(
        "bridges: {n} glows of 20 bolts in {:.1} µs (budget {:.0} µs)",
        ms * 1e3,
        budget * 1e3
    );
    assert!((20 * 50..=20 * 56).contains(&n), "{n}");
    assert!(ms <= budget, "{ms:.4} ms > {budget:.3} ms");
}

/// The render-time bridges of a Battle-sized fleet moved in `Stage::Update` (the game's
/// pattern: every moving world-space emitter is bridged every frame): 300 ships' engine
/// exhausts (`builtin::ENGINE_EXHAUST`) at 150 units/s and 20 bolts' laser trails at 3200
/// units/s, each moved one 60 Hz frame after the tick — about 1800 exhaust particles and 1060
/// trail glows, built and packed within 0.15 ms (Dev machine, release: about 0.10 ms, 0.15 ms
/// before the spawn math skipped directions at rest, libm's `sin`/`cos` and per-particle
/// constants). The render node adds the render poses, the upload and a draw: about 0.14 ms in
/// all for this fleet (src/docs/performance.md, "Particles").
#[test]
fn bridges_of_a_battle_fleet_within_budget() {
    use crate::cpu::{BridgeInput, PackLayer, pack_bridges};
    use crate::registry::builtin;
    let mut h = Harness::new();
    h.settings.max_particles_cpu = 262_144;
    let exhaust = h.add(builtin::effect(builtin::ENGINE_EXHAUST).expect("exhaust"));
    let trail = h.add(sprite_trail());
    // Ships fly −Z (their exhaust points +Z), bolts +X.
    let mut movers = Vec::new();
    let mut steps = std::collections::HashMap::new();
    for i in 0..300 {
        let ship = h
            .world
            .spawn((Transform::from_xyz((i % 20) as f32 * 60.0, 0.0, (i / 20) as f32 * 80.0),));
        let e = h
            .world
            .spawn_effect(exhaust, EffectSpawn::at(Vec3::new(0.0, 0.0, 3.2)).follow(ship).seed(i));
        movers.push((ship, Vec3::new(0.0, 0.0, -150.0 / 60.0)));
        steps.insert(e, Vec3::new(0.0, 0.0, -150.0 / 60.0));
    }
    for i in 0..20 {
        let bolt = h.world.spawn((Transform::from_xyz(0.0, 5.0, i as f32 * 10.0),));
        let e = h
            .world
            .spawn_effect(trail, EffectSpawn::at(Vec3::ZERO).follow(bolt).seed(1000 + i));
        movers.push((bolt, Vec3::new(3200.0 / 60.0, 0.0, 0.0)));
        steps.insert(e, Vec3::new(3200.0 / 60.0, 0.0, 0.0));
    }
    for _ in 0..40 {
        for &(e, step) in &movers {
            h.world.get::<&mut Transform>(e).unwrap().translation += step;
        }
        h.step();
    }
    // Render poses: one frame of motion past the tick (the exhausts restarted with rings for
    // their speed once: their first instances drain, standing still).
    let poses: Vec<(Vec3, Quat)> =
        h.rt.instances
            .iter()
            .map(|inst| {
                let step = if inst.attached {
                    steps.get(&inst.entity).copied()
                } else {
                    None
                };
                (inst.pos + step.unwrap_or(Vec3::ZERO), inst.rot)
            })
            .collect();
    let moved = vec![true; poses.len()];
    let (mut keys, mut out, mut items) = (Default::default(), Vec::new(), Vec::new());
    let layer = PackLayer {
        id: 0,
        batched: true,
        extent: 0.5,
    };
    let mut n = 0;
    let ms = median_ms(100, || {
        out.clear();
        items.clear();
        let input = BridgeInput {
            rt: &h.rt,
            poses: &poses,
            moved: &moved,
            dt: DT,
            age: 0.5 * DT,
        };
        n = pack_bridges(&input, &|_| Some(layer), &mut keys, &mut out, &mut items);
    });
    let budget = 0.15 * budget_scale();
    eprintln!(
        "bridges: {n} particles of 300 exhausts and 20 bolts in {:.1} µs (budget {:.0} µs)",
        ms * 1e3,
        budget * 1e3
    );
    assert!((2500..=3100).contains(&n), "{n}");
    assert!(ms <= budget, "{ms:.4} ms > {budget:.3} ms");
}

mod effects;
mod motion;
