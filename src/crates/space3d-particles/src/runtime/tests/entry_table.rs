//! Static GPU parameters are a mirror of the runtime, including freed slots that pending
//! ticks may still reference.
use super::*;
use crate::gpu::tables::{ENTRY_WORDS, Word, entry_words, sync_entries};

fn effect(speed: f32) -> ParticleEffect {
    ParticleEffect {
        looping: true,
        ..ParticleEffect::new("table").layer(ParticleLayer::continuous(12.0, 0.25).speed((speed, speed + 1.0)))
    }
}

fn scene(n: usize) -> (Harness, EffectHandle, Vec<Entity>) {
    let mut h = Harness::new();
    h.settings.max_particles_cpu = 65536;
    let handle = h.add(effect(1.0));
    let entities = (0..n)
        .map(|i| {
            let e = h.world.spawn_effect(handle, EffectSpawn::at(Vec3::X * i as f32).keep());
            h.world.get::<&mut ParticleEmitter>(e).unwrap().on_remove = OnRemove::Clear;
            e
        })
        .collect();
    h.step();
    assert_eq!(h.rt.entries.len(), n);
    (h, handle, entities)
}

fn rebuild(rt: &Runtime, dst: &mut [Word]) {
    for (i, entry) in rt.entries.iter().enumerate() {
        entry_words(entry, &mut dst[i * ENTRY_WORDS..(i + 1) * ENTRY_WORDS]);
    }
}

#[test]
fn sparse_table_matches_full_rebuild_across_release_reuse_and_reload() {
    let (mut h, fx, entities) = scene(120);
    let mut words = vec![[u32::MAX; 4]; 256 * ENTRY_WORDS];
    let mut previous = None;
    let mut check = |rt: &Runtime, reset: bool| {
        let old = words.clone();
        let first = sync_entries(rt, if reset { None } else { previous }, &mut words);
        previous = Some(rt.entries_version);
        let mut reference = old.clone();
        rebuild(rt, &mut reference);
        assert!(reference == words);
        assert_eq!(old[..first.start], words[..first.start]);
        assert_eq!(old[first.end..], words[first.end..]);
        first.start
    };
    assert_eq!(check(&h.rt, false), 0);
    h.step();
    assert_eq!(check(&h.rt, false), 256 * ENTRY_WORDS);
    for i in [3, 37, 97] {
        h.world.despawn(entities[i]).unwrap();
    }
    h.step();
    assert_eq!(check(&h.rt, false), 256 * ENTRY_WORDS);
    // Several allocations and ticks before the next render. Reuse nonadjacent slots.
    for _ in 0..3 {
        h.world.spawn_effect(fx, EffectSpawn::at(Vec3::ZERO).keep());
        h.step();
    }
    assert_eq!(h.rt.entries.len(), 120);
    assert!(check(&h.rt, false) < 120 * ENTRY_WORDS);
    h.effects.set(fx, effect(3.0)).unwrap();
    h.step();
    assert_eq!(check(&h.rt, false), 0);
    h.world.spawn_effect(fx, EffectSpawn::at(Vec3::ZERO).keep());
    h.step();
    assert_eq!(check(&h.rt, false), 120 * ENTRY_WORDS);
    assert_eq!(check(&h.rt, true), 0);
}

#[test]
#[ignore = "timing of the GPU entry table on a quiet host"]
fn entry_table_cpu() {
    for (n, changes) in [(720, 4), (2140, 8), (2140, 2140)] {
        let (mut h, _, _) = scene(n);
        let mut words = vec![[0; 4]; n * ENTRY_WORDS];
        rebuild(&h.rt, &mut words);
        let mut times = [Vec::new(), Vec::new()];
        for pass in 0..55 {
            let previous = h.rt.entries_version;
            for k in 0..changes {
                h.rt.entries_version += 1;
                let i = (pass + k * (n / changes)) % n;
                h.rt.entry_versions[i] = h.rt.entries_version;
                h.rt.entries[i].seed ^= 1;
            }
            for mode in [pass % 2, 1 - pass % 2] {
                let start = std::time::Instant::now();
                for _ in 0..32 {
                    if mode == 0 {
                        rebuild(&h.rt, &mut words);
                    } else {
                        std::hint::black_box(sync_entries(&h.rt, Some(previous), &mut words));
                    }
                    std::hint::black_box(&words);
                }
                if pass >= 5 {
                    times[mode].push(start.elapsed().as_secs_f64() * 1e6 / 32.0);
                }
            }
        }
        for (name, mut t) in ["full", "sparse"].into_iter().zip(times) {
            t.sort_by(f64::total_cmp);
            eprintln!(
                "{name} {n} entries {changes} changed median {:.3} us p95 {:.3} us",
                t[25], t[47]
            );
        }
    }
}
