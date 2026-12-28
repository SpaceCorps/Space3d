//! Frame motion, smoothing and steady-state allocations.

use super::*;

/// Emission positions of a stream on an emitter moved at 150 units/s, as the CPU backend
/// simulates them, with the app run at `fps` (App::update, 60 Hz ticks: 2 ticks per frame at
/// 30 fps, 1 or 2 at 45), the parent moved in `stage`. Returns the gaps between neighbours
/// (sorted along the motion) after the first half second.
fn stream_gaps(fps: f64, stage: space3d_core::Stage) -> Vec<f32> {
    use space3d_core::{App, Stage, SystemCtx};
    let mut app = App::new();
    app.add_plugin(crate::ParticlesPlugin::default());
    let mut layer = ParticleLayer::continuous(180.0, 5.0).speed(0.0);
    layer.lod = false;
    layer.capacity = Some(4096);
    let fx = app
        .resources
        .expect_mut::<ParticleEffects>()
        .add(ParticleEffect {
            looping: true,
            ..ParticleEffect::new("stream").layer(layer)
        })
        .unwrap();
    let ship = app.world.spawn((Transform::IDENTITY,));
    app.spawn_effect(fx, EffectSpawn::at(Vec3::new(0.0, 0.0, 3.2)).follow(ship));
    let fixed = stage == Stage::FixedUpdate;
    app.add_system(stage, move |ctx: &mut SystemCtx| {
        let dt = if fixed {
            ctx.time().fixed_delta_secs()
        } else {
            ctx.time().delta_secs()
        };
        if let Ok(mut t) = ctx.world.get::<&mut Transform>(ship) {
            t.translation.x += 150.0 * dt;
        }
    });
    let mut sim = CpuSim::default();
    let frame = std::time::Duration::from_secs_f64(1.0 / fps);
    for _ in 0..(2.0 * fps) as usize {
        app.update(frame);
        let rt = &mut app.resources.expect_mut::<ParticleRuntime>().rt;
        sim.replay(rt.replay_input(), 1200);
    }
    let x_now = app.world.get::<&Transform>(ship).unwrap().translation.x;
    let mut xs: Vec<f32> = sim
        .pool
        .iter()
        .filter(|p| p.alive())
        .map(|p| p.pos().x)
        .filter(|&x| x > 75.0 && x < x_now - 10.0)
        .collect();
    xs.sort_by(f32::total_cmp);
    xs.windows(2).map(|w| w[1] - w[0]).collect()
}

/// game#2: an emitter moved in `Stage::Update` whose frames run two fixed ticks (30 fps, and
/// 45 fps: one or two) emits as evenly as one moved on the tick. Every tick used to read the
/// same `Transform`: the first laid the whole frame's motion, the second stacked its particles
/// on one point (beads one frame of motion apart). Each tick now extrapolates the pose by the
/// velocity measured between frames to the tick's time (`frame_motion_system`).
#[test]
fn update_moved_emitters_do_not_bead_at_low_frame_rates() {
    use space3d_core::Stage;
    let ideal = 150.0 / 180.0;
    for (fps, stage) in [
        (30.0, Stage::FixedUpdate),
        (30.0, Stage::Update),
        (45.0, Stage::Update),
        (60.0, Stage::Update),
        (144.0, Stage::Update),
    ] {
        let gaps = stream_gaps(fps, stage);
        let n = gaps.len() as f32;
        let mean = gaps.iter().sum::<f32>() / n;
        let sd = (gaps.iter().map(|g| (g - mean) * (g - mean)).sum::<f32>() / n).sqrt();
        let (lo, hi) = gaps.iter().fold((f32::MAX, 0.0f32), |(a, b), &g| (a.min(g), b.max(g)));
        eprintln!(
            "{fps} fps {stage:?}: {} gaps, mean {mean:.3} sd {sd:.3} min {lo:.3} max {hi:.3}",
            gaps.len()
        );
        assert!(gaps.len() > 100, "{fps} fps {stage:?}: {} gaps", gaps.len());
        assert!(
            (mean - ideal).abs() < 0.02,
            "{fps} fps {stage:?}: mean gap {mean} (ideal {ideal})"
        );
        assert!(
            sd < 0.05 * ideal && lo > 0.8 * ideal && hi < 1.2 * ideal,
            "{fps} fps {stage:?}: gaps sd {sd:.3}, {lo:.3}..{hi:.3} (ideal {ideal:.3})"
        );
    }
}

/// game#2, turning: a ship turned in `Stage::Update` at 30 fps (two ticks per frame) lays the
/// stream of an emitter 20 units off its axis along an even arc.
#[test]
fn update_turned_emitters_do_not_bead() {
    use space3d_core::{App, Stage, SystemCtx};
    let mut app = App::new();
    app.add_plugin(crate::ParticlesPlugin::default());
    let mut layer = ParticleLayer::continuous(180.0, 5.0).speed(0.0);
    layer.lod = false;
    layer.capacity = Some(4096);
    let fx = app
        .resources
        .expect_mut::<ParticleEffects>()
        .add(ParticleEffect {
            looping: true,
            ..ParticleEffect::new("stream").layer(layer)
        })
        .unwrap();
    let ship = app.world.spawn((Transform::IDENTITY,));
    app.spawn_effect(fx, EffectSpawn::at(Vec3::new(0.0, 0.0, 20.0)).follow(ship));
    app.add_system(Stage::Update, move |ctx: &mut SystemCtx| {
        let dt = ctx.time().delta_secs();
        if let Ok(mut t) = ctx.world.get::<&mut Transform>(ship) {
            t.rotation = Quat::from_rotation_y(1.5 * dt) * t.rotation;
        }
    });
    let mut sim = CpuSim::default();
    for _ in 0..90 {
        app.update(std::time::Duration::from_secs_f64(1.0 / 30.0));
        sim.replay(app.resources.expect_mut::<ParticleRuntime>().rt.replay_input(), 1200);
    }
    let mut angles: Vec<f32> = sim
        .pool
        .iter()
        .filter(|p| p.alive())
        .map(|p| p.pos().x.atan2(p.pos().z))
        .filter(|a| (0.5..2.5).contains(a))
        .collect();
    angles.sort_by(f32::total_cmp);
    let ideal = 1.5 / 180.0;
    for w in angles.windows(2) {
        let g = w[1] - w[0];
        assert!((g - ideal).abs() < 0.1 * ideal, "arc gap {g} (ideal {ideal})");
    }
    assert!(angles.len() > 200, "{}", angles.len());
}

/// Particles alive per `bin`-unit bin along +X (skipping the first `skip` and taking `take`).
fn bins(h: &Harness, bin: f32, skip: usize, take: usize) -> Vec<u32> {
    let mut hist = std::collections::BTreeMap::new();
    for (_, p) in h.alive() {
        *hist.entry((p.pos().x / bin).floor() as i32).or_insert(0u32) += 1;
    }
    hist.values().copied().skip(skip).take(take).collect()
}

fn sd(v: &[u32]) -> f32 {
    let n = v.len() as f32;
    let mean = v.iter().sum::<u32>() as f32 / n;
    (v.iter().map(|&c| (c as f32 - mean).powi(2)).sum::<f32>() / n).sqrt()
}

/// game#8: an emitter stepping toward 20 Hz server updates (7.5 units every third tick, 150
/// units/s on average) laid ENGINE_EXHAUST's plume rates (180/s + 0.4 per unit) in beads: 6
/// particles spread over a step and 6 stacked where it paused. With
/// `ParticleEmitter::velocity_smoothing` the time rate follows the distance of each tick
/// against the smoothed speed: an even trail, the same count.
#[test]
fn velocity_smoothing_evens_out_stepped_motion() {
    let run = |smoothing: f32| {
        let mut h = Harness::new();
        let mut layer = ParticleLayer::continuous(180.0, 3.0).speed(0.0);
        layer.spawn.rate_per_distance = 0.4;
        layer.lod = false;
        layer.capacity = Some(4096);
        let fx = h.add(ParticleEffect {
            looping: true,
            ..ParticleEffect::new("plume").layer(layer)
        });
        let e = h.world.spawn((
            Transform::IDENTITY,
            ParticleEmitter::new(fx).with_velocity_smoothing(smoothing),
        ));
        for t in 1..=150u32 {
            h.world.get::<&mut Transform>(e).unwrap().translation.x = 7.5 * (t / 3) as f32;
            h.step();
        }
        // After the smoothing settled (the first half second).
        let b = bins(&h, 2.5, 40, 48);
        (b.iter().sum::<u32>(), sd(&b), b)
    };
    let (n0, sd0, b0) = run(0.0);
    let (n1, sd1, b1) = run(0.15);
    eprintln!("steps without smoothing: {b0:?} sd {sd0:.2}\nwith 0.15 s: {b1:?} sd {sd1:.2}");
    assert!(sd0 > 1.2, "the repro beads: {b0:?}");
    assert!(sd1 < 0.6, "paced: {b1:?}");
    assert!(
        (n1 as f32 - n0 as f32).abs() < 0.05 * n0 as f32,
        "same count: {n0} vs {n1}"
    );
    // A still emitter emits its plain time rate.
    let mut h = Harness::new();
    let fx = h.add(ParticleEffect {
        looping: true,
        ..ParticleEffect::new("still").layer(ParticleLayer::continuous(60.0, 10.0))
    });
    h.world.spawn((
        Transform::IDENTITY,
        ParticleEmitter::new(fx).with_velocity_smoothing(0.15),
    ));
    for _ in 0..60 {
        h.step();
    }
    assert_eq!(h.alive().len(), 60);
}

/// game#10: a `rate_per_distance` ring is sized for `Spawn::max_speed` (100 units/s by
/// default); a looping emitter flying at 600 units/s kept only 26 of its 144 particles (a
/// 10-unit trail instead of 60). It now restarts with rings for its speed after three fast
/// ticks, and the trail is whole.
#[test]
fn distance_rings_grow_with_the_emitter_speed() {
    let mut h = Harness::new();
    let mut layer = ParticleLayer::continuous(0.0, 0.1).speed(0.0);
    layer.spawn.rate_per_distance = 1.2;
    layer.spawn.max_rate_scale = 2.0;
    let fx = h.add(ParticleEffect {
        looping: true,
        ..ParticleEffect::new("fast").layer(layer)
    });
    let e = h
        .world
        .spawn((Transform::IDENTITY, ParticleEmitter::new(fx).with_rate_scale(2.0)));
    for t in 1..=60u32 {
        h.world.get::<&mut Transform>(e).unwrap().translation.x = 10.0 * t as f32;
        h.step();
    }
    let alive = h.alive();
    let xs: Vec<f32> = alive.iter().map(|(_, p)| p.pos().x).collect();
    let span = xs.iter().copied().fold(f32::MIN, f32::max) - xs.iter().copied().fold(f32::MAX, f32::min);
    let reserved = h.rt.state(e).unwrap().reserved;
    eprintln!(
        "alive {} (expected 144), trail {span:.1} units, reserved {reserved}",
        alive.len()
    );
    assert!(alive.len() >= 138, "alive {}", alive.len());
    assert!(span > 56.0, "trail {span}");
    assert!((144..400).contains(&reserved), "rings for 800 units/s: {reserved}");
    // A single jump (a teleport) does not grow them.
    let mut h = Harness::new();
    let mut layer = ParticleLayer::continuous(0.0, 0.1).speed(0.0);
    layer.spawn.rate_per_distance = 1.2;
    let fx = h.add(ParticleEffect {
        looping: true,
        ..ParticleEffect::new("jump").layer(layer)
    });
    let e = h.world.spawn((Transform::IDENTITY, ParticleEmitter::new(fx)));
    h.step();
    let before = h.rt.state(e).unwrap().reserved;
    h.world.get::<&mut Transform>(e).unwrap().translation.x = 5000.0;
    for _ in 0..10 {
        h.step();
    }
    assert_eq!(h.rt.state(e).unwrap().reserved, before);
}

/// game#14: lowering the budget after the pool grew limits new rings at once (refused or
/// shrunk), gives the free tail back, and the stats report the budget in force.
#[test]
fn a_lowered_budget_is_enforced() {
    let mut h = Harness::new();
    h.settings.max_particles_cpu = 262_144;
    let fx = h.add(burst(400, 0.5));
    h.step();
    assert_eq!(h.rt.pool_capacity(), 262_144);
    h.settings.max_particles_cpu = 32_768;
    for _ in 0..120 {
        h.world.spawn_effect(fx, EffectSpawn::at(Vec3::ZERO));
    }
    h.step();
    assert_eq!(h.rt.pool_capacity(), 32_768);
    assert!(h.rt.pool.reserved() <= 32_768, "reserved {}", h.rt.pool.reserved());
    assert!(h.rt.refused + h.rt.shrunk > 0, "the budget binds");
    assert!(h.rt.pool.total() <= 32_768, "the free tail went: {}", h.rt.pool.total());
    assert!(h.rt.pool.high_water() <= 32_768);
    // Raised again: the pool grows back.
    h.settings.max_particles_cpu = 65_536;
    h.step();
    assert_eq!((h.rt.pool_capacity(), h.rt.pool.total()), (65_536, 65_536));
}

/// A map whose `capacity()` moves with its tombstones (entities spawned and despawned every
/// tick) is not a reallocation (`ParticleStats::cpu_reallocations` stays 0 in the steady state).
#[test]
fn emitter_churn_counts_no_reallocations() {
    let mut h = Harness::new();
    let fx = h.add(burst(4, 0.1));
    let mut live = std::collections::VecDeque::new();
    for t in 0..600u32 {
        for _ in 0..3 {
            live.push_back(h.world.spawn_effect(fx, EffectSpawn::at(Vec3::ZERO).keep()));
        }
        while live.len() > 30 {
            let _ = h.world.despawn(live.pop_front().unwrap());
        }
        h.step();
        if t == 300 {
            h.rt.reallocations = 0;
        }
    }
    assert_eq!(h.rt.reallocations, 0);
}

/// The built-in engine plume `fx` on a ship flying +X at 150 units/s for two seconds, `mode`
/// 0 steady, 1 in 20 Hz steps (7.5 units every third tick), 2 easing toward 20 Hz server
/// positions (half the gap per tick, as the game does), with `smoothing` (`None`: the
/// effect's default). Particles alive per 2.5-unit bin from 5 to 50 units behind the ship
/// summed over 8 seeds, and the plume length (95th percentile of the world-space particles'
/// distance behind it).
fn plume_bins(fx: EffectHandle, smoothing: Option<f32>, mode: u8) -> (Vec<u32>, f32) {
    let mut bins = vec![0u32; 18];
    let mut behind = Vec::new();
    for seed in 0..8 {
        let mut h = Harness::new();
        let fx = h.add(crate::registry::builtin::effect(fx).unwrap());
        let mut em = ParticleEmitter::new(fx).with_seed(seed);
        em.velocity_smoothing = smoothing;
        // The flame (the emitter's +Z) points to −X.
        let rot = Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2);
        let e = h.world.spawn((Transform::IDENTITY.with_rotation(rot), em));
        let (mut eased, mut x) = (0.0f32, 0.0);
        for tick in 1..=120u32 {
            x = match mode {
                0 => tick as f32 * 2.5,
                1 => (tick / 3 * 3) as f32 * 2.5,
                _ => {
                    eased += ((tick / 3 * 3 + 3) as f32 * 2.5 - eased) * 0.5;
                    eased
                }
            };
            h.world.get::<&mut Transform>(e).unwrap().translation.x = x;
            h.step();
        }
        for (_, p) in h.alive() {
            let d = x - p.pos().x;
            // (Local-space layers keep emitter-relative positions: far out of this range.)
            if (-10.0..200.0).contains(&d) {
                behind.push(d);
            }
            let k = ((d - 5.0) / 2.5).floor();
            if (0.0..18.0).contains(&k) {
                bins[k as usize] += 1;
            }
        }
    }
    behind.sort_by(f32::total_cmp);
    (bins, behind[behind.len() * 95 / 100])
}

fn cv(v: &[u32]) -> f32 {
    sd(v) / (v.iter().sum::<u32>() as f32 / v.len() as f32).max(1e-3)
}

/// game#8 with the real plumes: a ship easing toward 20 Hz server positions swings between
/// about 65 and 260 units/s within every step. Pacing only the time rate (round 0) left
/// ENGINE_EXHAUST beaded (cv 0.54 with 0.15 s, 0.61 without): the particles of a fast tick
/// inherited 4× the velocity of a slow tick's and bunched up as they drifted. Velocity
/// smoothing now low-passes the inherited velocity too, and the engine plumes default to 0.1 s:
/// the eased plume is as even as a steady one (cv within 1.5×) and as long, and the stepped
/// one too; with smoothing off the repro still beads.
#[test]
fn engine_plumes_stay_even_when_easing_toward_20hz_updates() {
    use crate::registry::builtin;
    for fx in [builtin::ENGINE_EXHAUST, builtin::ENGINE_AFTERBURNER] {
        let name = &builtin::effect(fx).unwrap().name;
        let (steady, steady_len) = plume_bins(fx, None, 0);
        let (off, _) = plume_bins(fx, Some(0.0), 2);
        let (eased, eased_len) = plume_bins(fx, None, 2);
        let (stepped, stepped_len) = plume_bins(fx, None, 1);
        eprintln!(
            "{name}: steady {steady:?} cv {:.3} length {steady_len:.1}\n  eased, off {off:?} cv {:.3}\n  \
             eased {eased:?} cv {:.3} length {eased_len:.1}\n  stepped {stepped:?} cv {:.3} length {stepped_len:.1}",
            cv(&steady),
            cv(&off),
            cv(&eased),
            cv(&stepped),
        );
        assert!(
            cv(&off) > 2.5 * cv(&steady),
            "{name}: the repro beads without smoothing"
        );
        assert!(
            cv(&eased) < 1.5 * cv(&steady),
            "{name}: eased {eased:?} vs steady {steady:?}"
        );
        assert!(
            cv(&stepped) < 1.7 * cv(&steady),
            "{name}: stepped {stepped:?} vs steady {steady:?}"
        );
        for len in [eased_len, stepped_len] {
            assert!(
                (len / steady_len - 1.0).abs() < 0.08,
                "{name}: length {len} vs {steady_len}"
            );
        }
    }
}

/// A jump of more than 8× the smoothed speed (a teleport) restarts the velocity smoothing
/// instead of feeding it: the particles after it inherit the flight velocity, not the jump,
/// and the time rate carries on (it is not paced against the jump).
#[test]
fn velocity_smoothing_restarts_on_a_teleport() {
    let mut h = Harness::new();
    let mut layer = ParticleLayer::continuous(60.0, 1.0).speed(0.0);
    layer.inherit_velocity = 1.0;
    layer.lod = false;
    let fx = h.add(ParticleEffect {
        looping: true,
        velocity_smoothing: 0.1,
        ..ParticleEffect::new("teleport").layer(layer)
    });
    let e = h.world.spawn((Transform::IDENTITY, ParticleEmitter::new(fx)));
    let mut x = 0.0;
    for t in 1..=60u32 {
        x += if t == 30 { 1000.0 } else { 1.0 };
        h.world.get::<&mut Transform>(e).unwrap().translation.x = x;
        h.step();
    }
    let alive = h.alive();
    let fastest = alive.iter().map(|(_, p)| p.vel().length()).fold(0.0, f32::max);
    let after = alive.iter().filter(|(_, p)| p.pos().x > 1000.0).count();
    eprintln!("fastest {fastest:.1} units/s, {after} particles after the jump");
    assert!(fastest < 61.0, "a particle inherited the jump: {fastest}");
    assert!((29..=32).contains(&after), "time rate after the jump: {after}");
}
