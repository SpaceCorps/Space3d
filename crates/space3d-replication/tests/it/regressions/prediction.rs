use super::*;

// ---- prediction: a hitch behind held snapshots ------------------------------------------------

/// Regression: after a frame hitch on a low-latency link, the client's next predicted tick was
/// behind snapshots it already held; the snap wrote the confirmed state (which includes those
/// ticks) and then simulated them again, so the pawn ran ahead of the server by the overlap.
/// With a constant input every prediction (even of a repeated input) is exact: the raw
/// predicted position at tick T must equal the server's at T.
#[test]
fn a_hitch_behind_held_snapshots_never_applies_inputs_twice() {
    for (latency_ms, hitch_ms) in [(1u64, 150u64), (1, 300), (5, 200), (20, 300)] {
        let mut h = with_rules(HarnessConfig {
            seed: 11,
            semantics: Semantics::Stream,
            link: perfect(latency_ms),
            ..Default::default()
        });
        let w = h.add_client(ClientSpec::named("walker"), |app| {
            app.add_plugin(TestProtocol);
            space3d_replication::bots::install_bot(
                app,
                space3d_replication::bots::scripted(|_t: Tick| Move { x: 1, z: 0 }),
            );
        });
        assert!(h.run_until(900, |h| h.client_net(w).is_connected()
            && controlled(h.client(w)).is_some()));
        h.step_ticks(300);
        let sp = pawn(h.server(), h.player(w)).unwrap();
        let mut server_x = std::collections::HashMap::new();
        let mut observed = Vec::new();
        for t in 0..240u32 {
            if t == 60 {
                h.stall(w, Duration::from_millis(hitch_ms));
            }
            h.step();
            let st = h.server_net().tick().0;
            server_x.insert(st, h.server().world.get::<&Transform>(sp).unwrap().translation.x);
            let Some(next) = h.client_net(w).predicted_tick() else {
                continue;
            };
            let ce = controlled(h.client(w)).unwrap();
            let x = h.client(w).world.get::<&Transform>(ce).unwrap().translation.x;
            let correction = h
                .client(w)
                .world
                .get::<&space3d_replication::client::prediction::PredictionError>(ce)
                .map_or(0.0, |p| p.translation.x);
            observed.push((next.0.saturating_sub(1), x - correction));
        }
        h.step_ticks(60);
        let mut compared = 0;
        let mut worst = (0.0f32, 0u32);
        for (tick, raw) in observed {
            if let Some(sx) = server_x.get(&tick) {
                compared += 1;
                let err = (raw - sx).abs();
                if err > worst.0 {
                    worst = (err, tick);
                }
            }
        }
        assert!(compared > 150, "{compared}");
        assert!(
            worst.0 < 1e-3,
            "latency {latency_ms} ms, hitch {hitch_ms} ms: client ran {:.3} m off the server at tick {}",
            worst.0,
            worst.1
        );
    }
}

// ---- late inputs are counted -------------------------------------------------------------------

/// Regression: `inputs_late` / `NetStats::input_late` stayed 0 even when many inputs arrived
/// after their tick (every simulated tick counted as "consumed"). On a lossy stream (TCP
/// head-of-line stalls) inputs go missing and then arrive late; both are counted now.
#[test]
fn late_inputs_are_counted() {
    let mut h = with_rules(HarnessConfig {
        seed: 5,
        semantics: Semantics::Stream,
        link: LinkProfile::symmetric(LinkConditions {
            latency: Duration::from_millis(50),
            jitter: Duration::from_millis(30),
            loss: 0.15,
            ..LinkConditions::perfect()
        }),
        ..Default::default()
    });
    let w = h.add_client(ClientSpec::named("walker"), |app| {
        app.add_plugin(TestProtocol);
        space3d_replication::bots::install_bot(
            app,
            space3d_replication::bots::scripted(|t: Tick| Move {
                x: if (t.0 / 30).is_multiple_of(2) { 1 } else { -1 },
                z: 0,
            }),
        );
    });
    assert!(h.run_until(1800, |h| h.client_net(w).is_connected()));
    h.step_ticks(1200);
    let room = h.server_net().room_stats();
    assert!(room.inputs_missing > 0, "the lossy stream stalls inputs");
    assert!(room.inputs_late > 0, "late inputs counted: {room:?}");
    assert!(room.inputs_late <= room.inputs_missing, "{room:?}");
    let slot = h.server_net().stats(h.client_net(w).client_id().unwrap()).unwrap();
    assert_eq!(slot.input_late, room.inputs_late);
}

/// Regression: a resync (the clock-based hard resync after a long hitch, or the pacer's
/// `Resync`) moved the predicted tick but left the world at the old timeline's state whenever
/// the prediction for the newest confirmed tick was right: a forward jump skipped ticks (the
/// pawn fell behind) and a backward one simulated ticks a second time (inputs applied twice).
/// The backward jumps came from the hitch's fixed-step backlog running on top of the jump.
/// With a constant input every simulated tick — fresh or replayed — must equal the server's
/// state at that tick, and the predicted tick never moves backwards after the hitch.
#[test]
fn a_hitch_resync_rebuilds_the_timeline_without_skipping_or_repeating_ticks() {
    for latency_ms in [60u64, 100, 150] {
        for hitch_ms in [200u64, 400] {
            for fps in [60u32, 144] {
                for seed in 1..=3u64 {
                    let mut h = with_rules(HarnessConfig {
                        seed,
                        semantics: Semantics::Stream,
                        link: LinkProfile::symmetric(LinkConditions {
                            latency: Duration::from_millis(latency_ms),
                            jitter: Duration::from_millis(latency_ms / 5),
                            ..LinkConditions::perfect()
                        }),
                        ..Default::default()
                    });
                    let sims: Arc<Mutex<Vec<(u32, bool, f32)>>> = Default::default();
                    let record = sims.clone();
                    let w = h.add_client(
                        ClientSpec::named("walker").with_frame_dt(Duration::from_secs_f64(1.0 / f64::from(fps))),
                        |app| {
                            app.add_plugin(TestProtocol);
                            app.add_sim_system("test::record", move |ctx| {
                                let time = *ctx.resources.expect::<SimTime>();
                                for (t, _) in ctx.world.query_mut::<(&Transform, &space3d_replication::Controlled)>() {
                                    record
                                        .lock()
                                        .unwrap()
                                        .push((time.tick.0, time.resimulating, t.translation.x));
                                }
                            });
                            space3d_replication::bots::install_bot(
                                app,
                                space3d_replication::bots::scripted(|_t: Tick| Move { x: 1, z: 0 }),
                            );
                        },
                    );
                    assert!(h.run_until(900, |h| h.client_net(w).is_connected()
                        && controlled(h.client(w)).is_some()));
                    h.step_ticks(300);
                    sims.lock().unwrap().clear();
                    let sp = pawn(h.server(), h.player(w)).unwrap();
                    let mut server_x = std::collections::HashMap::new();
                    let mut previous = None;
                    for t in 0..240u32 {
                        if t == 60 {
                            h.stall(w, Duration::from_millis(hitch_ms));
                        }
                        h.step();
                        let st = h.server_net().tick().0;
                        server_x.insert(st, h.server().world.get::<&Transform>(sp).unwrap().translation.x);
                        let next = h.client_net(w).predicted_tick().unwrap();
                        assert!(
                            previous.is_none_or(|p| next >= p),
                            "latency {latency_ms} ms, hitch {hitch_ms} ms, {fps} fps, seed {seed}: \
                             predicted tick went back from {previous:?} to {next:?} (t = {t})"
                        );
                        previous = Some(next);
                    }
                    let sims = sims.lock().unwrap();
                    let mut compared = 0;
                    for &(tick, resimulating, x) in sims.iter() {
                        let Some(sx) = server_x.get(&tick) else { continue };
                        compared += 1;
                        assert!(
                            (x - sx).abs() < 1e-3,
                            "latency {latency_ms} ms, hitch {hitch_ms} ms, {fps} fps, seed {seed}: tick {tick} \
                             (resimulating: {resimulating}) predicted x = {x:.3}, server {sx:.3}"
                        );
                    }
                    assert!(compared > 150, "{compared}");
                }
            }
        }
    }
}
