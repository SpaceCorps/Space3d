use super::*;

// ---- 4. datagram links ------------------------------------------------------------------------

/// With no RTT sample yet the RTO is conservative, and a late ack of a presumed-lost record
/// still samples the RTT: sync completes on long paths instead of resending forever.
#[test]
fn datagram_sync_completes_on_long_paths() {
    for ms in [35u64, 60, 100] {
        let mut h = NetHarness::new(
            HarnessConfig {
                seed: 3,
                semantics: Semantics::Datagram,
                link: perfect(ms),
                ..Default::default()
            },
            |app| {
                app.add_plugin(TestProtocol).add_plugin(TestRules);
            },
        );
        let a = observer(&mut h, "alice");
        assert!(
            h.run_until(900, |h| h.client_net(a).is_connected()),
            "one-way {ms} ms: {:?}",
            h.client_net(a).state()
        );
        h.step_ticks(120);
        let c = h.client_net(a).client_id().unwrap();
        let rtt = h.server_net().stats(c).unwrap().rtt;
        let expect = Duration::from_millis(2 * ms);
        assert!(
            rtt >= expect.mul_f32(0.8) && rtt <= expect * 3,
            "one-way {ms} ms: server RTT {rtt:?}"
        );
    }
}

/// Reordered datagrams never lose an update: records are written against the acked baseline,
/// so a newer record supersedes an older one the client then skips.
#[test]
fn datagram_reordering_never_loses_updates() {
    for seed in 1..7 {
        let cond = LinkConditions {
            latency: Duration::from_millis(20),
            jitter: Duration::from_millis(12),
            reorder: 0.5,
            reorder_delay: Duration::from_millis(36),
            ..LinkConditions::perfect()
        };
        let mut h = NetHarness::new(
            HarnessConfig {
                seed,
                semantics: Semantics::Datagram,
                link: LinkProfile::symmetric(cond),
                ..Default::default()
            },
            |app| {
                app.add_plugin(TestProtocol).add_plugin(TestRules);
            },
        );
        let a = observer(&mut h, "alice");
        assert!(h.run_until(900, |h| h.client_net(a).is_connected()));
        let crates: Vec<Entity> = (0..8)
            .map(|i| {
                h.server_mut()
                    .world
                    .spawn((Replicated, Transform::from_xyz(i as f32, 0.0, 0.0), Health(1)))
            })
            .collect();
        assert!(h.run_until(600, |h| h.assert_converged(a).is_ok()));
        if h.server_net().tick().0.is_multiple_of(2) {
            h.step();
        }
        for round in 0..40u16 {
            let e = crates[usize::from(round) % crates.len()];
            // Interval k: only Health changes; interval k + 1: only Transform.
            h.server_mut().world.get::<&mut Health>(e).unwrap().0 = 1000 + round;
            h.step_ticks(2);
            h.server_mut().world.get::<&mut Transform>(e).unwrap().translation.y += 1.0;
            h.step_ticks(12);
        }
        assert!(
            h.run_until(1200, |h| h.assert_converged(a).is_ok()),
            "seed {seed}: {:?}",
            h.assert_converged(a)
        );
    }
}

// ---- datagram reordering: no ghosts -------------------------------------------------------------

/// Regression: on datagram links a spawn record delayed (or duplicated) past the despawn of a
/// short-lived entity recreated it on the client, and nothing ever removed it (the server had
/// its despawn acked). The client now remembers despawned `NetId`s.
///
/// Second regression (lifetimes past the RTO): a spawn delayed past the RTO was presumed lost,
/// which reset its "sent" mark, so when the entity then went away no despawn was sent at all —
/// and the late spawn created a ghost with no tombstone to stop it. A despawn now follows every
/// entity that was ever put on the wire.
#[test]
fn reordered_spawns_never_resurrect_despawned_entities() {
    for (seed, lifetime, reorder_ms) in [
        (0u64, 4u32, 120u64),
        (1, 4, 120),
        (2, 4, 120),
        (3, 4, 120),
        (0, 6, 120),
        (1, 6, 120),
        (2, 6, 120),
        (3, 6, 120),
        (0, 12, 250),
        (1, 12, 250),
    ] {
        let down = LinkConditions {
            latency: Duration::from_millis(20),
            jitter: Duration::from_millis(4),
            reorder: 0.3,
            reorder_delay: Duration::from_millis(reorder_ms),
            duplicate: 0.1,
            ..LinkConditions::perfect()
        };
        let mut h = with_rules(HarnessConfig {
            seed,
            semantics: Semantics::Datagram,
            link: LinkProfile {
                up: LinkConditions::lan(),
                down,
            },
            ..Default::default()
        });
        let a = observer(&mut h, "alice");
        assert!(h.run_until(900, |h| h.client_net(a).is_connected()));
        // A projectile every 3 ticks, each living `lifetime` ticks.
        let mut live: Vec<(Entity, u32)> = Vec::new();
        for t in 0..600u32 {
            if t % 3 == 0 {
                let e = h
                    .server_mut()
                    .world
                    .spawn((Replicated, Transform::from_xyz(t as f32, 0.0, 0.0), Health(1)));
                live.push((e, t + lifetime));
            }
            let (dead, keep): (Vec<_>, Vec<_>) = live.into_iter().partition(|(_, until)| *until <= t);
            live = keep;
            for (e, _) in dead {
                let _ = h.server_mut().world.despawn(e);
            }
            h.step();
        }
        for (e, _) in live.drain(..) {
            let _ = h.server_mut().world.despawn(e);
        }
        h.set_link(a, LinkProfile::symmetric(LinkConditions::lan()));
        let ok = h.run_until(1200, |h| h.assert_converged(a).is_ok());
        assert!(
            ok,
            "seed {seed}, lifetime {lifetime}, reorder {reorder_ms} ms: {:?} (client entities {})",
            h.assert_converged(a),
            h.client_net(a).net_ids().len()
        );
    }
}

// ---- lost snapshots are not rest -----------------------------------------------------------------

/// Regression: on a datagram link a lost snapshot leaves the same gap in a moving entity's
/// samples as rest does, and the interpolation gap fix held its previous value across it: with
/// 1–5 % downlink loss a remote walker stepped back (up to 0.125 m at 0.05 m/tick) dozens of
/// times a minute. Only a snapshot that arrived without the entity counts as rest now.
#[test]
fn lost_snapshots_never_step_a_moving_remote_entity_back() {
    for seed in 0..2u64 {
        let base = LinkConditions {
            latency: Duration::from_millis(40),
            jitter: Duration::from_millis(2),
            ..LinkConditions::perfect()
        };
        let mut h = with_rules(HarnessConfig {
            seed,
            semantics: Semantics::Datagram,
            link: LinkProfile::symmetric(base.clone()),
            ..Default::default()
        });
        let w = h.add_client(ClientSpec::named("walker"), |app| {
            app.add_plugin(TestProtocol);
            space3d_replication::bots::install_bot(
                app,
                space3d_replication::bots::scripted(|_t: Tick| Move { x: 1, z: 0 }),
            );
        });
        let o = observer(&mut h, "obs");
        assert!(h.run_until(1200, |h| h.client_net(w).is_connected()
            && h.client_net(o).is_connected()));
        h.step_ticks(300);
        h.set_link(
            o,
            LinkProfile {
                up: base.clone(),
                down: LinkConditions {
                    loss: 0.03,
                    ..base.clone()
                },
            },
        );
        h.step_ticks(60);
        let sp = pawn(h.server(), h.player(w)).unwrap();
        let (mut last, mut back, mut worst): (Option<f32>, usize, f32) = (None, 0, 0.0);
        for _ in 0..1200 {
            h.step();
            let Some(e) = h.client_entity(o, sp) else { continue };
            let x = h.client(o).world.get::<&Transform>(e).unwrap().translation.x;
            if let Some(p) = last
                && x < p - 1e-4
            {
                back += 1;
                worst = worst.max(p - x);
            }
            last = Some(x);
        }
        assert_eq!(
            back, 0,
            "seed {seed}: the walker stepped back {back} times (up to {worst:.3} m)"
        );
    }
}
