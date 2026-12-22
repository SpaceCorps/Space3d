use super::*;

/// A rollback longer than `max_rollback_ticks` snaps to the server state instead of replaying,
/// and prediction recovers (one follow-up replay) once the link is healthy again.
#[test]
fn rollback_beyond_max_snaps_then_recovers() {
    let mut config = HarnessConfig {
        seed: 31,
        link: link(20),
        ..Default::default()
    };
    config.client.prediction.max_rollback_ticks = 8;
    let mut h = with_rules(config);
    let a = walker(&mut h, "alice", |_| Move { x: 1, z: 0 });
    connect(&mut h, a);
    h.step_ticks(90);
    let mut reader = EventReader::default();
    let _ = read::<Mispredicted>(h.client(a), &mut reader);
    // Downstream stalls for ~400 ms while the server applies an impulse.
    h.set_link(
        a,
        LinkProfile {
            down: LinkConditions {
                latency: Duration::from_millis(400),
                ..LinkConditions::perfect()
            },
            ..link(20)
        },
    );
    let pawn_e = pawn(h.server(), h.player(a)).unwrap();
    h.server_mut()
        .world
        .get::<&mut Transform>(pawn_e)
        .unwrap()
        .translation
        .z += 5.0;
    let mut events = Vec::new();
    for _ in 0..15 {
        h.step();
        events.extend(read::<Mispredicted>(h.client(a), &mut reader));
    }
    h.set_link(a, link(20));
    // The stall inflated the RTT variance, so the pacer's target lead exceeds
    // `max_rollback_ticks` for a while: every correction snaps until the lead shrinks back.
    for _ in 0..300 {
        h.step();
        events.extend(read::<Mispredicted>(h.client(a), &mut reader));
    }
    assert!(
        events.iter().any(|m| m.replayed == 0),
        "expected a snap, got {events:?}"
    );
    assert!(h.client_net(a).is_connected());
    // Healthy again: no further mispredictions, and the client matches the server.
    let mut late = 0;
    for _ in 0..120 {
        h.step();
        late += read::<Mispredicted>(h.client(a), &mut reader).len();
    }
    assert_eq!(late, 0, "prediction did not recover");
    let ce = controlled(h.client(a)).unwrap();
    let cz = h.client(a).world.get::<&Transform>(ce).unwrap().translation.z;
    assert!((cz - 5.0).abs() < 0.01, "client z {cz}");
    converged(&mut h, a, 60);
}

/// Replay correctness: with changing inputs and a server-side impulse, every tick the client
/// predicts after the correction equals the server's authoritative state for that tick
/// (bit-for-bit after quantization), and so does every tick before the impulse.
#[test]
fn replayed_prediction_matches_the_server_timeline_exactly() {
    let mut config = HarnessConfig {
        seed: 43,
        link: link(40),
        ..Default::default()
    };
    // No visual smoothing: the rendered transform is the simulated one.
    config.client.prediction.smoothing_half_life = Duration::ZERO;
    let mut h = with_rules(config);
    let a = walker(&mut h, "alice", |t| Move {
        x: [1, 1, 0, -1, -1, 0, 1][(t.0 / 7 % 7) as usize],
        z: [0, 1, 1, 0, -1, -1][(t.0 / 11 % 6) as usize],
    });
    connect(&mut h, a);
    h.step_ticks(60);
    let server_pawn = pawn(h.server(), h.player(a)).unwrap();
    let mut client_pos = std::collections::BTreeMap::new();
    let mut server_pos = std::collections::BTreeMap::new();
    let mut mis_r = EventReader::default();
    let _ = read::<Mispredicted>(h.client(a), &mut mis_r);
    let mut impulse_tick = None;
    let mut corrected_after = None;
    for i in 0..240 {
        if i == 60 {
            h.server_mut()
                .world
                .get::<&mut Transform>(server_pawn)
                .unwrap()
                .translation
                .z += 3.0;
            impulse_tick = Some(h.server_net().tick().0 + 1);
        }
        h.step();
        let events = read::<Mispredicted>(h.client(a), &mut mis_r);
        let predicted = h.client_net(a).predicted_tick().unwrap().0 - 1;
        if !events.is_empty() {
            assert!(events.iter().all(|m| m.replayed > 0), "{events:?}");
            corrected_after = Some(predicted);
        }
        let ce = controlled(h.client(a)).unwrap();
        client_pos.insert(predicted, h.client(a).world.get::<&Transform>(ce).unwrap().translation);
        server_pos.insert(
            h.server_net().tick().0,
            h.server().world.get::<&Transform>(server_pawn).unwrap().translation,
        );
    }
    let (impulse, corrected) = (impulse_tick.unwrap(), corrected_after.expect("no rollback"));
    let mut compared = 0;
    for (t, c) in &client_pos {
        let Some(s) = server_pos.get(t) else { continue };
        if *t < impulse || *t > corrected {
            assert!((*c - *s).abs().max_element() < 1e-6, "tick {t}: client {c} server {s}");
            compared += 1;
        }
    }
    assert!(compared > 150, "compared {compared} ticks");
}

/// A 500 ms client hitch: the client falls behind the server, resyncs its predicted tick and
/// is back to exact prediction within a second.
#[test]
fn client_stall_resyncs_and_recovers() {
    let mut h = with_rules(HarnessConfig {
        seed: 41,
        link: link(30),
        ..Default::default()
    });
    let a = walker(&mut h, "alice", |t| Move {
        x: if (t.0 / 50).is_multiple_of(2) { 1 } else { -1 },
        z: 1,
    });
    connect(&mut h, a);
    h.step_ticks(120);
    let missing0 = h.server_net().room_stats().inputs_missing;
    let mut mis_r = EventReader::default();
    let _ = read::<Mispredicted>(h.client(a), &mut mis_r);
    h.stall(a, Duration::from_millis(500));
    let mut during = Vec::new();
    for _ in 0..90 {
        h.step();
        during.extend(read::<Mispredicted>(h.client(a), &mut mis_r));
    }
    assert!(h.client_net(a).is_connected());
    assert!(
        h.server_net().room_stats().inputs_missing > missing0,
        "the server should have run short of inputs during the stall"
    );
    let mut after = 0;
    for _ in 0..120 {
        h.step();
        after += read::<Mispredicted>(h.client(a), &mut mis_r).len();
    }
    assert_eq!(after, 0, "still mispredicting after the stall (during: {during:?})");
    let lead = i64::from(h.client_net(a).predicted_tick().unwrap().0) - i64::from(h.server_net().tick().0);
    assert!((2..=12).contains(&lead), "prediction lead {lead}");
    converged(&mut h, a, 60);
}

/// Snapshots queued behind a downstream stall arrive together, all disagreeing with the
/// prediction (the server moved the pawn during the stall). The client keeps only the newest
/// confirmation, so it replays from that tick exactly once: no snap, no second correction, and
/// every tick it predicts afterwards equals the server's.
#[test]
fn snapshot_burst_after_a_stall_replays_from_the_newest_confirmation() {
    let mut config = HarnessConfig {
        seed: 47,
        link: link(30),
        ..Default::default()
    };
    config.client.prediction.smoothing_half_life = Duration::ZERO;
    let mut h = with_rules(config);
    let a = walker(&mut h, "alice", |t| Move {
        x: [1, 0, -1, 0][(t.0 / 20 % 4) as usize],
        z: 1,
    });
    connect(&mut h, a);
    h.step_ticks(120);
    let server_pawn = pawn(h.server(), h.player(a)).unwrap();
    let mut mis_r = EventReader::default();
    let _ = read::<Mispredicted>(h.client(a), &mut mis_r);
    // ~20 ticks of snapshots pile up behind a 330 ms downstream stall.
    h.set_link(
        a,
        LinkProfile {
            down: LinkConditions {
                latency: Duration::from_millis(330),
                ..LinkConditions::perfect()
            },
            ..link(30)
        },
    );
    let mut client_pos = std::collections::BTreeMap::new();
    let mut server_pos = std::collections::BTreeMap::new();
    let mut record = |h: &NetHarness| {
        let predicted = h.client_net(a).predicted_tick().unwrap().0 - 1;
        let ce = controlled(h.client(a)).unwrap();
        client_pos.insert(predicted, h.client(a).world.get::<&Transform>(ce).unwrap().translation);
        server_pos.insert(
            h.server_net().tick().0,
            h.server().world.get::<&Transform>(server_pawn).unwrap().translation,
        );
    };
    for i in 0..3 {
        if i == 1 {
            h.server_mut()
                .world
                .get::<&mut Transform>(server_pawn)
                .unwrap()
                .translation
                .x += 2.0;
        }
        h.step();
        record(&h);
    }
    h.set_link(a, link(30));
    let mut events = Vec::new();
    let mut first_fix = None;
    for _ in 0..180 {
        h.step();
        let got = read::<Mispredicted>(h.client(a), &mut mis_r);
        if !got.is_empty() && first_fix.is_none() {
            first_fix = Some(h.client_net(a).predicted_tick().unwrap().0 - 1);
        }
        events.extend(got);
        record(&h);
    }
    assert!(!events.is_empty(), "the teleport was corrected");
    assert!(events.iter().all(|m| m.replayed > 0), "no snap: {events:?}");
    assert_eq!(
        events.len(),
        1,
        "one correction from the newest confirmation: {events:?}"
    );
    let fixed = first_fix.unwrap();
    let mut compared = 0;
    for (t, c) in client_pos.range(fixed..) {
        let Some(s) = server_pos.get(t) else { continue };
        assert!((*c - *s).abs().max_element() < 1e-6, "tick {t}: client {c} server {s}");
        compared += 1;
    }
    assert!(compared > 100, "compared {compared} ticks");
}
