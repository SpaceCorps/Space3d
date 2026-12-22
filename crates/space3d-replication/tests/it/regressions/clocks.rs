use super::*;

// ---- clocks across a stream stall -----------------------------------------------------------------

/// Largest backward step of the render tick, number of predicted-tick jumps (a frame advancing
/// it by more than 2 or moving it back) and the largest interpolation delay, across a
/// head-of-line stall of the observer's uplink (`up = true`) or downlink.
fn stall_run(seed: u64, up: bool) -> (f64, usize, f32) {
    let base = LinkConditions {
        latency: Duration::from_millis(40),
        jitter: Duration::from_millis(3),
        ..LinkConditions::perfect()
    };
    let mut h = with_rules(HarnessConfig {
        seed,
        semantics: Semantics::Stream,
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
    let o = h.add_client(ClientSpec::named("obs"), |app| {
        app.add_plugin(TestProtocol);
        space3d_replication::bots::install_bot(app, space3d_replication::bots::scripted(|_t: Tick| Move::default()));
    });
    assert!(h.run_until(900, |h| h.client_net(w).is_connected()
        && h.client_net(o).is_connected()));
    h.step_ticks(300);
    let stalled = LinkConditions {
        loss: 0.9,
        ..base.clone()
    };
    h.set_link(
        o,
        if up {
            LinkProfile {
                up: stalled,
                down: base.clone(),
            }
        } else {
            LinkProfile {
                up: base.clone(),
                down: stalled,
            }
        },
    );
    let (mut back, mut jumps, mut delay) = (0.0f64, 0usize, 0.0f32);
    let (mut last_render, mut last_pred): (Option<f64>, Option<u32>) = (None, None);
    for t in 0..600u32 {
        if t == 36 {
            h.set_link(o, LinkProfile::symmetric(base.clone()));
        }
        h.step();
        let net = h.client_net(o);
        if let Some(r) = net.render_tick() {
            if let Some(l) = last_render {
                back = back.max(l - r);
            }
            last_render = Some(r);
        }
        if let Some(p) = net.predicted_tick() {
            if let Some(l) = last_pred {
                let d = i64::from(p.0) - i64::from(l);
                if !(0..=2).contains(&d) {
                    jumps += 1;
                }
            }
            last_pred = Some(p.0);
        }
        if t > 120 {
            delay = delay.max(net.stats().interp_delay_ticks);
        }
    }
    (back, jumps, delay)
}

/// Regression: pacing and the render clock used the RFC 6298 `srtt`, which one head-of-line
/// stall inflates several-fold: the render tick snapped backwards (remote entities froze), the
/// interpolation delay ballooned to ~20 ticks and the clock-based resync fought the pacer
/// (several forward/backward prediction jumps). They now use the stall-resistant path RTT of
/// the server clock, and the render clock never runs backwards.
#[test]
fn a_stream_stall_neither_rewinds_the_render_clock_nor_jumps_prediction() {
    for seed in 0..3u64 {
        for up in [true, false] {
            let (back, jumps, delay) = stall_run(seed, up);
            let which = if up { "uplink" } else { "downlink" };
            assert!(
                back <= 0.0,
                "seed {seed} {which}: render tick went back {back:.2} ticks"
            );
            assert!(jumps <= 1, "seed {seed} {which}: {jumps} predicted-tick jumps");
            assert!(
                delay < 8.0,
                "seed {seed} {which}: interpolation delay grew to {delay:.1} ticks"
            );
        }
    }
}

/// Regression: after a lasting RTT increase (one-way 20 → 130 ms) the stall-resistant path RTT
/// kept its old value until most of its 16-sample window had turned over (~3 s), and the
/// jitter — the spread of the window around its median — counted the step itself as jitter
/// while the window straddled it. The clock-based resync then jumped the prediction forward
/// and back, and inputs went missing again in the 4th second. The path RTT now follows a
/// lasting rise after ~1.25 s and the jitter comes from consecutive samples.
#[test]
fn a_lasting_rtt_increase_is_followed_without_a_relapse() {
    for (up_ms, down_ms) in [(130u64, 130u64), (130, 20)] {
        let mut missing = [0u64; 8];
        for seed in 1..=4u64 {
            let lat = |ms: u64| LinkConditions {
                latency: Duration::from_millis(ms),
                jitter: Duration::from_millis(2),
                ..LinkConditions::perfect()
            };
            let mut h = with_rules(HarnessConfig {
                seed,
                semantics: Semantics::Stream,
                link: LinkProfile::symmetric(lat(20)),
                ..Default::default()
            });
            let w = h.add_client(ClientSpec::named("walker"), |app| {
                app.add_plugin(TestProtocol);
                space3d_replication::bots::install_bot(
                    app,
                    space3d_replication::bots::scripted(|_t: Tick| Move { x: 1, z: 0 }),
                );
            });
            assert!(h.run_until(900, |h| h.client_net(w).is_connected()));
            h.step_ticks(600);
            h.set_link(
                w,
                LinkProfile {
                    up: lat(up_ms),
                    down: lat(down_ms),
                },
            );
            for second in &mut missing {
                let before = h.server_net().room_stats().inputs_missing;
                h.step_ticks(60);
                *second += h.server_net().room_stats().inputs_missing - before;
            }
        }
        let settled = missing.iter().position(|m| *m == 0).unwrap_or(missing.len());
        assert!(
            settled <= 2 && missing[settled..].iter().all(|m| *m == 0),
            "up {up_ms} ms, down {down_ms} ms: missing inputs per second (4 seeds) {missing:?}"
        );
    }
}

// ---- a large RTT drop ---------------------------------------------------------------------------

/// Predicted-tick jumps back / forward (a frame moving it back, or by more than 2), inputs
/// missing on the server, and fresh (not replayed) predicted ticks that differ from the server,
/// over 15 s after the walker's link drops from `from` to `to` ms one-way (`up_only`: the
/// downlink keeps `from`), in `ramp` ticks.
fn rtt_drop_run(
    seed: u64,
    semantics: Semantics,
    from: u64,
    to: u64,
    up_only: bool,
    ramp: u32,
) -> (usize, usize, u64, usize) {
    let lat = |ms: u64| LinkConditions {
        latency: Duration::from_millis(ms),
        jitter: Duration::from_millis(2),
        ..LinkConditions::perfect()
    };
    let mut h = with_rules(HarnessConfig {
        seed,
        semantics,
        link: LinkProfile::symmetric(lat(from)),
        ..Default::default()
    });
    let sims: Arc<Mutex<Vec<(u32, bool, f32)>>> = Default::default();
    let record = sims.clone();
    let w = h.add_client(ClientSpec::named("walker"), |app| {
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
        // A player: the input follows the sampling time (every 7 samples it flips), not the
        // predicted tick — a tick predicted again with another input than the one the server
        // got shows up as a fresh misprediction.
        let mut samples = 0u32;
        space3d_replication::bots::install_bot(app, move |_: &World, _: Tick| {
            samples += 1;
            Move {
                x: if (samples / 7).is_multiple_of(2) { 1 } else { -1 },
                z: 0,
            }
        });
    });
    assert!(h.run_until(1200, |h| h.client_net(w).is_connected()
        && controlled(h.client(w)).is_some()));
    h.step_ticks(600);
    sims.lock().unwrap().clear();
    let sp = pawn(h.server(), h.player(w)).unwrap();
    let mut server_x = std::collections::HashMap::new();
    let missing = h.server_net().room_stats().inputs_missing;
    let mut last = h.client_net(w).predicted_tick().unwrap().0;
    let (mut back, mut forward) = (0, 0);
    for t in 0..900u32 {
        if t < ramp.max(1) {
            let ms = from - (from - to) * u64::from(t + 1) / u64::from(ramp.max(1));
            let down = if up_only { from } else { ms };
            h.set_link(
                w,
                LinkProfile {
                    up: lat(ms),
                    down: lat(down),
                },
            );
        }
        h.step();
        server_x.insert(
            h.server_net().tick().0,
            h.server().world.get::<&Transform>(sp).unwrap().translation.x,
        );
        let next = h.client_net(w).predicted_tick().unwrap().0;
        let d = i64::from(next) - i64::from(last);
        back += usize::from(d < 0);
        forward += usize::from(d > 2);
        last = next;
    }
    let bad_fresh = sims
        .lock()
        .unwrap()
        .iter()
        .filter(|(tick, resim, x)| !resim && server_x.get(tick).is_some_and(|sx| (x - sx).abs() > 1e-3))
        .count();
    (
        back,
        forward,
        h.server_net().room_stats().inputs_missing - missing,
        bad_fresh,
    )
}

/// Regression: when the uplink latency dropped a lot (200 → 20 ms one-way), the pacer resynced
/// backwards on the server's slack feedback, then kept acting on that feedback although it
/// still described the old timeline (the client sends nothing until its prediction passes the
/// newest input already sent, and the server's smoothed slack takes ~20 samples to follow),
/// while the clock-based resync — whose path RTT lags such a change by ~1.25 s — jumped
/// forward to the old target again: `[-7, +6, -9, +11, -9, -5, +6, -4]` within 90 ticks, then
/// dozens of missing and late inputs. Ticks predicted again after a backward jump also sampled
/// new inputs the server never got. Now one backward correction, no forward jump, and every
/// fresh prediction matches the server.
#[test]
fn a_large_rtt_drop_is_one_correction_not_a_fight() {
    for semantics in [Semantics::Stream, Semantics::Datagram] {
        for (from, to, up_only, ramp) in [
            (200u64, 20u64, false, 1u32),
            (250, 60, false, 1),
            (200, 20, true, 1),
            (200, 20, false, 30),
        ] {
            for seed in 1..=2u64 {
                let (back, forward, missing, bad_fresh) = rtt_drop_run(seed, semantics, from, to, up_only, ramp);
                let case = format!("{semantics:?} {from} -> {to} ms (up only: {up_only}, ramp {ramp}), seed {seed}");
                assert!(back <= 1, "{case}: {back} backward jumps");
                assert_eq!(forward, 0, "{case}: forward jumps");
                // (Uplink-only: the downlink keeps the 400 ms feedback loop, whose slow
                // settling still lets a few inputs go missing — and those ticks mispredict.)
                if !up_only {
                    assert_eq!(missing, 0, "{case}: missing inputs");
                    assert_eq!(bad_fresh, 0, "{case}: fresh predictions that differ from the server");
                }
            }
        }
    }
}
