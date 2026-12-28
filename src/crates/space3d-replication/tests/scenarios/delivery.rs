use super::*;

/// Spatial interest: an entity enters within `radius`, stays while it wanders inside
/// `radius × hysteresis`, and leaves (out of scope) beyond it — no flicker at the edge.
#[test]
fn spatial_interest_enters_leaves_with_hysteresis_and_never_flickers() {
    let mut config = HarnessConfig {
        seed: 34,
        link: link(10),
        ..Default::default()
    };
    config.server.interest = InterestPolicy::Spatial {
        cell: 8.0,
        radius: 20.0,
        hysteresis: 1.2,
    };
    let mut h = with_rules(config);
    let probe = h
        .server_mut()
        .world
        .spawn((Replicated, Transform::from_xyz(30.0, 0.0, 0.0), Health(1)));
    let a = walker(&mut h, "alice", |_| Move::default());
    connect(&mut h, a);
    let pawn_e = pawn(h.server(), h.player(a)).unwrap();
    h.server_mut()
        .world
        .insert_one(pawn_e, InterestSource { radius: 0.0 })
        .unwrap();
    h.step_ticks(60);
    assert!(h.client_entity(a, probe).is_none(), "visible at 30 m");
    let mut despawn_r = EventReader::default();
    let _ = read::<RemoteDespawned>(h.client(a), &mut despawn_r);
    let mut despawns = Vec::new();
    let set_x = |h: &mut NetHarness, x: f32| {
        h.server_mut().world.get::<&mut Transform>(probe).unwrap().translation.x = x;
    };
    // Approach: 30 → 10 m at 6 m/s.
    let mut entered_at = None;
    let mut x = 30.0f32;
    while x > 10.0 {
        x -= 0.1;
        set_x(&mut h, x);
        h.step();
        let visible = h.client_entity(a, probe).is_some();
        if visible && entered_at.is_none() {
            entered_at = Some(x);
        }
        if entered_at.is_some() {
            assert!(visible, "flickered out at {x}");
        }
    }
    let entered_at = entered_at.expect("never entered");
    assert!((18.0..=20.0).contains(&entered_at), "entered at {entered_at} m");
    // Wander inside the hysteresis band (19–23 m): stays visible, no despawn.
    for i in 0..300 {
        let x = 21.0 + 2.0 * (i as f32 / 12.0).sin();
        set_x(&mut h, x);
        h.step();
        assert!(h.client_entity(a, probe).is_some(), "dropped at {x} m");
        despawns.extend(read::<RemoteDespawned>(h.client(a), &mut despawn_r));
    }
    assert!(despawns.is_empty());
    // Leave: 21 → 40 m.
    let mut left_at = None;
    let mut x = 21.0f32;
    while x < 40.0 {
        x += 0.1;
        set_x(&mut h, x);
        h.step();
        despawns.extend(read::<RemoteDespawned>(h.client(a), &mut despawn_r));
        let visible = h.client_entity(a, probe).is_some();
        if !visible && left_at.is_none() {
            left_at = Some(x);
        }
        if left_at.is_some() {
            assert!(!visible, "flickered back in at {x}");
        }
    }
    let left_at = left_at.expect("never left");
    assert!((24.0..=26.0).contains(&left_at), "left at {left_at} m");
    assert_eq!(despawns.len(), 1);
    assert!(despawns[0].out_of_scope);
    converged(&mut h, a, 60);
}

/// 2000 entities changing every tick against a 16 KiB/s budget: the downstream stays within
/// the cap (+5 %) and priority accumulation keeps every entity fresh (no starvation).
#[test]
fn bandwidth_budget_is_respected_without_starvation() {
    const CAP: u32 = 16 * 1024;
    let mut config = HarnessConfig {
        seed: 35,
        link: link(10),
        ..Default::default()
    };
    config.server.client_bandwidth = CAP;
    let mut h = with_rules(config);
    let crates: Vec<Entity> = (0..2000)
        .map(|i| {
            h.server_mut().world.spawn((
                Replicated,
                Transform::from_xyz((i % 50) as f32, 0.0, (i / 50) as f32),
                Health(0),
            ))
        })
        .collect();
    let stamp = |h: &mut NetHarness| {
        let tick = h.server_net().tick().0 as u16;
        for hp in h
            .server_mut()
            .world
            .query_mut::<&mut Health>()
            .without::<&space3d_replication::ControlledBy>()
        {
            hp.0 = tick;
        }
    };
    let a = observer(&mut h, "alice");
    connect(&mut h, a);
    for _ in 0..180 {
        stamp(&mut h);
        h.step();
    }
    let bytes0 = h.client_net(a).stats().bytes_in;
    let mut worst_age = 0u16;
    let secs = 5;
    for _ in 0..60 * secs {
        stamp(&mut h);
        h.step();
        let now = h.server_net().tick().0 as u16;
        let app = h.client(a);
        for &c in &crates {
            let e = h.client_entity(a, c).expect("crate replicated");
            let hp = app.world.get::<&Health>(e).unwrap().0;
            worst_age = worst_age.max(now.wrapping_sub(hp));
        }
    }
    let rate = (h.client_net(a).stats().bytes_in - bytes0) as f64 / f64::from(secs);
    assert!(
        rate <= f64::from(CAP) * 1.05,
        "downstream {rate:.0} B/s over the {CAP} B/s cap"
    );
    assert!(rate >= f64::from(CAP) * 0.8, "budget underused: {rate:.0} B/s");
    // ≈ 70 of 2000 entities fit per snapshot → each is refreshed every ~30 snapshots.
    assert!(worst_age <= 120, "an entity went {worst_age} ticks without an update");
    let client_id = h.client_net(a).client_id().unwrap();
    let stats = h.server_net().stats(client_id).unwrap();
    assert!(stats.starved_entities > 0, "budget should be binding");
}

/// A 128 KiB/s stream cannot carry ~500 KB/s of snapshots: flow control skips snapshots and
/// halves the rate so the link backlog stays bounded (no bufferbloat), and the client stays
/// connected and converges once the load stops.
#[test]
fn flow_control_bounds_the_backlog_on_a_slow_stream() {
    let slow = LinkConditions {
        latency: Duration::from_millis(20),
        bandwidth: Some(128 * 1024),
        queue_limit: 64 << 20,
        ..LinkConditions::perfect()
    };
    let mut config = HarnessConfig {
        seed: 36,
        link: LinkProfile { down: slow, ..link(20) },
        ..Default::default()
    };
    config.server.client_bandwidth = 4 << 20;
    config.server.client_bandwidth_max = 4 << 20;
    let mut h = with_rules(config);
    for i in 0..1000 {
        h.server_mut()
            .world
            .spawn((Replicated, Transform::from_xyz(i as f32, 0.0, 0.0), Health(1)));
    }
    let a = observer(&mut h, "alice");
    connect(&mut h, a);
    let link = h.link(a).unwrap();
    let mut max_backlog = 0usize;
    for t in 0..600 {
        for (t_, _) in h
            .server_mut()
            .world
            .query_mut::<(&mut Transform, &Health)>()
            .without::<&space3d_replication::ControlledBy>()
        {
            t_.translation.y = (t as f32 * 0.05).sin();
        }
        h.step();
        max_backlog = max_backlog.max(h.network().down_backlog(link).unwrap());
    }
    let skip = 256 * 1024;
    assert!(max_backlog < skip + 64 * 1024, "backlog grew to {max_backlog} B");
    assert!(h.server_net().room_stats().snapshots_skipped > 0);
    assert!(
        h.client_net(a).is_connected(),
        "{:?} {:?}",
        h.client_net(a).state(),
        h.server_net().room_stats()
    );
    assert_eq!(h.server_net().room_stats().kicks, 0);
    converged(&mut h, a, 900);
}
