use super::*;

// ---- 3. byte budget -------------------------------------------------------------------------

/// Owned (not controlled) entities compete for the budget: a client owning hundreds of movers
/// stays near its budget and still receives everything else.
#[test]
fn owned_entities_share_the_budget() {
    const CAP: u32 = 12 * 1024;
    let mut config = HarnessConfig::default();
    config.server.client_bandwidth = CAP;
    let mut h = NetHarness::new(config, |app| {
        app.add_plugin(TestProtocol).add_plugin(TestRules);
        app.add_system(Stage::FixedUpdate, move_movers);
    });
    let a = observer(&mut h, "alice");
    assert!(h.run_until(900, |h| h.client_net(a).is_connected()));
    let player = h.player(a);
    for i in 0..400 {
        h.server_mut().world.spawn((
            Replicated,
            Mover,
            Owner(player),
            Transform::from_xyz(0.0, 0.0, i as f32),
        ));
    }
    let others: Vec<Entity> = (0..20)
        .map(|i| {
            h.server_mut()
                .world
                .spawn((Replicated, Mover, Transform::from_xyz(0.0, 1.0, i as f32)))
        })
        .collect();
    h.step_ticks(300);
    let bytes0 = h.client_net(a).stats().bytes_in;
    h.step_ticks(300);
    let rate = (h.client_net(a).stats().bytes_in - bytes0) as f64 / 5.0;
    assert!(rate <= f64::from(CAP) * 1.1, "{rate:.0} B/s for a {CAP} B/s budget");
    let known = others.iter().filter(|e| h.client_entity(a, **e).is_some()).count();
    assert_eq!(known, others.len(), "non-owned entities starved");
}

fn big_entity_delivered_after(name_len: usize, keep_pawn: bool) -> Option<u64> {
    let mut config = HarnessConfig {
        seed: 5,
        link: perfect(20),
        ..Default::default()
    };
    config.server.client_bandwidth = 12 * 1024;
    let mut h = with_rules(config);
    let a = observer(&mut h, "alice");
    assert!(h.run_until(900, |h| h.client_net(a).is_connected()));
    h.step_ticks(60);
    if !keep_pawn {
        let p = pawn(h.server(), h.player(a)).unwrap();
        h.server_mut().world.despawn(p).unwrap();
        h.step_ticks(30);
    }
    let big = h.server_mut().world.spawn((
        Replicated,
        Transform::from_xyz(1.0, 0.0, 1.0),
        Name("x".repeat(name_len)),
    ));
    (0..1200u64).find(|_| {
        h.step();
        h.client_entity(a, big).is_some()
    })
}

/// An entity larger than the per-snapshot budget (or the whole burst) is still delivered,
/// also while the client's own pawn is written every snapshot.
#[test]
fn entities_larger_than_the_budget_are_delivered() {
    for (len, keep_pawn) in [(800usize, true), (1000, true), (4000, true), (4000, false)] {
        let t = big_entity_delivered_after(len, keep_pawn);
        assert!(
            t.is_some_and(|t| t < 120),
            "{len} B entity (pawn: {keep_pawn}) delivered after {t:?} ticks"
        );
    }
}

/// An entity larger than the burst that exists at join time does not block the initial sync.
#[test]
fn big_entity_does_not_block_the_initial_sync() {
    let mut config = HarnessConfig::default();
    config.server.client_bandwidth = 12 * 1024;
    let mut h = NetHarness::new(config, |app| {
        app.add_plugin(TestProtocol).add_plugin(TestRules);
        app.world
            .spawn((Replicated, Transform::from_xyz(1.0, 0.0, 1.0), Name("x".repeat(4000))));
    });
    let a = observer(&mut h, "alice");
    assert!(
        h.run_until(600, |h| h.client_net(a).is_connected()),
        "state {:?}",
        h.client_net(a).state()
    );
    let slot = h.server_net().clients()[0].state;
    assert_eq!(slot, SlotState::Connected);
}

/// NPCs the budget updates only every few snapshots keep moving smoothly on the client (the
/// `DEFERRED` bit suppresses the rest → move hold, and the entity is drawn further back)
/// instead of freezing and jumping.
#[test]
fn budget_deferred_movers_move_smoothly() {
    const V: f32 = 0.05;
    let mut config = HarnessConfig {
        seed: 9,
        link: perfect(20),
        ..Default::default()
    };
    config.server.client_bandwidth = 12 * 1024;
    let mut h = NetHarness::new(config, |app| {
        app.add_plugin(TestProtocol).add_plugin(TestRules);
        for i in 0..300 {
            app.world
                .spawn((Replicated, Mover, Transform::from_xyz(0.0, 0.0, i as f32)));
        }
        app.add_system(Stage::FixedUpdate, move_movers);
    });
    let a = observer(&mut h, "alice");
    assert!(h.run_until(900, |h| h.client_net(a).is_connected()));
    h.step_ticks(300);
    let movers: Vec<Entity> = h
        .server()
        .world
        .query::<(Entity, &Mover)>()
        .iter()
        .map(|(e, _)| e)
        .take(10)
        .collect();
    let mut last: Vec<Option<f32>> = vec![None; movers.len()];
    let (mut frames, mut frozen, mut max_step) = (0u32, 0u32, 0f32);
    for _ in 0..600 {
        h.step();
        for (i, &se) in movers.iter().enumerate() {
            let Some(ce) = h.client_entity(a, se) else { continue };
            let x = h.client(a).world.get::<&Transform>(ce).unwrap().translation.x;
            if let Some(prev) = last[i] {
                frames += 1;
                let dx = (x - prev).abs();
                if dx < V * 0.1 {
                    frozen += 1;
                }
                max_step = max_step.max(dx);
            }
            last[i] = Some(x);
        }
    }
    assert!(frames > 5_000, "movers not replicated ({frames} frames)");
    let frozen_pct = f64::from(frozen) * 100.0 / f64::from(frames);
    assert!(frozen_pct < 10.0, "{frozen}/{frames} frames frozen ({frozen_pct:.0}%)");
    assert!(
        max_step < V * 4.0,
        "max per-frame step {max_step:.3} m (speed {V} m/tick)"
    );
}

// ---- 5. oversized records -------------------------------------------------------------------

/// A single entity record larger than 16 KiB goes out alone (the downstream cap is 1 MiB), and
/// the client receives it.
#[test]
fn entity_larger_than_a_stream_packet_is_delivered() {
    let mut h = with_rules(HarnessConfig::default());
    let a = observer(&mut h, "alice");
    assert!(h.run_until(900, |h| h.client_net(a).is_connected()));
    let player = h.player(a);
    let big = h
        .server_mut()
        .world
        .spawn((Replicated, Owner(player), Name("x".repeat(20_000))));
    assert!(
        h.run_until(600, |h| h.client_entity(a, big).is_some()),
        "never delivered"
    );
    assert!(h.assert_converged(a).is_ok(), "{:?}", h.assert_converged(a));
    assert_eq!(h.server_net().room_stats().oversize_dropped, 0);
}

// ---- byte budget: a large controlled set ----------------------------------------------------------

/// Run the "RTS" scenario: `units` controlled entities (moving with the player's input), a
/// budget of `budget` B/s, then a second player joins. Returns (ticks until the rts player
/// sees bob's pawn, rts downstream B/s over 20 s).
fn controlled_units_run(units: usize, budget: u32, moving: bool) -> (Option<u64>, f64) {
    let mut config = HarnessConfig {
        seed: 3,
        link: perfect(20),
        ..Default::default()
    };
    config.client.max_down_bytes_per_sec = budget;
    config.server.client_bandwidth = budget;
    let mut h = with_rules(config);
    let a = h.add_client(ClientSpec::named("rts"), move |app| {
        app.add_plugin(TestProtocol);
        space3d_replication::bots::install_bot(
            app,
            space3d_replication::bots::scripted(move |t: Tick| Move {
                x: if !moving {
                    0
                } else if (t.0 / 60).is_multiple_of(2) {
                    1
                } else {
                    -1
                },
                z: 0,
            }),
        );
    });
    assert!(h.run_until(900, |h| h.client_net(a).is_connected()));
    let player = h.player(a);
    for i in 0..units {
        h.server_mut().world.spawn((
            Replicated,
            Simulated,
            ControlledBy(player),
            Transform::from_xyz(i as f32, 0.0, 5.0),
        ));
    }
    h.step_ticks(120);
    let bob = observer(&mut h, "bob");
    let bytes0 = h.client_net(a).stats().bytes_in;
    let mut seen_after = None;
    for t in 0..1200u64 {
        h.step();
        if seen_after.is_none()
            && let Some(p) = pawn(h.server(), h.player(bob))
            && h.client_entity(a, p).is_some()
        {
            seen_after = Some(t);
        }
    }
    let rate = (h.client_net(a).stats().bytes_in - bytes0) as f64 / 20.0;
    (seen_after, rate)
}

/// Regression: controlled entities (and other always-sent bytes) were charged to the budget
/// with no floor, so once they exceeded the refill nothing else was ever sent — another
/// player's spawn included — and the client's rate was exceeded without limit.
#[test]
fn a_large_controlled_set_never_starves_other_entities() {
    for (units, budget, moving) in [
        (115usize, 48 * 1024u32, true),
        (130, 48 * 1024, true),
        (20, 4096, true),
        (40, 8192, false),
    ] {
        let (seen, rate) = controlled_units_run(units, budget, moving);
        let seen =
            seen.unwrap_or_else(|| panic!("{units} units at {budget} B/s: bob's pawn never reached the rts player"));
        assert!(
            seen < 120,
            "{units} units at {budget} B/s: bob's pawn took {seen} ticks"
        );
        if !moving {
            // Idle controlled units: re-confirmations thin out, the budget holds.
            assert!(
                rate < f64::from(budget) * 1.3,
                "{units} idle units: {rate:.0} B/s for a {budget} B/s budget"
            );
        }
        eprintln!("{units} units, budget {budget}: bob seen after {seen} ticks, {rate:.0} B/s");
    }
}
