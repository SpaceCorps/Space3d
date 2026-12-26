use super::*;

/// CI smoke load: 50 walking bots in one room for 10 s on broadband links. Everyone stays
/// connected and converged, every client's downstream stays within its budget, inputs arrive
/// on time and steady-state allocations stay bounded. (Bytes, counts and allocations, not
/// timing.)
#[test]
fn fifty_bots_in_one_room() {
    let mut h = with_rules(HarnessConfig {
        seed: 42,
        link: LinkProfile::symmetric(LinkConditions::broadband()),
        server: space3d_replication::server::ServerNetConfig {
            max_clients: 64,
            ..Default::default()
        },
        ..Default::default()
    });
    let clients: Vec<ClientHandle> = (0..50u32)
        .map(|i| {
            h.add_client(
                ClientSpec::named(&format!("bot-{i}")).with_phase(Duration::from_micros(u64::from(i) * 331)),
                move |app| {
                    app.add_plugin(TestProtocol);
                    install_bot(
                        app,
                        scripted(move |t: Tick| Move {
                            x: if ((t.0 + i * 7) / 60).is_multiple_of(2) { 1 } else { -1 },
                            z: if ((t.0 + i * 13) / 90).is_multiple_of(2) { 1 } else { -1 },
                        }),
                    );
                },
            )
        })
        .collect();
    assert!(
        h.run_until(900, |h| clients.iter().all(|c| h.client_net(*c).is_connected())),
        "not everyone connected"
    );
    h.step_ticks(120);
    let bytes0: Vec<u64> = clients.iter().map(|c| h.client_net(*c).stats().bytes_in).collect();
    let stats0 = h.server_net().room_stats().clone();
    let allocs0 = allocations();
    h.step_ticks(600);
    // Allocations per tick over the room, 50 client apps and the memory network (≈ 46 per app
    // and tick today): a regression guard against per-entity / per-client allocation growth.
    let per_app_tick = (allocations() - allocs0) as f64 / 600.0 / 51.0;
    assert!(per_app_tick < 100.0, "{per_app_tick:.1} allocations per app per tick");
    let stats = h.server_net().room_stats().clone();
    let budget = f64::from(space3d_replication::server::ServerNetConfig::default().client_bandwidth);
    for (i, c) in clients.iter().enumerate() {
        let rate = (h.client_net(*c).stats().bytes_in - bytes0[i]) as f64 / 10.0;
        assert!(rate <= budget * 1.05, "client {i}: {rate:.0} B/s");
        assert!(h.client_net(*c).is_connected());
    }
    // Broadband has 0.1 % loss: on a stream each lost packet is a ≥ 200 ms retransmission stall
    // (head-of-line blocking), i.e. ~12 missing inputs; ~30 such stalls are expected here.
    let ticks = 600 * 50;
    let missing = stats.inputs_missing - stats0.inputs_missing;
    assert!(missing * 50 <= ticks, "{missing} of {ticks} inputs missing");
    assert_eq!(stats.kicks, 0);
    assert_eq!(h.server_net().connected_count(), 50);
    for c in &clients {
        converged(&mut h, *c, 300);
    }
}

/// A server-side virtual client drives its pawn with no link; humans see it move.
#[test]
fn server_bot_drives_its_pawn_and_is_replicated() {
    let mut h = with_rules(HarnessConfig {
        seed: 38,
        link: link(20),
        ..Default::default()
    });
    let a = observer(&mut h, "alice");
    connect(&mut h, a);
    let bot = PlayerIdentity::bot("bot-1");
    let slot = h
        .server_mut()
        .resources
        .expect_mut::<NetServer>()
        .add_virtual_client(bot.clone(), brain(|_, _| Move { x: 1, z: 0 }));
    assert_ne!(slot, NetClientId(u16::MAX));
    h.step_ticks(2);
    let bot_pawn = pawn(h.server(), bot.player).expect("bot pawn spawned");
    let x0 = h.server().world.get::<&Transform>(bot_pawn).unwrap().translation.x;
    h.step_ticks(120);
    let x1 = h.server().world.get::<&Transform>(bot_pawn).unwrap().translation.x;
    assert!((x1 - x0 - 2.0 * SPEED).abs() < 0.1, "bot moved {}", x1 - x0);
    let remote = h.client_entity(a, bot_pawn).expect("bot visible");
    let rx = h.client(a).world.get::<&Transform>(remote).unwrap().translation.x;
    assert!(rx > x0 + SPEED, "remote bot at {rx}");
    assert!(h.server_net().clients().iter().any(|c| c.identity.is_bot));
    converged(&mut h, a, 60);
}
