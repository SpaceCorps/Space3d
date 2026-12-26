use super::*;

#[test]
fn matchmaking_play_and_results_flow_to_the_player_service() {
    let mut c = cluster(2);
    let alice = c.guest("alice");
    let bob = c.guest("bob");
    let (ca, _cb, room) = connected_pair(&mut c, &alice, &bob);
    let server = c.room_server(room).expect("room hosted").to_owned();
    assert!(c.game_servers().contains(&server));
    assert_eq!(pawns(c.room(room).unwrap()), 2);

    // alice wins: the room reports the result through the outbox → fleet link → store.
    send(&mut c, ca, &Finish);
    let board = c.api(&alice);
    let applied = c.run_until(600, |_| {
        board
            .leaderboard("wins", 10)
            .block()
            .unwrap()
            .is_ok_and(|rows| rows.len() == 1)
    });
    assert!(applied, "match result reached the leaderboard");
    let rows = board.leaderboard("wins", 10).block().unwrap().unwrap();
    assert_eq!(rows[0].player_id, player(&alice));
    assert_eq!(rows[0].score, 1);
    let alice_me = c.api(&alice).me().block().unwrap().unwrap();
    let bob_me = c.api(&bob).me().block().unwrap().unwrap();
    assert!(
        alice_me.rating > bob_me.rating,
        "Elo moved: {} vs {}",
        alice_me.rating,
        bob_me.rating
    );
    assert!((alice_me.rating + bob_me.rating - 2.0 * alice.profile.rating).abs() < 1e-6);
    let settled = c.settle(Duration::from_secs(5), |c| {
        c.api(&alice)
            .get_data("progress")
            .block()
            .unwrap()
            .is_ok_and(|e| e.value == serde_json::json!({ "wins": 1 }))
    });
    assert!(settled, "room-written player data persisted");
}

// Restored rooms: `full_state::restore` pre-maps the captured `NetId`s and the change cache
// adopts those entities on its first collect, so (re)joining clients receive the restored state.

#[test]
fn draining_server_gets_no_new_rooms_and_admin_api_is_guarded() {
    let mut c = cluster(2);
    // Admin API: token required, metrics public.
    assert_eq!(admin(&c, "gs-1", "GET", "/admin/v1/status", None, false).0, 401);
    let (status, body) = admin(&c, "gs-1", "GET", "/admin/v1/status", None, true);
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("\"registered\":true"), "{body}");
    let (status, metrics) = admin(&c, "gs-1", "GET", "/metrics", None, false);
    assert_eq!(status, 200);
    assert!(metrics.contains("space3d_rooms"), "{metrics}");
    let (status, schema) = admin(&c, "gs-2", "GET", "/admin/v1/schema", None, true);
    assert_eq!(status, 200);
    assert!(schema.contains("duel.health"), "{schema}");

    // Drain gs-1 through its admin API; the player service stops allocating to it.
    let (status, _) = admin(&c, "gs-1", "POST", "/admin/v1/drain", None, true);
    assert_eq!(status, 202);
    // It reports draining; with no rooms the drain completes at once and it deregisters
    // (dead right away, not after the lease).
    let draining = c.run_until(600, |c| {
        c.player_service()
            .fleet
            .lock()
            .server("gs-1")
            .is_none_or(|s| s.state != ServerState::Ready)
    });
    assert!(draining, "heartbeat reported draining");
    let lease_ticks = (c.player_service().config.fleet.lease_ttl.as_secs_f64() * 60.0) as u64;
    let left = c.run_until(lease_ticks / 2, |c| {
        c.player_service()
            .fleet
            .lock()
            .server("gs-1")
            .is_none_or(|s| s.state == ServerState::Dead && s.left)
    });
    assert!(left, "deregistered (dead and forgotten) before its lease ran out");
    let (status, _) = admin(&c, "gs-1", "GET", "/readyz", None, false);
    assert_eq!(status, 503, "a draining server is not ready");
    for name in ["p1", "p2", "p3"] {
        let t = c.guest(name);
        let a = c.quick_play(&t, "ffa").expect("quick play");
        assert_eq!(a.server_id, "gs-2");
    }
}

#[test]
fn bans_kick_players_and_block_their_tickets() {
    let mut c = cluster(1);
    let alice = c.guest("alice");
    let bob = c.guest("bob");
    let (ca, cb, room) = connected_pair(&mut c, &alice, &bob);

    let (status, body) = admin(
        &c,
        "ps",
        "POST",
        "/admin/v1/bans",
        Some(serde_json::json!({ "player": player(&bob), "reason": "cheating" })),
        true,
    );
    assert_eq!(status, 201, "{body}");
    // The room removes a banned player itself once its server's ban list changes.
    let kicked = c.run_until(300, |c| {
        failed_with(c, cb, DisconnectCode::Banned) && pawns(c.room(room).unwrap()) == 1
    });
    assert!(
        kicked,
        "the ban reached the game server and removed bob: {:?}",
        c.client_net(cb).state()
    );
    assert!(c.client_net(ca).is_connected(), "alice unaffected");
    let err = c.api(&bob).me().block().unwrap().unwrap_err();
    assert_eq!(err.status(), Some(403));
    assert_eq!(err.code(), Some("banned"));
    let err = c.rejoin(&bob).unwrap_err();
    assert_eq!(err.code(), Some("banned"));
    // Unknown admin token.
    let res = Http::new()
        .request(
            HttpRequest::get(format!("{}/admin/v1/bans", c.admin_url("ps"))).header("authorization", "Bearer nope"),
        )
        .block()
        .unwrap()
        .unwrap();
    assert_eq!(res.status, 401);
}

#[test]
fn network_partition_resumes_the_same_slot_through_the_gatekeeper() {
    use space3d_core::{EventReader, Events};
    use space3d_replication::client::ConnectionEvent;
    let mut c = cluster(1);
    let alice = c.guest("alice");
    let bob = c.guest("bob");
    let (ca, cb, room) = connected_pair(&mut c, &alice, &bob);
    let server = c.client_server(ca).to_owned();
    // Alice's link is the first one opened on her game server's network.
    let link = c.network(&server).links()[0];
    let mut reader = EventReader::default();
    c.network(&server).partition(link, Duration::from_secs(2));
    let mut resumed = false;
    let back = c.run_until(1200, |c| {
        if let Some(events) = c.client(ca).resources.get::<Events<ConnectionEvent>>() {
            for e in reader.read(events) {
                if let ConnectionEvent::Connected { resumed: true, .. } = e {
                    resumed = true;
                }
            }
        }
        resumed && c.client_net(ca).is_connected()
    });
    assert!(back, "alice resumed: {:?}", c.client_net(ca).state());
    assert!(c.client_net(cb).is_connected(), "bob unaffected");
    assert_eq!(pawns(c.room(room).unwrap()), 2, "same slot and pawn, no duplicate");
    assert!(c.run_until(120, |c| remote_count(c.client(ca)) == 2));
}

#[test]
fn concurrent_quick_plays_fill_one_room() {
    use space3d_replication::api::QuickPlayRequest;
    let mut c = cluster(1);
    let players: Vec<SessionTokens> = (0..8).map(|i| c.guest(&format!("q{i}"))).collect();
    // All eight requests are in flight at once: finding an open room and allocating a new one
    // happen under one fleet lock, so they share one room (capacity 16) instead of racing
    // into several.
    let tasks: Vec<_> = players
        .iter()
        .map(|t| {
            c.api(t).quick_play(&QuickPlayRequest {
                mode: "ffa".into(),
                ..Default::default()
            })
        })
        .collect();
    let rooms: std::collections::BTreeSet<RoomId> = tasks
        .into_iter()
        .map(|t| t.block().unwrap().expect("quick play").room_id)
        .collect();
    assert_eq!(rooms.len(), 1, "{rooms:?}");
}
