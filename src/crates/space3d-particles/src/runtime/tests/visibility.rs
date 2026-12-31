//! Forces, level of detail, camera visibility and emission bridges.

use super::*;

/// Per-layer forces (attractor, vortex, turbulence) and world attractors act on the particles.
#[test]
fn forces_pull_swirl_and_stir() {
    use crate::components::ParticleAttractor;
    use crate::effect::{Falloff, Force};
    let run = |forces: Vec<Force>, world_forces: u32, attractor_mask: u32| {
        let mut h = Harness::new();
        let fx = h.add(ParticleEffect {
            duration: 0.0,
            ..ParticleEffect::new("forces").layer(ParticleLayer {
                shape: EmitShape::Sphere {
                    radius: 1.0,
                    inner: 0.0,
                },
                forces,
                world_forces,
                ..ParticleLayer::burst(20, 5.0)
            })
        });
        h.world.spawn((
            Transform::from_xyz(0.0, 10.0, 0.0),
            ParticleAttractor {
                strength: 20.0,
                radius: 0.0,
                falloff: Falloff::Constant,
                mask: attractor_mask,
            },
        ));
        h.world.spawn_effect(fx, EffectSpawn::at(Vec3::new(5.0, 0.0, 0.0)));
        for _ in 0..30 {
            h.step();
        }
        h.alive().into_iter().map(|(_, p)| p).collect::<Vec<_>>()
    };
    let mean = |ps: &[Particle]| ps.iter().map(|p| p.pos()).sum::<Vec3>() / ps.len() as f32;
    let still = run(vec![], 0, 1);
    assert!(
        (mean(&still) - Vec3::new(5.0, 0.0, 0.0)).length() < 0.5,
        "no force: stays"
    );
    // An attractor at emitter-local (10, 0, 0): world (15, 0, 0).
    let pulled = run(
        vec![Force::Attractor {
            position: Vec3::new(10.0, 0.0, 0.0),
            strength: 20.0,
            radius: 0.0,
            falloff: Falloff::Constant,
        }],
        0,
        1,
    );
    assert!(mean(&pulled).x > 7.0, "pulled toward +X: {}", mean(&pulled));
    // A vortex about Y: angular momentum about the emitter's axis.
    let swirl = run(
        vec![Force::Vortex {
            axis: Vec3::Y,
            strength: 10.0,
            pull: 0.0,
        }],
        0,
        1,
    );
    let spin: f32 = swirl
        .iter()
        .map(|p| (p.pos() - Vec3::new(5.0, 0.0, 0.0)).cross(p.vel()).y)
        .sum();
    assert!(spin > 1.0, "{spin}");
    // Turbulence stirs them, deterministically.
    let turb = || {
        run(
            vec![Force::Turbulence {
                strength: 30.0,
                frequency: 0.5,
                speed: 1.0,
            }],
            0,
            1,
        )
    };
    let (a, b) = (turb(), turb());
    assert_eq!(a, b);
    let moved: f32 = a.iter().zip(&still).map(|(p, q)| (p.pos() - q.pos()).length()).sum();
    assert!(moved > 1.0, "{moved}");
    // Curl noise stirs them too, deterministically: two runs agree and the particles have moved.
    let curl = || {
        run(
            vec![Force::Curl {
                strength: 30.0,
                frequency: 0.5,
                speed: 1.0,
            }],
            0,
            1,
        )
    };
    let (a, b) = (curl(), curl());
    assert_eq!(a, b);
    let moved: f32 = a.iter().zip(&still).map(|(p, q)| (p.pos() - q.pos()).length()).sum();
    assert!(moved > 1.0, "{moved}");
    // A world attractor (entity at y = 10) acts on layers whose mask matches.
    assert!(mean(&run(vec![], 1, 1)).y > 1.0, "attracted up");
    assert!(mean(&run(vec![], 1, 2)).y.abs() < 0.5, "mask mismatch: no effect");
}

/// Distance LOD: full rate up to `near`, `min_scale` from `far`.
#[test]
fn lod_scales_with_camera_distance() {
    let lod = crate::ParticleLod {
        near: 100.0,
        far: 300.0,
        min_scale: 0.25,
    };
    assert_eq!(lod_scale(&lod, 50.0), 1.0);
    assert_eq!(lod_scale(&lod, 200.0), 0.625);
    assert_eq!(lod_scale(&lod, 1000.0), 0.25);
    assert_eq!(lod_scale(&crate::ParticleLod::default(), 1e6), 1.0, "off by default");
}

/// Ring levels: `q / 2^k`, the smallest of q … q/16 holding quality × LOD, 0 for nothing.
#[test]
fn ring_levels_quantize_quality_times_lod() {
    assert_eq!(ring_level(1.0, 1.0), 1.0);
    assert_eq!(ring_level(1.0, 0.6), 1.0);
    assert_eq!(ring_level(1.0, 0.5), 0.5);
    assert_eq!(ring_level(1.0, 0.49), 0.5);
    assert_eq!(ring_level(0.25, 0.25), 0.25);
    assert_eq!(ring_level(0.25, 0.1), 0.125);
    assert_eq!(ring_level(1.0, 0.001), 1.0 / 16.0, "at most four levels down");
    assert_eq!(ring_level(1.0, 0.0), 0.0);
    assert_eq!(ring_level(0.0, 1.0), 0.0);
    // Quality scales every `lod` ring (bursts keep at least one particle).
    let exhaust = crate::registry::builtin::effect(crate::registry::builtin::ENGINE_EXHAUST).unwrap();
    let full: u32 = exhaust.layers.iter().map(capacity).sum();
    let quarter: u32 = exhaust.layers.iter().map(|l| layer::capacity_at(l, 0.25)).sum();
    assert_eq!(full, 171);
    assert_eq!(quarter, 49);
    let explosion = crate::registry::builtin::effect(crate::registry::builtin::EXPLOSION).unwrap();
    for l in &explosion.layers {
        assert!(layer::capacity_at(l, 0.01) >= 1);
        assert_eq!(layer::capacity_at(l, 1.0), capacity(l));
    }
}

/// A camera 400 above the origin looking down (fov 60°, 16:9), and a looping one-layer effect
/// (60/s for 0.5 s: 33 slots at full quality).
fn lod_scene(h: &mut Harness) -> EffectHandle {
    use space3d_render::Camera3d;
    h.world.spawn((
        Transform::from_xyz(0.0, 400.0, 0.0).looking_at(Vec3::ZERO, Vec3::NEG_Z),
        Camera3d::default(),
    ));
    h.rt.aspect = 16.0 / 9.0;
    h.add(ParticleEffect {
        looping: true,
        ..ParticleEffect::new("engine").layer(ParticleLayer::continuous(60.0, 0.5))
    })
}

/// Off screen (`offscreen_scale`), a looping emitter gets rings for its LOD level — none at
/// all at scale 0 — and restarts with full rings when it comes into view (the old instance
/// drains), then back down (after a fall of two levels) when it leaves; a raised quality
/// regrows it the same way. Its fewer particles draw bigger and brighter.
#[test]
fn offscreen_emitters_get_small_rings_and_regrow_in_view() {
    let mut h = Harness::new();
    let fx = lod_scene(&mut h);
    h.settings.offscreen_scale = 0.25;
    // 400 below the camera the view is ±231 tall and ±410 wide (×1.25 margin: ±289, ±513).
    let e = h
        .world
        .spawn_effect(fx, EffectSpawn::at(Vec3::new(800.0, 0.0, 0.0)).keep());
    h.step();
    let reserved = |h: &Harness| h.rt.state(e).unwrap().reserved;
    let full = capacity(&ParticleLayer::continuous(60.0, 0.5));
    assert_eq!(
        reserved(&h),
        layer::capacity_at(&ParticleLayer::continuous(60.0, 0.5), 0.25)
    );
    let i = h.rt.by_entity[&e];
    let entry = h.rt.entries[h.rt.instances[i as usize].entries[0] as usize];
    let (_, size) = h.rt.draw_tint_scale(&entry);
    assert!((size - 2f32.sqrt()).abs() < 1e-6, "thinned 4×: particles 1.41× as big");
    for _ in 0..30 {
        h.step();
    }
    // Into view: a full ring (the off-screen instance drains).
    h.world.get::<&mut Transform>(e).unwrap().translation.x = 300.0;
    h.step();
    assert_eq!(reserved(&h), full);
    assert_eq!(h.rt.counts().0, 2, "the old instance drains");
    let (_, size) =
        h.rt.draw_tint_scale(&h.rt.entries[h.rt.instances[h.rt.by_entity[&e] as usize].entries[0] as usize]);
    assert_eq!(size, 1.0);
    // Out again: a quarter is two levels down, so it shrinks back.
    h.world.get::<&mut Transform>(e).unwrap().translation.x = -900.0;
    h.step();
    assert!(reserved(&h) < full);
    // Culled entirely: no ring for its `lod` layers, and full ones once in view.
    h.settings.offscreen_scale = 0.0;
    let hidden = h
        .world
        .spawn_effect(fx, EffectSpawn::at(Vec3::new(0.0, 0.0, 700.0)).keep());
    h.step();
    assert_eq!(h.rt.state(hidden).unwrap().reserved, 0);
    h.world.get::<&mut Transform>(hidden).unwrap().translation.z = 0.0;
    h.step();
    assert_eq!(h.rt.state(hidden).unwrap().reserved, full);
    // Quality: a quarter, then raised back to 1 (the looping emitter regrows).
    h.settings.quality = 0.25;
    let q = h
        .world
        .spawn_effect(fx, EffectSpawn::at(Vec3::new(10.0, 0.0, 0.0)).keep());
    h.step();
    assert_eq!(
        h.rt.state(q).unwrap().reserved,
        layer::capacity_at(&ParticleLayer::continuous(60.0, 0.5), 0.25)
    );
    h.settings.quality = 1.0;
    h.step();
    assert_eq!(h.rt.state(q).unwrap().reserved, full);
    assert_eq!(h.rt.refused, 0);
}

/// Under a LOD, the emitters new in a tick start the most visible first: when the budget holds
/// only some, the ones in view get it.
#[test]
fn new_emitters_in_view_are_served_first() {
    let mut h = Harness::new();
    let fx = lod_scene(&mut h);
    h.settings.offscreen_scale = 0.5;
    let full = capacity(&ParticleLayer::continuous(60.0, 0.5));
    // Room for 4 full rings (Normal priority stops at 90 %).
    h.settings.max_particles_cpu = (full as f32 * 4.0 / 0.9).ceil() as u32 + 1;
    // Off-screen emitters spawned first (entity order), then 4 in view.
    let off: Vec<Entity> = (0..6)
        .map(|k| {
            h.world
                .spawn_effect(fx, EffectSpawn::at(Vec3::new(900.0 + 10.0 * k as f32, 0.0, 0.0)).keep())
        })
        .collect();
    let on: Vec<Entity> = (0..4)
        .map(|k| {
            h.world
                .spawn_effect(fx, EffectSpawn::at(Vec3::new(20.0 * k as f32, 0.0, 0.0)).keep())
        })
        .collect();
    h.step();
    for e in &on {
        assert_eq!(h.rt.state(*e).unwrap().reserved, full, "in view: a full ring");
    }
    assert!(off.iter().all(|e| h.rt.state(*e).unwrap().reserved < full));
}

/// A looping instance whose layer the budget refused retries it every `RETRY_TICKS` ticks and
/// gets it once there is room (the failed retries are not counted as refusals again).
#[test]
fn refused_looping_layers_retry() {
    let mut h = Harness::new();
    let fx = h.add(ParticleEffect {
        looping: true,
        ..ParticleEffect::new("engine").layer(ParticleLayer::continuous(60.0, 0.5))
    });
    let full = capacity(&ParticleLayer::continuous(60.0, 0.5));
    // The burst leaves too little for even an eighth of the ring under Normal's 90 %.
    h.settings.max_particles_cpu = full + 3;
    let hog = h.add(ParticleEffect {
        priority: EffectPriority::Critical,
        ..burst(full, 0.5)
    });
    h.world.spawn_effect(hog, EffectSpawn::at(Vec3::ZERO));
    h.step();
    let e = h.world.spawn_effect(fx, EffectSpawn::at(Vec3::ZERO).keep());
    h.step();
    assert_eq!(
        h.rt.state(e).unwrap().reserved,
        0,
        "refused while the burst holds the pool"
    );
    let refused = h.rt.refused;
    // The burst ends after 0.5 s; the retry comes within RETRY_TICKS after that.
    for _ in 0..(32 + RETRY_TICKS) {
        h.step();
    }
    let got = h.rt.state(e).unwrap().reserved;
    assert!(
        got > 0 && got < full,
        "retried: a ring (shrunk to fit 90 % of the pool): {got}"
    );
    assert_eq!(h.rt.refused, refused, "failed retries are not counted");
    assert!(!h.alive().is_empty());
}

/// The render-time bridge of an emitter that gameplay moved after the tick (`Stage::Update`)
/// is the next tick's emission laid from the last tick's pose to the render pose: the same
/// spawn indices, count and span of the tick, and the same positions along the same motion,
/// so the bridge turns into the simulated trail without a jump. An emitter where the tick saw
/// it has none.
#[test]
fn bridge_previews_the_next_tick() {
    use crate::cpu::{BridgeInput, PackLayer, pack_bridges};
    let mut h = Harness::new();
    let mut layer = ParticleLayer::continuous(30.0, 1.0).speed(0.0);
    layer.spawn.rate_per_distance = 0.5;
    layer.capacity = Some(4096);
    let fx = h.add(ParticleEffect {
        looping: true,
        ..ParticleEffect::new("trail").layer(layer)
    });
    let bolt = h.world.spawn((Transform::IDENTITY,));
    let e = h.world.spawn_effect(fx, EffectSpawn::at(Vec3::ZERO).follow(bolt));
    let set = |h: &mut Harness, x: f32| h.world.get::<&mut Transform>(bolt).unwrap().translation.x = x;
    for t in 1..=4 {
        set(&mut h, 10.0 * t as f32);
        h.step();
    }
    let i = h.rt.by_entity[&e] as usize;
    let ei = h.rt.instances[i].entries()[0];
    let entry = h.rt.entries[ei as usize];
    let mut poses: Vec<(Vec3, Quat)> = h.rt.instances.iter().map(|inst| (inst.pos, inst.rot)).collect();
    assert!(
        h.rt.bridge(&entry, &poses, DT).is_none(),
        "still since the tick: no bridge"
    );

    // Gameplay moves the bolt 10 units after the tick; the render pose follows.
    set(&mut h, 50.0);
    poses[i].0 = Vec3::new(50.0, 0.0, 0.0);
    let b = h.rt.bridge(&entry, &poses, DT).expect("bridge");
    let moved = vec![true; poses.len()];
    let (mut keys, mut out, mut items) = (Default::default(), Vec::new(), Vec::new());
    let layer_of = |_: &Entry| {
        Some(PackLayer {
            id: 0,
            batched: true,
            extent: 0.5,
        })
    };
    let input = BridgeInput {
        rt: &h.rt,
        poses: &poses,
        moved: &moved,
        dt: DT,
        age: 0.0,
    };
    let n = pack_bridges(&input, &layer_of, &mut keys, &mut out, &mut items);
    // 30/s × 1/60 s (the gap is the whole motion of a tick) + 0.5 per unit × 10 units.
    assert!((5..=6).contains(&b.count), "{b:?}");
    assert_eq!((n, out.len(), items.len()), (b.count, b.count as usize, 1));
    assert_eq!((items[0].first, items[0].count), (0, b.count));
    assert_eq!(b.first, entry.spawned);
    // Laid from the tick's pose to the render pose (a particle may land exactly on the render
    // pose: the one whose accumulator crossing ends the span).
    for p in &out {
        assert!(p.pos_size[0] > 40.0 && p.pos_size[0] <= 50.0, "{:?}", p.pos_size);
    }

    // A stationary frame emits nothing, even when the previous order is still in scratch.
    // Motion resumes with the same keys but a new position, age and sprite extent.
    let mut next_out = Vec::new();
    let mut next_items = Vec::new();
    let stopped = vec![false; poses.len()];
    let still = BridgeInput {
        moved: &stopped,
        ..input
    };
    assert_eq!(
        pack_bridges(&still, &layer_of, &mut keys, &mut next_out, &mut next_items),
        0
    );
    assert!(next_out.is_empty() && next_items.is_empty());
    let mut farther = poses.clone();
    farther[i].0.x += 8.0;
    let resumed = BridgeInput {
        poses: &farther,
        age: 0.5 * DT,
        ..input
    };
    let larger = |entry: &Entry| layer_of(entry).map(|l| PackLayer { extent: 1.5, ..l });
    let count = pack_bridges(&resumed, &larger, &mut keys, &mut next_out, &mut next_items);
    assert!(count > n);
    let (mut reference_out, mut reference_items) = (Vec::new(), Vec::new());
    pack_bridges(
        &resumed,
        &larger,
        &mut Default::default(),
        &mut reference_out,
        &mut reference_items,
    );
    assert_eq!(next_items, reference_items);
    assert_eq!(
        bytemuck::cast_slice::<_, u8>(&next_out),
        bytemuck::cast_slice::<_, u8>(&reference_out)
    );

    // The next tick reads the moved pose and emits exactly the bridge.
    h.tick();
    let rec = *h.rt.log.records.iter().find(|r| r.entry == ei).expect("record");
    assert_eq!((rec.first, rec.count, rec.t0, rec.t1), (b.first, b.count, b.t0, b.t1));
    h.sim.replay(h.rt.replay_input(), h.settings.max_catchup_ticks);
    let cap = entry.capacity as u64;
    for (j, p) in out.iter().enumerate() {
        let slot = entry.base as usize + ((b.first + j as u64) % cap) as usize;
        let sim = h.sim.pool[slot];
        let d = sim.pos() - Vec3::new(p.pos_size[0], p.pos_size[1], p.pos_size[2]);
        assert!(
            d.length() < 1e-4,
            "particle {j}: simulated {} bridged {:?}",
            sim.pos(),
            p.pos_size
        );
    }
    // A time rate alone bridges the share of a tick's motion the gap stands for.
    set(&mut h, 55.0);
    poses[i].0 = Vec3::new(55.0, 0.0, 0.0);
    let entry = h.rt.entries[ei as usize];
    let half = h.rt.bridge(&entry, &poses, DT).map_or(0, |b| b.count);
    assert!(
        (2..=3).contains(&half),
        "half a tick of the rate (0.25) + 0.5 × 5 units: {half}"
    );
}
