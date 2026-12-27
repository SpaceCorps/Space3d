use super::*;

/// Regression (split brain): a game server whose fleet link was cut for longer than its lease
/// keeps running its rooms, so a player who rejoined meanwhile got the room restored on another
/// server — and once the link healed, the stale copy kept running forever (its heartbeats even
/// flipped the room's entry back and forth). The player service now closes the stale copy
/// (`RoomSuperseded`) as soon as its server is heard from again, and its players rejoin the
/// live one.
#[test]
fn a_partitioned_server_closes_its_stale_copy_of_a_restored_room() {
    let mut c = cluster(2);
    let alice = c.guest("alice");
    let bob = c.guest("bob");
    let (ca, cb, room) = connected_pair(&mut c, &alice, &bob);
    let stale = c.room_server(room).unwrap().to_owned();
    send(&mut c, cb, &SetHealth(7));
    assert!(c.run_until(120, |c| pawn_health(c.room(room).unwrap(), player(&bob)) == Some(7)));
    let set_at = c.unix_clock_ms();
    let stored = c.run_until(600, |c| {
        c.player_service()
            .store
            .get_checkpoint(room)
            .block()
            .unwrap()
            .unwrap()
            .is_some_and(|(saved, _)| saved > set_at)
    });
    assert!(stored, "checkpoint stored");

    c.set_fleet_outage(&stale, true);
    let lease = c.player_service().config.fleet.lease_ttl;
    let dead = c.run_until((lease.as_secs_f64() * 60.0) as u64 + 180, |c| {
        c.player_service()
            .fleet
            .lock()
            .server(&stale)
            .is_none_or(|s| s.state == ServerState::Dead)
    });
    assert!(dead, "lease expired");
    assert!(
        c.rooms_of(&stale).contains(&room),
        "the partitioned server still runs the room"
    );
    // Bob's client restarted: the player service restores the room elsewhere.
    let moved = c.rejoin(&bob).unwrap().expect("restorable");
    assert_ne!(moved.server_id, stale);
    c.reconnect(cb, &moved);
    assert!(c.run_until(600, |c| c.client_net(cb).is_connected()));
    // Alice plays on in the stale copy until the partition heals.
    send(&mut c, ca, &SetHealth(55));
    c.step_ticks(60);
    c.set_fleet_outage(&stale, false);
    let closed = c.run_until(600, |c| !c.rooms_of(&stale).contains(&room));
    assert!(closed, "the stale copy was closed");
    assert!(
        c.run_until(120, |c| failed_with(c, ca, DisconnectCode::ServerShutdown)),
        "{:?}",
        c.client_net(ca).state()
    );
    let fleet = c.player_service().fleet.lock().room(room).cloned().unwrap();
    assert_eq!(fleet.server, moved.server_id, "the entry stays with the live copy");
    let back = c.run_until(600, |c| {
        c.player_service()
            .fleet
            .lock()
            .server(&stale)
            .is_some_and(|s| s.state == ServerState::Ready)
    });
    assert!(back, "the partitioned server registered again");
    let a = c.rejoin(&alice).unwrap().expect("rejoin");
    assert_eq!((a.room_id, a.server_id.as_str()), (room, moved.server_id.as_str()));
    c.reconnect(ca, &a);
    let one = c.run_until(600, |c| {
        c.client_net(ca).is_connected()
            && healths(c.client(ca)) == healths(c.client(cb))
            && healths(c.client(ca)).len() == 2
    });
    assert!(one, "{:?} vs {:?}", healths(c.client(ca)), healths(c.client(cb)));
    assert_eq!(c.rooms_of(&stale), Vec::<RoomId>::new());
}

/// Regression (split brain): the stale copy's match result, scores and player data sat in its
/// durable outbox during the partition and were applied when the link healed, next to the live
/// copy's — Elo applied twice with opposite winners, both players credited a win, the stale
/// copy's progress written. What a stale copy did after the point the live copy was restored
/// from is now dropped (its ops are acknowledged, not applied).
#[test]
fn a_stale_copy_s_results_are_dropped_when_the_partition_heals() {
    let mut c = cluster(2);
    let alice = c.guest("alice");
    let bob = c.guest("bob");
    let (ca, cb, room) = connected_pair(&mut c, &alice, &bob);
    let stale = c.room_server(room).unwrap().to_owned();
    let stored = c.run_until(600, |c| {
        c.player_service()
            .store
            .get_checkpoint(room)
            .block()
            .and_then(Result::ok)
            .flatten()
            .is_some()
    });
    assert!(stored, "a restore point");
    c.set_fleet_outage(&stale, true);
    let lease = c.player_service().config.fleet.lease_ttl;
    let dead = c.run_until((lease.as_secs_f64() * 60.0) as u64 + 180, |c| {
        c.player_service()
            .fleet
            .lock()
            .server(&stale)
            .is_none_or(|s| s.state == ServerState::Dead)
    });
    assert!(dead, "lease expired");
    let moved = c.rejoin(&bob).unwrap().expect("restorable");
    assert_ne!(moved.server_id, stale);
    c.reconnect(cb, &moved);
    assert!(c.run_until(600, |c| c.client_net(cb).is_connected()));
    // Stale copy: alice "wins" (result, score and progress wait in its outbox).
    send(&mut c, ca, &Finish);
    c.step_ticks(60);
    // Live copy: bob wins.
    send(&mut c, cb, &Finish);
    let board = |c: &TestCluster| {
        let mut rows: Vec<(PlayerId, i64)> = c
            .api(&alice)
            .leaderboard("wins", 10)
            .block()
            .unwrap()
            .unwrap()
            .into_iter()
            .map(|r| (r.player_id, r.score))
            .collect();
        rows.sort();
        rows
    };
    let bob_won = run_until_bg(&mut c, 600, |c| board(c) == vec![(player(&bob), 1)]);
    assert!(bob_won, "{:?}", board(&c));
    let rating = |c: &TestCluster, t: &SessionTokens| c.api(t).me().block().unwrap().unwrap().rating;
    let before = (rating(&c, &alice), rating(&c, &bob));
    assert!(before.1 > before.0, "bob won once: {before:?}");
    // The partition heals: the stale copy is closed and its outbox replayed.
    c.set_fleet_outage(&stale, false);
    assert!(
        c.run_until(600, |c| !c.rooms_of(&stale).contains(&room)),
        "stale copy closed"
    );
    let pending = c
        .game_server(&stale)
        .unwrap()
        .rooms
        .env()
        .metrics
        .outbox_pending
        .clone();
    let flushed = run_until_bg(&mut c, 1_800, |_| pending.get() == 0.0);
    assert!(
        flushed,
        "the stale copy's ops were answered ({} pending)",
        pending.get()
    );
    c.step_ticks(60);
    let _ = c.settle(Duration::from_millis(500), |_| false);
    assert_eq!(board(&c), vec![(player(&bob), 1)], "one win, bob's");
    assert_eq!((rating(&c, &alice), rating(&c, &bob)), before, "Elo applied once");
    assert!(
        c.api(&alice).get_data("progress").block().unwrap().is_err(),
        "the stale copy's progress write was dropped"
    );
}

/// Regression (split brain): a stale copy of a room — left running behind a fleet partition
/// after the room was restored elsewhere — that closed normally (its match ended, it emptied)
/// deleted the stored checkpoint, which by then was the live copy's. Deletes now only remove
/// a checkpoint of the deleting copy's epoch or older.
#[test]
fn a_stale_copy_closing_during_a_partition_keeps_the_live_copy_s_checkpoint() {
    use space3d_server::gs::rooms::RoomCommand;
    let stored_epoch = |c: &TestCluster, room: RoomId| {
        c.player_service()
            .store
            .get_checkpoint(room)
            .block()
            .unwrap()
            .unwrap()
            .map(|(_, bytes)| Checkpoint::peek(&bytes).unwrap().1.epoch)
    };
    let mut c = cluster(2);
    let alice = c.guest("alice");
    let bob = c.guest("bob");
    let (_ca, cb, room) = connected_pair(&mut c, &alice, &bob);
    let stale = c.room_server(room).unwrap().to_owned();
    assert!(
        c.run_until(600, |c| stored_epoch(c, room).is_some()),
        "checkpoint stored"
    );
    let stale_epoch = stored_epoch(&c, room).unwrap();

    c.set_fleet_outage(&stale, true);
    let lease = c.player_service().config.fleet.lease_ttl;
    let dead = c.run_until((lease.as_secs_f64() * 60.0) as u64 + 180, |c| {
        c.player_service()
            .fleet
            .lock()
            .server(&stale)
            .is_none_or(|s| s.state == ServerState::Dead)
    });
    assert!(dead, "lease expired");
    let moved = c.rejoin(&bob).unwrap().expect("restorable");
    assert_ne!(moved.server_id, stale);
    c.reconnect(cb, &moved);
    assert!(c.run_until(600, |c| c.client_net(cb).is_connected()));
    let live = run_until_bg(&mut c, 900, |c| stored_epoch(c, room).is_some_and(|e| e > stale_epoch));
    assert!(live, "the live copy stored its own checkpoint");
    let live_epoch = stored_epoch(&c, room).unwrap();

    // Still partitioned, the stale copy closes normally.
    let handle = c.game_server(&stale).unwrap().rooms.get(room).expect("stale copy");
    handle
        .command(RoomCommand::Close {
            reason: "match over".into(),
        })
        .unwrap();
    assert!(c.run_until(120, |c| !c.rooms_of(&stale).contains(&room)));
    // Deletes run in the background: give them time, then the live copy's checkpoint is there.
    let _ = c.settle(Duration::from_millis(500), |_| false);
    assert_eq!(
        stored_epoch(&c, room),
        Some(live_epoch),
        "the live copy's checkpoint survives the stale copy's close"
    );
}

/// Regression (split brain, follow-up to the stale-copy delete): the epoch fences assume every
/// copy of a room has an epoch of its own, but a crash rebuild bumped the epoch by one just as
/// a restore does. A stale copy at epoch e (behind a fleet partition) that crashed was rebuilt
/// at e + 1 — the epoch of the live copy restored elsewhere from its last stored checkpoint
/// (epoch e). Its checkpoints then replaced the live copy's (same epoch, later capture), and
/// its normal close deleted the live copy's checkpoint (`through_epoch` = e + 1). A restore now
/// starts a new placement of the room (epoch generation) that crash rebuilds of an earlier one
/// never reach.
#[test]
fn a_stale_copy_rebuilt_after_a_crash_never_takes_the_live_copy_s_epoch() {
    use space3d_replication::server::NetServer;
    use space3d_server::gs::rooms::RoomCommand;
    let stored = |c: &TestCluster, room: RoomId| {
        c.player_service()
            .store
            .get_checkpoint(room)
            .block()
            .unwrap()
            .unwrap()
            .map(|(_, bytes)| Checkpoint::from_bytes(&bytes).unwrap())
    };
    let stored_epoch = |c: &TestCluster, room: RoomId| stored(c, room).map(|cp| cp.epoch);
    // The stale copy's state: a pawn at health 55 (the live copy never saw it).
    let holds_55 = |cp: &Checkpoint| {
        let v = postcard::to_stdvec(&55u16).unwrap();
        cp.state
            .entities
            .iter()
            .any(|(_, comps)| comps.iter().any(|(name, bytes)| name == "duel.health" && *bytes == v))
    };
    let mut c = cluster(2);
    let alice = c.guest("alice");
    let bob = c.guest("bob");
    let (ca, cb, room) = connected_pair(&mut c, &alice, &bob);
    let stale = c.room_server(room).unwrap().to_owned();
    assert!(
        c.run_until(600, |c| stored_epoch(c, room).is_some()),
        "checkpoint stored"
    );
    let stale_epoch = stored_epoch(&c, room).unwrap();

    c.set_fleet_outage(&stale, true);
    let lease = c.player_service().config.fleet.lease_ttl;
    let dead = c.run_until((lease.as_secs_f64() * 60.0) as u64 + 180, |c| {
        c.player_service()
            .fleet
            .lock()
            .server(&stale)
            .is_none_or(|s| s.state == ServerState::Dead)
    });
    assert!(dead, "lease expired");
    let moved = c.rejoin(&bob).unwrap().expect("restorable");
    assert_ne!(moved.server_id, stale);
    c.reconnect(cb, &moved);
    assert!(c.run_until(600, |c| c.client_net(cb).is_connected()));
    let live = run_until_bg(&mut c, 900, |c| stored_epoch(c, room).is_some_and(|e| e > stale_epoch));
    assert!(live, "the live copy stored its own checkpoint");
    let live_epoch = stored_epoch(&c, room).unwrap();

    // Alice plays on in the stale copy, which captures that state, then crashes and is rebuilt
    // from it (still partitioned).
    send(&mut c, ca, &SetHealth(55));
    assert!(c.run_until(120, |c| {
        c.room_on(&stale, room)
            .is_some_and(|app| pawn_health(app, player(&alice)) == Some(55))
    }));
    let stale_room = c.game_server(&stale).unwrap().rooms.get(room).expect("stale copy");
    stale_room.command(RoomCommand::Checkpoint).unwrap();
    c.step_ticks(2);
    c.crash_room_on(&stale, room);
    assert!(c.run_until(60, |c| c.room_crashes() == 1), "the stale copy crashed");
    let rebuilt_epoch = c
        .room_on(&stale, room)
        .expect("the stale copy was rebuilt")
        .resources
        .expect::<NetServer>()
        .config()
        .room_epoch;
    assert!(
        rebuilt_epoch > stale_epoch && rebuilt_epoch < live_epoch,
        "rebuilt stale copy at epoch {rebuilt_epoch}: between its own ({stale_epoch}) and the live copy's ({live_epoch})"
    );
    // Its checkpoints never replace the live copy's.
    stale_room.command(RoomCommand::Checkpoint).unwrap();
    c.step_ticks(2);
    let _ = c.settle(Duration::from_millis(500), |_| false);
    let cp = stored(&c, room).expect("stored");
    assert!(
        cp.epoch >= live_epoch && !holds_55(&cp),
        "the stale copy's checkpoint (epoch {}) replaced the live copy's",
        cp.epoch
    );
    // Its normal close keeps the live copy's checkpoint.
    stale_room
        .command(RoomCommand::Close {
            reason: "match over".into(),
        })
        .unwrap();
    assert!(c.run_until(120, |c| !c.rooms_of(&stale).contains(&room)));
    let _ = c.settle(Duration::from_millis(500), |_| false);
    let cp = stored(&c, room);
    assert!(
        cp.as_ref().is_some_and(|cp| cp.epoch >= live_epoch && !holds_55(cp)),
        "the live copy's checkpoint survives the rebuilt stale copy's close: {:?}",
        cp.map(|cp| cp.key())
    );
}
