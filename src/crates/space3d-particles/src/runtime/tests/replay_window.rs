use super::*;

/// Check the log at every tick against the previous definition over all live layers.
/// The longest layer can disappear during finish, after this tick wrote its last row.
#[test]
fn replay_limit_follows_surviving_layers() {
    let mut h = Harness::new();
    let trail = h.add(ParticleEffect {
        looping: true,
        ..ParticleEffect::new("trail")
            .layer(ParticleLayer::continuous(20.0, 0.1))
            .layer(ParticleLayer::continuous(20.0, 0.25))
            .layer(ParticleLayer::continuous(20.0, 0.05))
    });
    let flash = h.add(burst(3, 0.5));
    let long = h.world.spawn_effect(flash, EffectSpawn::at(Vec3::ZERO).keep());
    let short = h.world.spawn((Transform::IDENTITY, ParticleEmitter::new(trail)));
    h.world.get::<&mut ParticleEmitter>(short).unwrap().on_remove = OnRemove::Clear;
    let mut saw_finish = false;
    for tick in 1..=90 {
        if tick == 50 {
            h.world.despawn(short).unwrap();
        }
        // While paused, live layers retain everything. An empty table still keeps two ticks.
        h.settings.time_scale = if (35..=38).contains(&tick) || tick > 60 {
            0.0
        } else {
            1.0
        };
        let pending = h.rt.log.frames.len() + 1;
        h.tick();
        let dt = DT * h.settings.time_scale;
        let longest =
            h.rt.entries
                .iter()
                .filter(|entry| entry.live)
                .map(|entry| window_ticks(entry.sim.window, dt))
                .max()
                .unwrap_or(1);
        let expected = pending.min(longest.saturating_add(1) as usize);
        assert_eq!(h.rt.log.frames.len(), expected, "tick {tick}");
        assert_eq!(h.rt.log.first_tick(), Some(tick + 1 - expected as u64));
        if h.rt.finished.iter().any(|f| f.entity == long) {
            assert_eq!(tick, 32);
            saw_finish = true;
        }
    }
    assert!(saw_finish);
    assert_eq!(h.rt.log.frames.len(), 2);
}

fn moving(n: usize, layers: usize) -> Harness {
    let mut h = Harness::new();
    h.settings.max_particles_cpu = 1_048_576;
    let mut effect = ParticleEffect {
        looping: true,
        ..ParticleEffect::new("loop")
    };
    for l in 0..layers {
        effect = effect.layer(ParticleLayer::continuous(20.0 + l as f32, 0.1 + (l % 3) as f32 * 0.1));
    }
    let fx = h.add(effect);
    for i in 0..n {
        h.world
            .spawn((Transform::from_xyz(i as f32, 0.0, 0.0), ParticleEmitter::new(fx)));
    }
    h.tick();
    h.rt.log.clear();
    assert_eq!(h.rt.entries.len(), layers * n);
    h
}

/// Run on both revisions with the same profile. Measure transform writes and the fixed tick,
/// excluding backend replay. Each sample averages 32 ticks to amortize the timer.
#[test]
#[ignore = "release particle tick comparison"]
fn tick_cpu_comparison() {
    for (n, layers) in [(16, 2), (100, 5), (500, 2), (500, 5), (1000, 1), (1000, 5)] {
        let mut h = moving(n, layers);
        let mut times = Vec::new();
        for pass in 0..72 {
            let start = std::time::Instant::now();
            for _ in 0..32 {
                for tr in h.world.query_mut::<&mut Transform>() {
                    tr.translation.z += 0.125;
                }
                h.tick();
                std::hint::black_box(&h.rt);
                h.rt.log.clear();
            }
            if pass >= 8 {
                times.push(start.elapsed().as_secs_f64() * 1e6 / 32.0);
            }
        }
        times.sort_by(f64::total_cmp);
        eprintln!(
            "{n} emitters x {layers} layers, median {:.3} us, p95 {:.3} us, {} spawned",
            times[31], times[60], h.rt.spawned
        );
    }
}
