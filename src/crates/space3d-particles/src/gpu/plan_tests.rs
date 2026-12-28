//! Compare GPU draw planning with the independent per-layer path scan and ring addressing.
use super::*;
use crate::ParticleSettings;
use crate::components::{EffectSpawn, SpawnEffect};
use crate::effect::{ParticleEffect, ParticleLayer, SimulationSpace};
use crate::registry::ParticleEffects;
use space3d_core::World;

const DT: f32 = 1.0 / 60.0;

// Four layers on one emitter, including a partial final workgroup and a one-slot ring.
fn fleet(n: usize) -> Runtime {
    let mut effects = ParticleEffects::default();
    let mut effect = ParticleEffect {
        looping: true,
        ..ParticleEffect::new("paths")
    };
    for (i, cap) in [1, 63, 64, 129].into_iter().enumerate() {
        effect = effect.layer(ParticleLayer {
            capacity: Some(cap),
            space: if i == 2 {
                SimulationSpace::Local
            } else {
                SimulationSpace::World
            },
            inherit_velocity: 0.25,
            ..ParticleLayer::continuous(120.0, 0.6).named(format!("layer{i}"))
        });
    }
    let handle = effects.add(effect).unwrap();
    let mut world = World::new();
    for i in 0..n {
        world.spawn_effect(handle, EffectSpawn::at(Vec3::splat(i as f32)).keep());
    }
    let settings = ParticleSettings {
        max_particles_cpu: 262_144,
        ..Default::default()
    };
    let mut rt = Runtime::default();
    rt.tick(&world, &settings, &effects, DT);
    assert_eq!(rt.entries.len(), 4 * n);
    for e in &mut rt.entries {
        e.spawned = 1;
    }
    rt
}

fn move_emitters(rt: &mut Runtime, tick: u64, poses: &mut Vec<(Vec3, Quat)>) {
    rt.tick = tick;
    poses.clear();
    for (i, inst) in rt.instances.iter_mut().enumerate() {
        let p = Vec3::new(i as f32, (tick % 17) as f32, (i as f32 - tick as f32) * 0.25);
        if i % 13 == 0 {
            rt.paths[i] = Default::default();
        } else {
            rt.paths[i].record(tick, 21, inst.pos, p, tick as f32 % 7.0);
        }
        inst.pos = p;
        inst.velocity = Vec3::splat(i as f32 * 0.1);
        poses.push((p + Vec3::Z, Quat::IDENTITY));
    }
    for e in &mut rt.entries {
        e.spawned += 1;
        e.last_spawn_tick = tick;
    }
}

fn layer(e: &Entry) -> Option<PackLayer> {
    Some(PackLayer {
        id: u32::from(e.layer),
        batched: e.layer != 3,
        extent: 0.5 + e.layer as f32,
    })
}

fn plan(sim: &mut GpuSim, rt: &Runtime, poses: &[(Vec3, Quat)], items: &mut Vec<PackItem>) {
    let input = GpuInput {
        poses,
        dt: DT,
        extrapolate: 0.0,
        max_catchup: 4,
        carry: None,
    };
    items.clear();
    sim.plan(rt, &layer, &input, items);
}

#[test]
fn shared_paths_keep_each_box_center_and_ring_slot() {
    let Some(renderer) = super::tests::device() else { return };
    let mut sim = GpuSim::new(renderer.device(), 1);
    let mut rt = fleet(17);
    let (mut poses, mut items) = (Vec::new(), Vec::new());
    for tick in 1..=140 {
        move_emitters(&mut rt, tick, &mut poses);
        // Missing render poses, culling, a reset path and a reused slot.
        rt.instances[2].hidden = tick % 5 == 0;
        if tick == 70 {
            rt.paths[3] = Default::default();
        }
        if tick % 2 == 0 {
            poses.truncate(8);
        }
        plan(&mut sim, &rt, &poses, &mut items);
        let mut keys: Vec<_> = rt
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| !rt.instances[e.instance as usize].hidden)
            .map(|(i, e)| (e.layer, e.serial, i))
            .collect();
        keys.sort_unstable();
        assert_eq!(keys.len(), sim.jobs_len);
        let (mut job, mut record, mut first) = (0, 0, 0);
        for (g, item) in items.iter().enumerate() {
            let (id, serial, idx) = keys[job];
            assert_eq!(
                (item.layer, item.serial, item.args, item.first),
                (id as u32, serial, g as u32, first)
            );
            assert_eq!(item.center, rt.entry_center(&rt.entries[idx], &poses));
            let (mut min, mut max) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
            loop {
                let (_, _, idx) = keys[job];
                let e = &rt.entries[idx];
                let i = e.instance as usize;
                let inst = &rt.instances[i];
                let pose = poses.get(i).copied().unwrap_or((inst.pos, inst.rot));
                let (lo, hi, speed) = if e.sim.local {
                    (pose.0, pose.0, 0.0)
                } else {
                    rt.paths[i]
                        .bounds(tick)
                        .unwrap_or((inst.pos, inst.pos, inst.velocity.length()))
                };
                let (tint, scale) = rt.draw_tint_scale(e);
                let sprite = layer(e).unwrap();
                let size = e.sim.size.0.abs().max(e.sim.size.1.abs()) * scale.abs() * sprite.extent;
                let r = Vec3::splat(e.sim.reach(inst.scale, speed) + size);
                min = min.min(lo - r);
                max = max.max(hi + r);
                let cap = e.capacity;
                let tail = (e.spawned % u64::from(cap)) as u32;
                assert_eq!(
                    &sim.words[job * 4..job * 4 + 4],
                    &tables::job_words(idx as u32, tail, record, g as u32, tint, pose, scale)
                );
                for k in (0..cap).step_by(LANES as usize) {
                    let lanes = (cap - k).min(LANES);
                    let slot = e.base + (tail + k) % cap;
                    assert_eq!(
                        sim.words[sim.records_at + record as usize],
                        [job as u32 | lanes << 24, slot, e.base, cap]
                    );
                    record += 1;
                }
                first += cap;
                job += 1;
                if !sprite.batched || job == keys.len() || keys[job].0 != id {
                    break;
                }
            }
            assert_eq!((item.min, item.max, item.count), (min, max, first - item.first));
        }
        assert_eq!((job, record), (keys.len(), sim.records));
    }
}

#[test]
#[ignore = "CPU draw planning benchmark, run optimized on a development machine"]
fn particle_plan_cpu() {
    let Some(renderer) = super::tests::device() else { return };
    let mut sim = GpuSim::new(renderer.device(), 1);
    let (mut poses, mut items) = (Vec::new(), Vec::new());
    for n in [32, 180, 535] {
        let mut rt = fleet(n);
        let mut times = Vec::new();
        for tick in 1..=650 {
            move_emitters(&mut rt, tick, &mut poses);
            rt.instances[tick as usize % n].hidden = tick % 7 == 0;
            let start = std::time::Instant::now();
            plan(&mut sim, &rt, &poses, &mut items);
            let elapsed = start.elapsed().as_nanos();
            std::hint::black_box((&sim.words, &items));
            if tick > 50 {
                times.push(elapsed);
            }
        }
        times.sort_unstable();
        eprintln!(
            "{n} emitters, plan p50/p95/p99 ns: {} {} {}",
            times[300], times[570], times[594]
        );
    }
}
