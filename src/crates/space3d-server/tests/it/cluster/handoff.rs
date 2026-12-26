use super::*;

fn saw_notice(
    c: &TestCluster,
    client: ClientHandle,
    reader: &mut space3d_core::EventReader,
    want: &space3d_replication::protocol::control::Notice,
) -> bool {
    use space3d_replication::client::ConnectionEvent;
    let events = c
        .client(client)
        .resources
        .expect::<space3d_core::Events<ConnectionEvent>>();
    reader
        .read(events)
        .any(|e| matches!(e, ConnectionEvent::Notice(n) if n == want))
}

/// §2.4.2 regression: draining a server moves its persistent room. The room checkpoints at the
/// drain, closes once that checkpoint is stored (`Notice::Reconnect`, then
/// `Disconnect(ServerShutdown)`), and its players' rejoin restores exactly that state on
/// another server — never an older checkpoint, never two live copies.
#[test]
fn draining_hands_a_persistent_room_to_another_server() {
    use space3d_replication::protocol::control::Notice;
    let mut c = persistent_cluster(2);
    let alice = c.guest("alice");
    let bob = c.guest("bob");
    let a = c.quick_play(&alice, "world").expect("quick play");
    let b = c.quick_play(&bob, "world").expect("quick play");
    assert_eq!(a.room_id, b.room_id, "one open world room");
    let (room, host) = (a.room_id, a.server_id.clone());
    let ca = c.connect(&a, |app| {
        app.add_plugin(DuelProtocol);
    });
    let cb = c.connect(&b, |app| {
        app.add_plugin(DuelProtocol);
    });
    assert!(c.run_until(600, |c| {
        c.client_net(ca).is_connected() && c.client_net(cb).is_connected() && remote_count(c.client(ca)) == 2
    }));
    let spec = c
        .room(room)
        .unwrap()
        .resources
        .expect::<space3d_server::gs::room::RoomContext>()
        .spec
        .clone();
    assert!(spec.persistent);
    // Let the join checkpoint land, then change state only the drain checkpoint captures.
    c.step_ticks(30);
    send(&mut c, ca, &SetHealth(9));
    assert!(c.run_until(120, |c| pawn_health(c.room(room).unwrap(), player(&alice)) == Some(9)));

    let (status, _) = admin(&c, &host, "POST", "/admin/v1/drain", None, true);
    assert_eq!(status, 202);
    let mut reader = space3d_core::EventReader::default();
    let mut warned = false;
    let moved = run_until_bg(&mut c, 900, |c| {
        warned |= saw_notice(c, ca, &mut reader, &Notice::Reconnect);
        failed_with(c, ca, DisconnectCode::ServerShutdown) && failed_with(c, cb, DisconnectCode::ServerShutdown)
    });
    assert!(
        moved,
        "room handed off: {:?} / {:?}",
        c.client_net(ca).state(),
        c.client_net(cb).state()
    );
    assert!(warned, "clients were told the room moves");
    // The frozen room closes once its final checkpoint is stored.
    let handed_off = run_until_bg(&mut c, 900, |c| {
        c.room(room).is_none() && c.player_service().fleet.lock().room(room).is_some_and(|e| e.orphaned)
    });
    assert!(handed_off, "no live copy left on the draining server");
    let entry = c.player_service().fleet.lock().room(room).cloned().expect("room kept");
    assert!(entry.orphaned && !entry.moving, "kept restorable");

    let mut target = None;
    for (client, tokens) in [(ca, &alice), (cb, &bob)] {
        let a = c.rejoin(tokens).unwrap().expect("the world can be restored");
        assert_eq!(a.room_id, room);
        assert_ne!(a.server_id, host, "restored on another server");
        target.get_or_insert(a.server_id.clone());
        assert_eq!(target.as_deref(), Some(a.server_id.as_str()));
        c.reconnect(client, &a);
    }
    assert!(c.run_until(600, |c| {
        c.client_net(ca).is_connected() && c.client_net(cb).is_connected()
    }));
    let restored = c.room(room).unwrap();
    assert_eq!(
        pawn_health(restored, player(&alice)),
        Some(9),
        "the drain checkpoint's state"
    );
    assert!(c.run_until(300, |c| healths(c.client(ca)) == vec![9, 100]));
}

/// Regression: the drain handoff kept a persistent room playable while its drain checkpoint
/// uploaded, then restored that earlier capture, so every change made during the upload — which
/// the players had seen — was lost. The room now freezes (clients disconnected) at the capture,
/// and the player service holds rejoins until that capture is stored.
#[test]
fn a_drain_handoff_keeps_every_change_the_players_saw() {
    let mut c = persistent_cluster(2);
    let alice = c.guest("alice");
    let bob = c.guest("bob");
    let a = c.quick_play(&alice, "world").expect("quick play");
    let b = c.quick_play(&bob, "world").expect("quick play");
    let (room, host) = (a.room_id, a.server_id.clone());
    let ca = c.connect(&a, |app| {
        app.add_plugin(DuelProtocol);
    });
    let cb = c.connect(&b, |app| {
        app.add_plugin(DuelProtocol);
    });
    assert!(c.run_until(600, |c| {
        c.client_net(ca).is_connected() && c.client_net(cb).is_connected() && remote_count(c.client(ca)) == 2
    }));
    c.step_ticks(30);
    let (status, _) = admin(&c, &host, "POST", "/admin/v1/drain", None, true);
    assert_eq!(status, 202);
    // Alice changes her pawn every tick, as fast as the room accepts it, until the room
    // freezes (her link is closed).
    let mut last_in_room = 0;
    let mut last_seen = 0;
    for _ in 0..600 {
        if let Some(app) = c.room(room) {
            last_in_room = pawn_health(app, player(&alice)).unwrap_or(last_in_room);
        }
        if !c.client_net(ca).is_connected() {
            break;
        }
        let seen = healths(c.client(ca)).into_iter().max().unwrap_or(0);
        last_seen = last_seen.max(seen);
        send(&mut c, ca, &SetHealth(seen + 1));
        c.step();
    }
    assert!(!c.client_net(ca).is_connected(), "the room froze");
    // The frozen room closes once its freeze capture is stored (serialization and upload run
    // in the background: real time, not ticks — and however many ticks that takes, the room
    // never closes restorable before that capture is stored).
    let handed_off = run_until_bg(&mut c, 3000, |c| {
        if let Some(app) = c.room(room) {
            last_in_room = pawn_health(app, player(&alice)).unwrap_or(last_in_room);
        }
        c.room(room).is_none() && c.player_service().fleet.lock().room(room).is_some_and(|e| e.orphaned)
    });
    assert!(handed_off, "handed off");
    assert!(last_seen > 100, "alice changed her pawn during the drain");
    let target = c.rejoin(&alice).unwrap().expect("the world can be restored");
    assert_ne!(target.server_id, host);
    c.reconnect(ca, &target);
    assert!(c.run_until(600, |c| c.client_net(ca).is_connected()));
    let restored = pawn_health(c.room(room).unwrap(), player(&alice)).unwrap();
    assert_eq!(
        restored, last_in_room,
        "restored {restored}, but the old room reached {last_in_room} (alice saw {last_seen})"
    );
    assert!(restored >= last_seen);
}

/// A rejoin that arrives while a persistent room is frozen for its handoff waits until the
/// final checkpoint is stored, then restores the room elsewhere (it neither goes back to the
/// frozen room nor restores an older checkpoint).
#[test]
fn a_rejoin_during_a_handoff_waits_for_the_final_checkpoint() {
    let mut c = persistent_cluster(2);
    let alice = c.guest("alice");
    let a = c.quick_play(&alice, "world").expect("quick play");
    let (room, host) = (a.room_id, a.server_id.clone());
    let ca = c.connect(&a, |app| {
        app.add_plugin(DuelProtocol);
    });
    assert!(c.run_until(600, |c| c.client_net(ca).is_connected()));
    c.step_ticks(30);
    send(&mut c, ca, &SetHealth(42));
    assert!(c.run_until(120, |c| pawn_health(c.room(room).unwrap(), player(&alice)) == Some(42)));
    // The final capture is stored in the background, in real time: hold it, so that the room
    // is still frozen however many ticks the steps below take (released once the rejoin was
    // seen to wait).
    c.hold_checkpoint_uploads();
    let (status, _) = admin(&c, &host, "POST", "/admin/v1/drain", None, true);
    assert_eq!(status, 202);
    let moving = c.run_until(600, |c| {
        c.player_service().fleet.lock().room(room).is_some_and(|e| e.moving)
    });
    assert!(moving, "the player service knows the room is moving");
    assert!(c.run_until(120, |c| failed_with(c, ca, DisconnectCode::ServerShutdown)));
    // The room only closes when the test steps it: the rejoin must wait meanwhile.
    let api = c.api(&alice);
    let rejoin = std::thread::spawn(move || api.rejoin().block());
    std::thread::sleep(Duration::from_millis(300));
    assert!(!rejoin.is_finished(), "the rejoin waits for the handoff");
    c.release_checkpoint_uploads();
    assert!(
        run_until_bg(&mut c, 900, |_| rejoin.is_finished()),
        "answered after the handoff"
    );
    let target = rejoin
        .join()
        .unwrap()
        .expect("task")
        .expect("rejoin")
        .expect("restorable");
    assert_eq!(target.room_id, room);
    assert_ne!(target.server_id, host, "restored on another server");
    c.reconnect(ca, &target);
    assert!(c.run_until(600, |c| c.client_net(ca).is_connected()));
    assert_eq!(pawn_health(c.room(room).unwrap(), player(&alice)), Some(42));
}

/// Regression: a rejoin while the hosting server drains goes back to the match that still
/// runs there instead of restoring a second copy on another server.
#[test]
fn rejoin_during_a_drain_returns_to_the_running_match() {
    let mut c = cluster(2);
    let alice = c.guest("alice");
    let bob = c.guest("bob");
    let (ca, cb, room) = connected_pair(&mut c, &alice, &bob);
    let host = c.room_server(room).unwrap().to_owned();
    let (status, _) = admin(&c, &host, "POST", "/admin/v1/drain", None, true);
    assert_eq!(status, 202);
    assert!(c.run_until(600, |c| {
        c.player_service()
            .fleet
            .lock()
            .server(&host)
            .is_some_and(|s| s.state == ServerState::Draining)
    }));
    // Bob's client restarted (no resume token): rejoin through the player service.
    let a = c.rejoin(&bob).unwrap().expect("rejoin");
    assert_eq!(
        (a.room_id, a.server_id.as_str()),
        (room, host.as_str()),
        "same room, same server"
    );
    c.reconnect(cb, &a);
    assert!(
        c.run_until(600, |c| c.client_net(cb).is_connected()),
        "{:?}",
        c.client_net(cb).state()
    );
    assert!(c.client_net(ca).is_connected(), "alice unaffected");
    assert_eq!(pawns(c.room(room).unwrap()), 2, "bob took his own slot back");
    let other = c.game_servers().into_iter().find(|s| *s != host).unwrap();
    assert!(c.rooms_of(&other).is_empty(), "no second copy of the match");
    assert_eq!(
        c.player_service().fleet.lock().room(room).map(|e| e.server.clone()),
        Some(host.clone())
    );
}

/// Regression (drain handoff between real processes: supervisors at 10 Hz, rooms at 60 Hz):
/// the room froze and disconnected its clients in its drain tick, but its `RoomMoving` reached
/// the player service only a supervisor tick or two later. A client's rejoin — sent the moment
/// the disconnect arrives — came first and got a ticket straight back to the draining server,
/// which refused it (`Reject(ServerDraining)`), and the example client gave up. The room now
/// keeps its clients until the player service acknowledged the move, so every rejoin is held
/// until the room is stored and then restores it on another server.
#[test]
fn a_rejoin_sent_the_moment_the_handoff_disconnects_is_held_for_the_restore() {
    use space3d_server::config::QueueConfig;
    let mut config = TestClusterConfig {
        game_servers: 2,
        // The production cadence: supervisors (fleet links, player service) at 10 Hz.
        supervisor_every: 6,
        ..Default::default()
    };
    config.server.persistence.checkpoint_interval = Duration::from_secs(600);
    config.server.matchmaking.queues.push(QueueConfig {
        name: "world".into(),
        mode: "world".into(),
        teams: 1,
        team_size: 8,
        min_players: 1,
        backfill: true,
        params: [("persistent".to_owned(), "true".to_owned())].into(),
        ..Default::default()
    });
    let mut c = TestCluster::new(DuelGame, config);
    let alice = c.guest("alice");
    let bob = c.guest("bob");
    let a = c.quick_play(&alice, "world").expect("quick play");
    let b = c.quick_play(&bob, "world").expect("quick play");
    assert_eq!(a.room_id, b.room_id);
    let (room, host) = (a.room_id, a.server_id.clone());
    let ca = c.connect(&a, |app| {
        app.add_plugin(DuelProtocol);
    });
    let cb = c.connect(&b, |app| {
        app.add_plugin(DuelProtocol);
    });
    assert!(c.run_until(900, |c| {
        c.client_net(ca).is_connected() && c.client_net(cb).is_connected() && remote_count(c.client(ca)) == 2
    }));
    send(&mut c, ca, &SetHealth(42));
    assert!(c.run_until(120, |c| pawn_health(c.room(room).unwrap(), player(&alice)) == Some(42)));
    c.step_ticks(30);

    // The final capture is stored in the background, in real time: hold it so that the room
    // is still moving whenever the assertion below looks (released right after).
    c.hold_checkpoint_uploads();
    let (status, _) = admin(&c, &host, "POST", "/admin/v1/drain", None, true);
    assert_eq!(status, 202);
    // Each client asks the player service to rejoin as soon as its disconnect arrives — before
    // the cluster moves on (a real client does so within milliseconds).
    let mut rejoins = [None, None];
    for _ in 0..1200 {
        c.step();
        for (i, (client, tokens)) in [(ca, &alice), (cb, &bob)].into_iter().enumerate() {
            if rejoins[i].is_none() && failed_with(&c, client, DisconnectCode::ServerShutdown) {
                let api = c.api(tokens);
                rejoins[i] = Some(std::thread::spawn(move || api.rejoin().block()));
            }
        }
        if rejoins.iter().all(Option::is_some) {
            break;
        }
    }
    let rejoins = rejoins.map(|r| r.expect("the handoff disconnected the client"));
    // The cluster stands still: nothing more reaches the player service meanwhile.
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        rejoins.iter().all(|r| !r.is_finished()),
        "the player service answered a rejoin while the room was still moving (a ticket back to the draining server)"
    );
    c.release_checkpoint_uploads();
    assert!(
        run_until_bg(&mut c, 1800, |_| rejoins
            .iter()
            .all(std::thread::JoinHandle::is_finished)),
        "answered once the room was stored"
    );
    for (client, rejoin) in [ca, cb].into_iter().zip(rejoins) {
        let target = rejoin
            .join()
            .unwrap()
            .expect("task")
            .expect("rejoin")
            .expect("restorable");
        assert_eq!(target.room_id, room);
        assert_ne!(target.server_id, host, "restored on another server");
        c.reconnect(client, &target);
    }
    assert!(c.run_until(900, |c| {
        c.client_net(ca).is_connected() && c.client_net(cb).is_connected() && remote_count(c.client(cb)) == 2
    }));
    assert_eq!(pawn_health(c.room(room).unwrap(), player(&alice)), Some(42));
}
