use super::*;

#[test]
fn room_crash_is_contained_and_players_rejoin_restored_state() {
    room_crash_scenario();
}

fn room_crash_scenario() {
    let mut c = cluster(1);
    let alice = c.guest("alice");
    let bob = c.guest("bob");
    let (ca, cb, room) = connected_pair(&mut c, &alice, &bob);
    send(&mut c, ca, &SetHealth(42));
    assert!(c.run_until(120, |c| pawn_health(c.room(room).unwrap(), player(&alice)) == Some(42)));
    // Let the 1 s checkpoint cadence capture the new state.
    c.step_ticks(90);

    c.crash_room(room);
    // The crashed room disconnects everyone (`RoomCrashed`, no resume): clients give up on the
    // link and rejoin through the player service.
    let dropped = c.run_until(120, |c| {
        failed_with(c, ca, DisconnectCode::RoomCrashed) && failed_with(c, cb, DisconnectCode::RoomCrashed)
    });
    assert!(
        dropped,
        "clients told to rejoin: {:?} / {:?}",
        c.client_net(ca).state(),
        c.client_net(cb).state()
    );
    assert_eq!(c.room_crashes(), 1);
    let restored = c.room(room).expect("room rebuilt, not closed");
    assert_eq!(pawns(restored), 2, "pawns restored from the checkpoint");
    assert_eq!(pawn_health(restored, player(&alice)), Some(42));

    for (client, tokens) in [(ca, &alice), (cb, &bob)] {
        let a = c.rejoin(tokens).unwrap().expect("room still exists");
        assert_eq!(a.room_id, room);
        c.reconnect(client, &a);
    }
    let ok = c.run_until(600, |c| {
        c.client_net(ca).is_connected() && c.client_net(cb).is_connected()
    });
    assert!(ok, "players back in the rebuilt room");
    assert_eq!(pawns(c.room(room).unwrap()), 2, "rejoin re-used the restored pawns");
    let synced = c.run_until(300, |c| {
        healths(c.client(ca)) == vec![42, 100] && healths(c.client(cb)) == vec![42, 100]
    });
    assert!(synced, "clients see the restored state: {:?}", healths(c.client(ca)));
}

#[test]
fn game_server_loss_restores_the_room_on_another_server() {
    server_loss_scenario();
}

fn server_loss_scenario() {
    let mut c = cluster(2);
    let alice = c.guest("alice");
    let bob = c.guest("bob");
    let (ca, cb, room) = connected_pair(&mut c, &alice, &bob);
    let lost = c.room_server(room).unwrap().to_owned();
    send(&mut c, ca, &SetHealth(7));
    assert!(c.run_until(120, |c| pawn_health(c.room(room).unwrap(), player(&alice)) == Some(7)));
    let set_at = c.unix_clock_ms();
    // A checkpoint captured after the change must reach the player service's store. Judge it
    // by the blob's own capture time: an older capture that was still uploading may land
    // later (regression: the store used to stamp arrival time, so a stale blob passed this
    // wait and the room was restored with health 100).
    let stored = c.run_until(600, |c| {
        c.player_service()
            .store
            .get_checkpoint(room)
            .block()
            .unwrap()
            .unwrap()
            .is_some_and(|(saved, bytes)| {
                let cp = Checkpoint::from_bytes(&bytes).expect("stored checkpoint decodes");
                assert_eq!(saved, cp.saved_ms, "row stamped with the capture time");
                cp.saved_ms > set_at
            })
    });
    assert!(stored, "checkpoint uploaded to the player service");

    c.kill_game_server(&lost);
    assert!(c.room(room).is_none());
    let lease = c.player_service().config.fleet.lease_ttl;
    let ticks = (lease.as_secs_f64() * 60.0) as u64 + 180;
    let dead = c.run_until(ticks, |c| {
        c.player_service()
            .fleet
            .lock()
            .server(&lost)
            .is_none_or(|s| s.state == ServerState::Dead)
    });
    assert!(dead, "lease expired");

    let mut target = None;
    for (client, tokens) in [(ca, &alice), (cb, &bob)] {
        let a = c.rejoin(tokens).unwrap().expect("orphaned room can be restored");
        assert_eq!(a.room_id, room);
        assert_ne!(a.server_id, lost);
        target.get_or_insert(a.server_id.clone());
        assert_eq!(
            target.as_deref(),
            Some(a.server_id.as_str()),
            "both players go to the same server"
        );
        c.reconnect(client, &a);
    }
    let ok = c.run_until(600, |c| {
        c.client_net(ca).is_connected() && c.client_net(cb).is_connected()
    });
    assert!(ok, "players reconnected to the restored room");
    assert_eq!(c.room_server(room), target.as_deref());
    let restored = c.room(room).unwrap();
    assert_eq!(pawns(restored), 2);
    assert_eq!(pawn_health(restored, player(&alice)), Some(7));
    let synced = c.run_until(300, |c| {
        healths(c.client(ca)) == vec![7, 100] && healths(c.client(cb)) == vec![7, 100]
    });
    assert!(synced, "clients see the restored state: {:?}", healths(c.client(ca)));
}

/// §12 regression: a room crashing 3 times within 5 minutes is closed (clients get
/// `RoomCrashed`, no rebuild) — the in-process cluster uses the shards' crash-loop guard.
#[test]
fn a_crash_looping_room_is_closed() {
    let mut c = cluster(1);
    let alice = c.guest("alice");
    let bob = c.guest("bob");
    let (ca, _cb, room) = connected_pair(&mut c, &alice, &bob);
    let stored = |c: &TestCluster| {
        c.player_service()
            .store
            .get_checkpoint(room)
            .block()
            .and_then(Result::ok)
            .flatten()
            .is_some()
    };
    assert!(c.settle(Duration::from_secs(10), stored), "the room checkpointed");
    for crash in 1..=3u64 {
        c.crash_room(room);
        assert!(
            c.run_until(60, |c| c.room_crashes() == crash),
            "crash {crash} contained"
        );
        if crash < 3 {
            assert!(c.room(room).is_some(), "rebuilt after crash {crash}");
        }
        c.step_ticks(5);
    }
    assert!(c.room(room).is_none(), "closed after the third crash");
    assert!(failed_with(&c, ca, DisconnectCode::RoomCrashed));
    let gone = c.run_until(120, |c| c.player_service().fleet.lock().room(room).is_none());
    assert!(gone, "the player service forgot the room");
    assert!(!matches!(c.rejoin(&alice), Ok(Some(_))), "nothing to rejoin");
    // Regression: the crash-looping room's checkpoint stayed stored forever (and a join ticket
    // that was still valid recreated the room from it).
    assert!(
        c.settle(Duration::from_secs(10), |c| !stored(c)),
        "the crash-looping room's checkpoint is deleted"
    );
}

/// Regression: checkpoints of rooms that ended without a normal close (orphans nobody
/// rejoined, abandoned rooms, handed-off rooms nobody came back to) were never deleted; the
/// table grew with every lost server and deploy. Checkpoints too old to restore are now
/// garbage-collected.
#[test]
fn checkpoints_too_old_to_restore_are_garbage_collected() {
    use space3d_server::gs::checkpoint::CheckpointKey;
    let mut c = cluster(1);
    let store = c.player_service().store.clone();
    let now = {
        use space3d_server::clock::UnixClock;
        c.unix_clock().now_ms()
    };
    let put = |room: u64, saved_ms: i64| {
        let spec = space3d_server::game::RoomSpec {
            room_id: RoomId(room),
            mode: "duel".into(),
            ..Default::default()
        };
        let state = space3d_replication::server::full_state::FullState {
            schema_hash: 1,
            tick: space3d_replication::Tick(10),
            epoch: 1,
            next_net_id: 1,
            entities: Vec::new(),
        };
        let cp = Checkpoint::new(spec, state, None, None, saved_ms);
        let key = CheckpointKey { epoch: 1, saved_ms };
        store
            .put_checkpoint(RoomId(room), cp.to_bytes(), key)
            .block()
            .unwrap()
            .unwrap();
    };
    let max_age = c.player_service().config.persistence.recovery_max_age.as_millis() as i64;
    // A lost room's checkpoint (nobody rejoined) and a fresh one.
    put(901, now - max_age - 5 * 60_000);
    put(902, now);
    let has = |c: &TestCluster, room: u64| {
        c.player_service()
            .store
            .get_checkpoint(RoomId(room))
            .block()
            .and_then(Result::ok)
            .flatten()
            .is_some()
    };
    // Supervisors prune once a minute.
    c.step_ticks(61 * 60);
    assert!(
        c.settle(Duration::from_secs(10), |c| !has(c, 901)),
        "expired checkpoint pruned"
    );
    assert!(has(&c, 902), "a restorable checkpoint stays");
}

/// Regression: a room that panicked while frozen for its drain handoff was rebuilt as a
/// fresh, joinable room that knew nothing of the handoff: it never stored its freeze capture
/// nor closed restorable, so the player service kept it "moving" and every rejoin failed
/// (`503 room_moving`) until the server finally went away. The rebuilt room now continues the
/// handoff.
#[test]
fn a_room_crash_during_its_drain_handoff_still_hands_it_off() {
    use space3d_replication::server::NetServer;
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
    // The room panics on the first tick after its clients were sent away: while frozen, before
    // the room ever sees its freeze capture stored.
    c.room_mut(room)
        .unwrap()
        .add_system(space3d_core::Stage::Update, |ctx| {
            if ctx.resources.expect::<NetServer>().clients().is_empty() {
                panic!("cluster test: injected panic while frozen");
            }
        });
    let (status, _) = admin(&c, &host, "POST", "/admin/v1/drain", None, true);
    assert_eq!(status, 202);
    assert!(c.run_until(600, |c| failed_with(c, ca, DisconnectCode::ServerShutdown)));
    assert!(c.run_until(60, |c| c.room_crashes() == 1), "the frozen room crashed");
    let api = c.api(&alice);
    let rejoin = std::thread::spawn(move || api.rejoin().block());
    assert!(
        run_until_bg(&mut c, 1500, |_| rejoin.is_finished()),
        "the rejoin is answered once the rebuilt room finished the handoff"
    );
    let target = rejoin
        .join()
        .unwrap()
        .expect("task")
        .expect("rejoin")
        .expect("restorable");
    assert_ne!(target.server_id, host, "restored on another server");
    c.reconnect(ca, &target);
    assert!(c.run_until(600, |c| c.client_net(ca).is_connected()));
    assert_eq!(pawn_health(c.room(room).unwrap(), player(&alice)), Some(42));
}
