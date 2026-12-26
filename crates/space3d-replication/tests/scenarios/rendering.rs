use super::*;

/// Interpolation timing: at every client frame (144 Hz, phase-shifted against the 60 Hz server,
/// 30 Hz snapshots), a remote pawn moving at constant speed is drawn exactly where the server
/// had it at the client's render tick; the render tick advances smoothly and never backwards.
#[test]
fn remote_pawn_is_drawn_at_the_server_position_of_the_render_tick() {
    let mut h = with_rules(HarnessConfig {
        seed: 40,
        link: LinkProfile::symmetric(LinkConditions {
            latency: Duration::from_millis(30),
            jitter: Duration::from_millis(4),
            ..LinkConditions::perfect()
        }),
        ..Default::default()
    });
    let mover = walker(&mut h, "mover", |_| Move { x: 1, z: 0 });
    let viewer = h.add_client(
        ClientSpec::named("viewer")
            .with_frame_dt(Duration::from_secs_f64(1.0 / 144.0))
            .with_phase(Duration::from_millis(3)),
        |app| {
            app.add_plugin(TestProtocol);
        },
    );
    connect(&mut h, mover);
    connect(&mut h, viewer);
    h.step_ticks(120);
    let server_pawn = pawn(h.server(), h.player(mover)).unwrap();
    // Server x per tick (state after the tick).
    let mut history: Vec<(u32, f32)> = Vec::new();
    let mut last_render = f64::MIN;
    let mut worst = 0.0f32;
    for _ in 0..300 {
        h.step();
        let tick = h.server_net().tick().0;
        let x = h.server().world.get::<&Transform>(server_pawn).unwrap().translation.x;
        history.push((tick, x));
        let render = h.client_net(viewer).render_tick().unwrap();
        assert!(render >= last_render, "render tick went backwards");
        last_render = render;
        let (Some(a), Some(b)) = (
            history.iter().rev().find(|(t, _)| f64::from(*t) <= render),
            history.iter().find(|(t, _)| f64::from(*t) > render),
        ) else {
            continue;
        };
        let expected = a.1 + (b.1 - a.1) * ((render - f64::from(a.0)) / f64::from(b.0 - a.0)) as f32;
        let remote = h.client_entity(viewer, server_pawn).unwrap();
        let drawn = h.client(viewer).world.get::<&Transform>(remote).unwrap().translation.x;
        worst = worst.max((drawn - expected).abs());
    }
    // 1 mm position quantization; no extrapolation or stutter on a clean link.
    assert!(worst < 0.002, "drawn position off by {worst} m");
    // The render delay stays within its bounds (35–250 ms) and above one send interval.
    let delay = h.client_net(viewer).stats().interp_delay_ticks;
    assert!((2.0..=15.0).contains(&delay), "interp delay {delay} ticks");
}

/// Move → stop → teleport → rest: the remote copy never slides before the move starts, never
/// overshoots a stop by more than a snapshot interval of motion, and settles exactly (no
/// extrapolation into places the entity never went) once it rests.
#[test]
fn remote_entity_settles_after_stops_and_teleports() {
    let mut h = with_rules(HarnessConfig {
        seed: 44,
        link: link(30),
        ..Default::default()
    });
    let probe = h
        .server_mut()
        .world
        .spawn((Replicated, Transform::from_xyz(0.0, 0.0, 5.0), Health(1)));
    let a = observer(&mut h, "alice");
    connect(&mut h, a);
    h.step_ticks(60);
    let set_x = |h: &mut NetHarness, x: f32| {
        h.server_mut().world.get::<&mut Transform>(probe).unwrap().translation.x = x;
    };
    let drawn = |h: &NetHarness| {
        let e = h.client_entity(a, probe).unwrap();
        h.client(a).world.get::<&Transform>(e).unwrap().translation
    };
    // Rest, then move at 6 m/s for 1 s, then stop at 6 m.
    for _ in 0..30 {
        h.step();
        assert_eq!(drawn(&h).x, 0.0, "slid while at rest");
    }
    let mut x = 0.0;
    for _ in 0..60 {
        x += 0.1;
        set_x(&mut h, x);
        h.step();
        assert!(drawn(&h).x <= x + 1e-3);
    }
    let stop = x;
    let mut peak = 0.0f32;
    for _ in 0..60 {
        h.step();
        peak = peak.max(drawn(&h).x);
    }
    assert!(peak <= stop + 0.25, "overshot the stop: {peak} > {stop}");
    assert!((drawn(&h).x - stop).abs() < 1e-3, "did not settle: {}", drawn(&h).x);
    // Teleport far away and rest there.
    set_x(&mut h, -15.0);
    let mut lowest = f32::MAX;
    for _ in 0..60 {
        h.step();
        lowest = lowest.min(drawn(&h).x);
    }
    assert!(
        lowest >= -15.0 - 1e-3,
        "extrapolated past the teleport target: {lowest}"
    );
    assert!((drawn(&h).x + 15.0).abs() < 1e-3);
    converged(&mut h, a, 30);
}

// --- Render-timed state -------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Mood(u8);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Boom(u32);
impl NetMessage for Boom {}

struct TimedProtocol;
impl Plugin for TimedProtocol {
    fn build(&self, app: &mut App) {
        app.add_plugin(ReplicationPlugin::default())
            .replicate_with::<Mood>("timed.mood", ComponentRule::serde().delayed())
            .add_input::<Move>("timed.move")
            .add_message::<Boom>(
                "timed.boom",
                MessageConfig::reliable(Direction::ServerToClient).timing(EventTiming::Interpolated),
            );
    }
}

/// `Delayed` components and `EventTiming::Interpolated` messages are released when the
/// client's render clock reaches their tick (in sync with interpolated poses), not on arrival.
#[test]
fn delayed_components_and_interpolated_messages_follow_the_render_clock() {
    let mut h = NetHarness::new(
        HarnessConfig {
            seed: 37,
            link: link(40),
            ..Default::default()
        },
        |app| {
            app.add_plugin(TimedProtocol);
            let mut joined = EventReader::default();
            app.add_system(Stage::Update, move |ctx| {
                let events: Vec<PlayerJoined> = joined
                    .read(ctx.resources.expect::<Events<PlayerJoined>>())
                    .cloned()
                    .collect();
                for j in events {
                    ctx.world.spawn((
                        Replicated,
                        space3d_replication::ControlledBy(j.identity.player),
                        Mood(1),
                    ));
                }
            });
        },
    );
    let a = h.add_client(ClientSpec::named("alice"), |app| {
        app.add_plugin(TimedProtocol);
    });
    connect(&mut h, a);
    h.step_ticks(60);
    let server_e = h
        .server()
        .world
        .query::<(Entity, &Mood)>()
        .iter()
        .map(|(e, _)| e)
        .next()
        .unwrap();
    // Change the mood and fire a message on the same tick.
    h.server_mut().world.get::<&mut Mood>(server_e).unwrap().0 = 2;
    h.server_mut()
        .resources
        .expect_mut::<NetServer>()
        .send(Target::All, &Boom(7));
    h.step();
    let tick = h.server_net().tick();
    let mut boom_r = EventReader::default();
    let _ = read::<FromServer<Boom>>(h.client(a), &mut boom_r);
    let (mut mood_at, mut boom_at) = (None, None);
    let client_e = h.client_entity(a, server_e).unwrap();
    for _ in 0..60 {
        h.step();
        let render = h.client_net(a).render_tick().unwrap();
        let mood = h.client(a).world.get::<&Mood>(client_e).unwrap().0;
        if mood == 2 && mood_at.is_none() {
            mood_at = Some(render);
        }
        let booms = read::<FromServer<Boom>>(h.client(a), &mut boom_r);
        if !booms.is_empty() {
            assert_eq!(booms[0].message, Boom(7));
            assert_eq!(booms[0].tick, tick);
            boom_at = Some(render);
        }
    }
    let (mood_at, boom_at) = (mood_at.expect("mood applied"), boom_at.expect("boom delivered"));
    let t = f64::from(tick.0);
    // Released when the render clock reached the tick (within one frame), not ~RTT/2 earlier.
    for at in [mood_at, boom_at] {
        assert!(at >= t && at < t + 1.5, "released at render tick {at}, state tick {t}");
    }
}

/// Under 50 ± 15 ms jitter the server-tick estimate stays within a couple of ticks, the pacer
/// keeps (nearly) every input arriving before it is needed, and prediction only corrects
/// where an input arrived late.
#[test]
fn clock_sync_and_pacing_hold_under_jitter() {
    // Several seeds: how many inputs a jittery link makes late depends on the draw, so a single
    // seed only tests that draw (the estimators are compared on the aggregate).
    let (mut total_missing, mut worst_missing, mut worst_estimate) = (0u64, (0u64, 0u64), 0.0f64);
    for seed in 0..8u64 {
        let jittery = LinkConditions {
            latency: Duration::from_millis(50),
            jitter: Duration::from_millis(15),
            ..LinkConditions::perfect()
        };
        let mut h = with_rules(HarnessConfig {
            seed,
            link: LinkProfile::symmetric(jittery),
            ..Default::default()
        });
        let a = walker(&mut h, "alice", |t| Move {
            x: if (t.0 / 60) % 2 == 0 { 1 } else { -1 },
            z: 0,
        });
        connect(&mut h, a);
        h.step_ticks(180);
        let missing0 = h.server_net().room_stats().inputs_missing;
        let mut mis_r = EventReader::default();
        let _ = read::<Mispredicted>(h.client(a), &mut mis_r);
        let mut mispredicted = 0;
        for _ in 0..600 {
            h.step();
            let est = h.client_net(a).server_tick_estimate().unwrap();
            worst_estimate = worst_estimate.max((est - f64::from(h.server_net().tick().0)).abs());
            mispredicted += read::<Mispredicted>(h.client(a), &mut mis_r).len();
        }
        let missing = h.server_net().room_stats().inputs_missing - missing0;
        assert!(
            mispredicted as u64 <= missing,
            "seed {seed}: {mispredicted} corrections for {missing} late inputs"
        );
        total_missing += missing;
        worst_missing = worst_missing.max((missing, seed));
        let stats = h.client_net(a).stats();
        assert!((0.95..=1.05).contains(&stats.tick_scale), "seed {seed}: {stats:?}");
    }
    assert!(
        worst_estimate <= 2.0,
        "server tick estimate off by {worst_estimate:.2} ticks"
    );
    // At most 1 % of the inputs late overall, 2 % in any one run.
    assert!(total_missing <= 48, "{total_missing} of 4800 inputs missing");
    assert!(
        worst_missing.0 <= 12,
        "{} of 600 inputs missing (seed {})",
        worst_missing.0,
        worst_missing.1
    );
}
