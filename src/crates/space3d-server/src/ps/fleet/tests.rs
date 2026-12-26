use super::*;
use crate::gs::fleet::Capacity;

fn reg(id: &str, region: &str, cap: u32) -> FleetUp {
    FleetUp::Register(ServerRegistration {
        token: "t".into(),
        server_id: id.into(),
        region: region.into(),
        public_url: format!("ws://{id}/play"),
        game_id: "arena".into(),
        build: "1".into(),
        protocol: 1,
        schema_hash: 42,
        capacity: Capacity {
            max_rooms: 10,
            max_players: cap,
        },
        modes: Vec::new(),
    })
}

fn hb(players: u32, rooms: Vec<RoomStatus>) -> FleetUp {
    FleetUp::Heartbeat(Heartbeat {
        seq: 1,
        players,
        tick_p99_us: 1_000,
        draining: false,
        rooms,
    })
}

fn spec(room: u64, mode: &str, max: u16) -> RoomSpec {
    RoomSpec {
        room_id: RoomId(room),
        mode: mode.into(),
        max_players: max,
        ..Default::default()
    }
}

fn reg_schema(id: &str, schema_hash: u64) -> FleetUp {
    let FleetUp::Register(mut r) = reg(id, "eu", 100) else {
        unreachable!()
    };
    r.schema_hash = schema_hash;
    FleetUp::Register(r)
}

/// Two builds in one fleet (a rolling deploy that changed the schema): new rooms, open rooms
/// and restores only go to servers of the matching build.
#[test]
fn allocation_and_restore_respect_the_build() {
    let mut f = FleetRegistry::new(10_000, 60_000);
    f.on_message("old", reg_schema("old", 1), 0);
    f.on_message("new", reg_schema("new", 2), 0);
    // "new" is emptier, but a schema-1 client must land on "old".
    f.on_message("old", hb(80, vec![]), 100);
    f.on_message("new", hb(0, vec![]), 100);
    let s = f.allocate("eu", "arena", 1, 1, 100, 60_000).unwrap();
    assert_eq!(s.registration.server_id, "old");
    let s = f.allocate("eu", "arena", 2, 1, 100, 60_000).unwrap();
    assert_eq!(s.registration.server_id, "new");
    assert!(
        f.allocate("eu", "arena", 3, 1, 100, 60_000).is_none(),
        "no server of that build"
    );
    // Rooms remember the build of the server that created them.
    f.note_room(&spec(7, "ffa", 8), "old", 100);
    assert_eq!(f.room(RoomId(7)).unwrap().build, Build::new("arena", 1));
    // Quick play finds the open room only for its own build.
    assert!(
        f.open_room_for("ffa", &Build::new("arena", 2), 1, 100, 60_000)
            .is_none()
    );
    assert!(
        f.open_room_for("ffa", &Build::new("arena", 1), 1, 100, 60_000)
            .is_some()
    );
    // Restore target for an orphaned schema-1 room: never the (emptier) schema-2 server.
    let b = f.room(RoomId(7)).unwrap().build.clone();
    f.on_message("old2", reg_schema("old2", 1), 200);
    f.on_message("old2", hb(90, vec![]), 200);
    let target = f.allocate("eu", &b.game_id, b.schema_hash, 8, 200, 60_000).unwrap();
    assert_ne!(target.registration.server_id, "new");
}

#[test]
fn register_heartbeat_allocate_least_loaded() {
    let mut f = FleetRegistry::new(10_000, 60_000);
    let eff = f.on_message("gs-1", reg("gs-1", "eu", 100), 0);
    assert!(matches!(
        &eff[0],
        FleetEffect::Send {
            msg: FleetDown::Registered {
                lease_ttl_ms: 10_000,
                ..
            },
            ..
        }
    ));
    f.on_message("gs-2", reg("gs-2", "eu", 100), 0);
    f.on_message("gs-3", reg("gs-3", "us", 100), 0);
    f.on_message("gs-1", hb(50, vec![]), 100);
    f.on_message("gs-2", hb(10, vec![]), 100);
    let s = f.allocate("eu", "arena", 42, 2, 100, 60_000).unwrap();
    assert_eq!(s.registration.server_id, "gs-2");
    assert_eq!(f.server("gs-2").unwrap().reserved, 2);
    assert!(f.allocate("eu", "other-game", 0, 2, 100, 60_000).is_none());
    assert!(
        f.allocate("eu", "arena", 7, 2, 100, 60_000).is_none(),
        "schema mismatch"
    );
    assert!(
        f.allocate("ap", "", 0, 2, 100, 60_000).is_some(),
        "no server in the region: falls back to any region"
    );
    // Reservations expire.
    f.sweep(70_000, 1_000_000);
    assert_eq!(f.server("gs-2").unwrap().reserved, 0);
    // Draining servers are skipped.
    f.on_message(
        "gs-3",
        FleetUp::Heartbeat(Heartbeat {
            draining: true,
            ..Default::default()
        }),
        100,
    );
    assert!(f.allocate("us", "", 0, 1, 100, 1).unwrap().registration.region != "us");
}

#[test]
fn quick_play_never_oversubscribes_a_room_between_heartbeats() {
    let mut f = FleetRegistry::new(10_000, 60_000);
    f.on_message("gs-1", reg("gs-1", "eu", 100), 0);
    // `allocate_room`: a server-wide reservation for the first player, bound to the room.
    f.allocate("eu", "", 0, 1, 0, 60_000).unwrap();
    f.note_room(&spec(9, "ffa", 3), "gs-1", 0);
    assert!(f.open_room("ffa", 1, 0, 60_000).is_some(), "2nd seat");
    assert!(f.open_room("ffa", 1, 0, 60_000).is_some(), "3rd seat");
    assert!(
        f.open_room("ffa", 1, 0, 60_000).is_none(),
        "the first ticket's seat counts"
    );
    // Everyone joins before the next heartbeat: seats move from reservations to presence.
    for p in 1..=3 {
        f.on_message(
            "gs-1",
            FleetUp::PlayerJoined {
                room_id: RoomId(9),
                player: PlayerId(p),
            },
            10,
        );
    }
    assert_eq!(f.server("gs-1").unwrap().reserved, 0);
    assert_eq!(f.server("gs-1").unwrap().present, 3);
    assert_eq!(f.server("gs-1").unwrap().free_seats(), 97);
    assert!(f.open_room("ffa", 1, 10, 60_000).is_none(), "full per presence");
    // A resume of a present player is not a new seat; a leave frees one.
    f.on_message(
        "gs-1",
        FleetUp::PlayerJoined {
            room_id: RoomId(9),
            player: PlayerId(2),
        },
        20,
    );
    assert_eq!(f.server("gs-1").unwrap().present, 3);
    f.on_message(
        "gs-1",
        FleetUp::PlayerLeft {
            room_id: RoomId(9),
            player: PlayerId(3),
        },
        30,
    );
    assert!(f.open_room("ffa", 1, 30, 60_000).is_some());
}

#[test]
fn leases_expire_and_rooms_orphan() {
    let mut f = FleetRegistry::new(10_000, 60_000);
    f.on_message("gs-1", reg("gs-1", "eu", 100), 0);
    f.on_message(
        "gs-1",
        FleetUp::RoomOpened {
            room_id: RoomId(5),
            spec: spec(5, "duel", 2),
        },
        0,
    );
    f.on_message(
        "gs-1",
        hb(
            1,
            vec![RoomStatus {
                room_id: RoomId(5),
                mode: "duel".into(),
                players: 1,
                max_players: 2,
                joinable: true,
                player_ids: vec![PlayerId(7)],
                ..Default::default()
            }],
        ),
        1_000,
    );
    assert_eq!(f.room_of(PlayerId(7)), Some((RoomId(5), "gs-1".into())));
    assert!(f.sweep(5_000, 10_000).is_empty());
    let eff = f.sweep(12_000, 10_000);
    assert_eq!(eff, vec![FleetEffect::Orphaned { rooms: vec![RoomId(5)] }]);
    assert_eq!(f.server("gs-1").unwrap().state, ServerState::Dead);
    assert!(f.room(RoomId(5)).unwrap().orphaned);
    assert!(f.allocate("eu", "", 0, 1, 12_000, 1).is_none());
    // Rejoin: a new server takes the room over.
    f.on_message("gs-2", reg("gs-2", "eu", 100), 13_000);
    let s = f.allocate("eu", "", 0, 1, 13_000, 60_000).unwrap();
    f.reassign(RoomId(5), &s.registration.server_id, 13_000);
    assert_eq!(f.room_of(PlayerId(7)), Some((RoomId(5), "gs-2".into())));
    // Orphans are forgotten after the retention time.
    f.sweep(200_000, 1_000_000_000);
    assert!(
        f.room(RoomId(5)).is_none(),
        "never reported by gs-2: pending entry expired"
    );
}

/// Regression (split brain): after a fleet-link partition longer than the lease, the
/// stale copy's heartbeats flipped the room's entry back to it; it was never closed, and a
/// forgotten server's heartbeats were ignored forever.
#[test]
fn a_stale_copy_is_superseded_and_never_takes_the_room_back() {
    let status = |player: u64| RoomStatus {
        room_id: RoomId(1),
        mode: "duel".into(),
        players: 1,
        max_players: 2,
        player_ids: vec![PlayerId(player)],
        ..Default::default()
    };
    let superseded = |effects: &[FleetEffect], server: &str| {
        effects.iter().any(|e| {
            matches!(e, FleetEffect::Send { server: s, msg: FleetDown::RoomSuperseded { room_id } }
                if s == server && *room_id == RoomId(1))
        })
    };
    let mut f = FleetRegistry::new(10_000, 300_000);
    f.on_message("gs-1", reg("gs-1", "eu", 100), 0);
    f.on_message("gs-2", reg("gs-2", "eu", 100), 0);
    f.note_room(&spec(1, "duel", 2), "gs-1", 0);
    f.on_message("gs-1", hb(2, vec![status(10), status(20)]), 1_000);
    f.on_message("gs-2", hb(0, vec![]), 1_000);
    // gs-1's link is cut: its lease expires, the room is orphaned; a rejoin moves it.
    f.on_message("gs-2", hb(0, vec![]), 11_500);
    f.sweep(11_500, 10_000);
    assert_eq!(f.server("gs-1").unwrap().state, ServerState::Dead);
    f.reassign(RoomId(1), "gs-2", 12_000);
    f.on_message("gs-2", hb(1, vec![status(20)]), 13_000);
    // Still alive: gs-1 reports the room again. Its copy is closed, the entry stays.
    let effects = f.on_message("gs-1", hb(2, vec![status(10)]), 14_000);
    assert!(superseded(&effects, "gs-1"), "{effects:?}");
    assert_eq!(f.room(RoomId(1)).unwrap().server, "gs-2");
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, FleetEffect::Send { server, .. } if server == "gs-2"))
    );
    // Presence and openings from the stale copy are ignored too.
    f.on_message(
        "gs-1",
        FleetUp::PlayerLeft {
            room_id: RoomId(1),
            player: PlayerId(20),
        },
        14_100,
    );
    assert_eq!(f.room_of(PlayerId(20)), Some((RoomId(1), "gs-2".into())));
    let effects = f.on_message(
        "gs-1",
        FleetUp::RoomOpened {
            room_id: RoomId(1),
            spec: spec(1, "duel", 2),
        },
        14_200,
    );
    assert!(superseded(&effects, "gs-1"));
    assert_eq!(f.room(RoomId(1)).unwrap().server, "gs-2");
    // A server forgotten after its lease expired is asked to register again.
    let mut forgotten = FleetRegistry::new(10_000, 300_000);
    let effects = forgotten.on_message("gs-9", hb(0, vec![]), 0);
    assert_eq!(
        effects,
        vec![FleetEffect::Send {
            server: "gs-9".into(),
            msg: FleetDown::Reregister
        }]
    );
}

/// Regression: after a fleet partition, the stale copy's match result, scores and player
/// data were replayed from its outbox when the link healed and applied next to the live
/// copy's (Elo applied twice with opposite winners, stale progress overwriting newer).
/// Ops a copy made after the point the live copy restored from are now dropped (acked).
#[test]
fn ops_of_a_stale_copy_after_the_restore_point_are_dropped() {
    use crate::gs::fleet::OpOrigin;
    use crate::gs::rooms::RoomTick;
    let at = |epoch: u32, tick: u32| RoomTick { epoch, tick };
    let score = |op: &str, origin: Option<OpOrigin>| FleetUp::SubmitScore {
        op_id: op.into(),
        board: "wins".into(),
        player: PlayerId(10),
        score: 1,
        origin,
    };
    let from = |epoch: u32, tick: u32| {
        Some(OpOrigin {
            room_id: RoomId(1),
            at: at(epoch, tick),
        })
    };
    let applied = |effects: &[FleetEffect]| matches!(effects, [FleetEffect::Apply { .. }]);
    let acked_only = |effects: &[FleetEffect], op: &str| matches!(effects, [FleetEffect::Send { msg: FleetDown::Ack { op_id }, .. }] if op_id == op);
    let status = |origin: RoomOrigin| RoomStatus {
        room_id: RoomId(1),
        mode: "duel".into(),
        players: 1,
        max_players: 2,
        player_ids: vec![PlayerId(20)],
        origin,
        ..Default::default()
    };
    let mut f = FleetRegistry::new(10_000, 300_000);
    f.on_message("gs-1", reg("gs-1", "eu", 100), 0);
    f.on_message("gs-2", reg("gs-2", "eu", 100), 0);
    f.note_room(&spec(1, "duel", 2), "gs-1", 0);
    f.on_message("gs-1", hb(2, vec![status(RoomOrigin::Fresh)]), 1_000);
    // Not moved: everything applies.
    assert!(applied(&f.on_message("gs-1", score("a", from(1, 500)), 1_100)));
    f.on_message("gs-2", hb(0, vec![]), 11_500);
    f.sweep(11_500, 10_000);
    f.reassign(RoomId(1), "gs-2", 12_000);
    // The live copy has not reported its restore point yet: the stale copy's ops wait.
    assert_eq!(f.on_message("gs-1", score("b", from(1, 900)), 12_100), Vec::new());
    f.on_message("gs-2", hb(1, vec![status(RoomOrigin::Restored(at(1, 700)))]), 13_000);
    // Made before the restore point: part of the live history. After: dropped, acked.
    assert!(applied(&f.on_message("gs-1", score("c", from(1, 650)), 13_100)));
    assert!(applied(&f.on_message("gs-1", score("d", from(1, 700)), 13_100)));
    assert!(acked_only(&f.on_message("gs-1", score("b", from(1, 900)), 13_200), "b"));
    // The live copy's own ops, and ops without an origin (older servers), apply.
    assert!(applied(&f.on_message("gs-2", score("e", from(2, 710)), 13_300)));
    assert!(applied(&f.on_message("gs-1", score("f", None), 13_300)));
    // The fence outlives the room entry (a stale outbox may replay much later).
    f.on_message(
        "gs-2",
        FleetUp::RoomClosed {
            room_id: RoomId(1),
            reason: "done".into(),
            restorable: false,
        },
        14_000,
    );
    assert!(f.room(RoomId(1)).is_none());
    assert!(acked_only(&f.on_message("gs-1", score("g", from(1, 800)), 15_000), "g"));
    f.sweep(14_000 + FENCE_TTL_MS + 1, 10_000);
    assert!(applied(&f.on_message(
        "gs-1",
        score("h", from(1, 800)),
        14_000 + FENCE_TTL_MS + 2
    )));
    // A move whose target never built the room fences nothing.
    f.note_room(&spec(3, "duel", 2), "gs-1", 20_000);
    f.reassign(RoomId(3), "gs-2", 20_000);
    let late = |op: &str| FleetUp::SubmitScore {
        op_id: op.into(),
        board: "wins".into(),
        player: PlayerId(10),
        score: 1,
        origin: Some(OpOrigin {
            room_id: RoomId(3),
            at: at(1, 5),
        }),
    };
    assert_eq!(f.on_message("gs-1", late("i"), 20_100), Vec::new(), "held");
    f.sweep(20_000 + PENDING_ROOM_TTL_MS + 1, i64::MAX);
    assert!(f.room(RoomId(3)).is_none());
    assert!(applied(&f.on_message(
        "gs-1",
        late("i"),
        20_000 + PENDING_ROOM_TTL_MS + 2
    )));
}

#[test]
fn a_frozen_room_is_moving_until_its_checkpoint_is_stored() {
    let mut f = FleetRegistry::new(10_000, 300_000);
    f.on_message("gs-1", reg("gs-1", "eu", 100), 0);
    f.note_room(&spec(1, "world", 8), "gs-1", 0);
    f.on_message("gs-2", FleetUp::RoomMoving { room_id: RoomId(1) }, 10);
    assert!(!f.room(RoomId(1)).unwrap().moving, "only the host moves its room");
    // The room keeps its clients until this answer.
    let effects = f.on_message("gs-1", FleetUp::RoomMoving { room_id: RoomId(1) }, 20);
    assert_eq!(
        effects,
        vec![FleetEffect::Send {
            server: "gs-1".into(),
            msg: FleetDown::RoomMovingAck { room_id: RoomId(1) }
        }]
    );
    assert!(f.room(RoomId(1)).unwrap().moving);
    assert_eq!(f.moving(RoomId(1), 20), Moving::Yes);
    // A move that never completes is given up on: restore from the last stored checkpoint.
    assert_eq!(f.moving(RoomId(1), 20 + HANDOFF_STALL_MS - 1), Moving::Yes);
    assert_eq!(f.moving(RoomId(1), 20 + HANDOFF_STALL_MS), Moving::Stalled);
    f.on_message(
        "gs-1",
        FleetUp::RoomClosed {
            room_id: RoomId(1),
            reason: "handoff".into(),
            restorable: true,
        },
        30,
    );
    let e = f.room(RoomId(1)).unwrap();
    assert!(e.orphaned && !e.moving);
    assert_eq!(f.moving(RoomId(1), 40), Moving::No, "stored: restore now");
}

/// A draining server's persistent room is moving as soon as the draining heartbeat is in,
/// even before its `RoomMoving` arrives (rejoins must not be sent back to it); a match room
/// on a draining server is not (its rejoins go back to it).
#[test]
fn rooms_that_move_on_drain_are_moving_once_their_server_drains() {
    let status = |id: u64, moves_on_drain: bool| RoomStatus {
        room_id: RoomId(id),
        mode: "world".into(),
        players: 1,
        max_players: 8,
        player_ids: vec![PlayerId(id * 10)],
        moves_on_drain,
        ..Default::default()
    };
    let mut f = FleetRegistry::new(10_000, 300_000);
    f.on_message("gs-1", reg("gs-1", "eu", 100), 0);
    f.on_message("gs-1", hb(2, vec![status(1, true), status(2, false)]), 10);
    assert_eq!(f.moving(RoomId(1), 10), Moving::No);
    let draining = Heartbeat {
        draining: true,
        rooms: vec![status(1, true), status(2, false)],
        ..Default::default()
    };
    f.on_message("gs-1", FleetUp::Heartbeat(draining), 20);
    assert_eq!(f.moving(RoomId(1), 20), Moving::Yes);
    assert_eq!(f.moving(RoomId(2), 20), Moving::No, "a match finishes where it runs");
    // The server is gone: restore now.
    f.sweep(20 + 10_001, 10_000);
    assert_eq!(f.moving(RoomId(1), 20 + 10_001), Moving::No);
}

/// Regression (verifier runs 03/15/21): quick play skipped a persistent room that was
/// moving (its server draining) or waiting to be restored, and opened a second copy of the
/// world next to it for good. Such a room is now found as displaced: moving (wait for the
/// handoff) or restorable (handed off, lost with its server, or its move stalled) — but
/// not a room its server may still list (orphaned by a re-registration until the next
/// heartbeat), a room voided on loss, a full one, another mode or build, or a match room.
#[test]
fn quick_play_finds_a_persistent_room_that_is_on_the_move() {
    let world = |id: u64, players: u16, persistent: bool| {
        let mut s = spec(id, "world", 3);
        s.persistent = persistent;
        (
            s,
            RoomStatus {
                room_id: RoomId(id),
                mode: "world".into(),
                players,
                max_players: 3,
                joinable: true,
                player_ids: (0..u64::from(players)).map(|p| PlayerId(id * 10 + p)).collect(),
                persistent,
                moves_on_drain: persistent,
                ..Default::default()
            },
        )
    };
    let any = Build::default();
    let mut f = FleetRegistry::new(10_000, 300_000);
    f.on_message("gs-1", reg("gs-1", "eu", 100), 0);
    f.on_message("gs-2", reg("gs-2", "eu", 100), 0);
    let (w1, s1) = world(1, 1, true);
    let (m2, s2) = world(2, 1, false);
    f.note_room(&w1, "gs-1", 0);
    f.note_room(&m2, "gs-1", 0);
    f.on_message("gs-1", hb(2, vec![s1.clone(), s2.clone()]), 10);
    assert!(f.open_room_for("world", &any, 1, 10, 60_000).is_some());
    assert_eq!(f.displaced_room_for("world", &any, 1, 10), None, "joinable where it is");
    f.reservations.clear();
    f.recount_reserved();

    // Its server drains: the world moves (before and after its `RoomMoving`), the match
    // room stays where it is.
    let draining = |rooms| {
        FleetUp::Heartbeat(Heartbeat {
            draining: true,
            players: 2,
            rooms,
            ..Default::default()
        })
    };
    f.on_message("gs-1", draining(vec![s1.clone(), s2.clone()]), 20);
    assert!(f.open_room_for("world", &any, 1, 20, 60_000).is_none());
    assert_eq!(
        f.displaced_room_for("world", &any, 1, 20),
        Some((RoomId(1), Displaced::Moving))
    );
    f.on_message("gs-1", FleetUp::RoomMoving { room_id: RoomId(1) }, 30);
    assert_eq!(
        f.displaced_room_for("world", &any, 1, 30),
        Some((RoomId(1), Displaced::Moving))
    );
    // A move that stalled is restored from its last stored checkpoint.
    assert_eq!(
        f.displaced_room_for("world", &any, 1, 30 + HANDOFF_STALL_MS),
        Some((RoomId(1), Displaced::Restorable))
    );
    // Not for another mode, another build, or with no free seat.
    assert_eq!(f.displaced_room_for("zone", &any, 1, 30), None);
    assert_eq!(f.displaced_room_for("world", &Build::new("arena", 7), 1, 30), None);
    assert_eq!(
        f.displaced_room_for("world", &Build::new("arena", 42), 2, 30),
        Some((RoomId(1), Displaced::Moving))
    );
    assert_eq!(f.displaced_room_for("world", &any, 3, 30), None, "full");
    // Handed off: restorable (presence kept).
    f.on_message(
        "gs-1",
        FleetUp::RoomClosed {
            room_id: RoomId(1),
            reason: "handoff".into(),
            restorable: true,
        },
        40,
    );
    assert_eq!(
        f.displaced_room_for("world", &any, 1, 40),
        Some((RoomId(1), Displaced::Restorable))
    );
    assert_eq!(
        f.displaced_room_for("world", &any, 2, 40),
        Some((RoomId(1), Displaced::Restorable))
    );
    assert_eq!(
        f.displaced_room_for("world", &any, 3, 40),
        None,
        "its player comes back"
    );
    // Once restored elsewhere it is an open room again.
    f.reassign(RoomId(1), "gs-2", 50);
    assert_eq!(f.displaced_room_for("world", &any, 1, 50), None);
    assert_eq!(
        f.open_room_for("world", &any, 1, 50, 60_000).unwrap().1.room_id,
        RoomId(1)
    );

    // A server that registers again orphans its rooms until its next heartbeat: they are
    // not restored meanwhile (the link came back, the rooms still run there).
    let (w3, s3) = world(3, 1, true);
    f.note_room(&w3, "gs-2", 60);
    f.on_message("gs-2", hb(1, vec![s3.clone()]), 60);
    f.reservations.clear();
    f.recount_reserved();
    f.on_message("gs-2", reg("gs-2", "eu", 100), 70);
    assert!(f.room(RoomId(3)).unwrap().orphaned);
    assert_eq!(f.displaced_room_for("world", &any, 1, 70), None, "may still run there");
    // Its next heartbeat does not list it (a restarted process): lost, restorable.
    f.on_message("gs-2", hb(0, vec![]), 80);
    assert_eq!(
        f.displaced_room_for("world", &any, 1, 80),
        Some((RoomId(3), Displaced::Restorable))
    );

    // Lost with its server: restorable, unless the game voids it (`RecoveryPolicy::Abandon`).
    let mut f = FleetRegistry::new(10_000, 300_000);
    f.on_message("gs-1", reg("gs-1", "eu", 100), 0);
    let (w4, mut s4) = world(4, 1, true);
    s4.abandon_on_loss = true;
    f.note_room(&w1, "gs-1", 0);
    f.note_room(&w4, "gs-1", 0);
    f.on_message("gs-1", hb(2, vec![s1, s4]), 10);
    f.reservations.clear();
    f.recount_reserved();
    f.sweep(10 + 10_001, 10_000);
    assert!(f.room(RoomId(1)).unwrap().orphaned && f.room(RoomId(4)).unwrap().orphaned);
    assert_eq!(
        f.displaced_room_for("world", &any, 1, 10_020),
        Some((RoomId(1), Displaced::Restorable))
    );
    assert_eq!(f.displaced_room_for("world", &any, 3, 10_020), None);
}

#[test]
fn restart_with_the_same_id_orphans_lost_rooms_but_a_relink_keeps_live_ones() {
    let status = |id: u64, player: u64| RoomStatus {
        room_id: RoomId(id),
        mode: "zone".into(),
        players: 1,
        max_players: 4,
        joinable: true,
        player_ids: vec![PlayerId(player)],
        ..Default::default()
    };
    let mut f = FleetRegistry::new(10_000, 60_000);
    f.on_message("gs-1", reg("gs-1", "eu", 100), 0);
    f.note_room(&spec(1, "zone", 4), "gs-1", 0);
    f.note_room(&spec(2, "zone", 4), "gs-1", 0);
    f.on_message("gs-1", hb(1, vec![status(1, 10), status(2, 20)]), 1_000);
    // Link blip: re-register, then the heartbeat still lists both rooms.
    f.on_message("gs-1", reg("gs-1", "eu", 100), 2_000);
    f.on_message("gs-1", hb(2, vec![status(1, 10), status(2, 20)]), 3_000);
    assert!(!f.room(RoomId(1)).unwrap().orphaned && !f.room(RoomId(2)).unwrap().orphaned);
    // Process restart: re-register, the heartbeat only lists a room created since.
    f.on_message("gs-1", reg("gs-1", "eu", 100), 4_000);
    f.note_room(&spec(3, "zone", 4), "gs-1", 4_000);
    f.on_message("gs-1", hb(1, vec![status(3, 30)]), 5_000);
    assert!(
        f.room(RoomId(1)).unwrap().orphaned,
        "lost room kept for rejoin + restore"
    );
    assert!(f.room(RoomId(2)).unwrap().orphaned);
    assert_eq!(f.room_of(PlayerId(10)), Some((RoomId(1), "gs-1".into())));
    assert!(!f.room(RoomId(3)).unwrap().orphaned);
}

#[test]
fn open_rooms_presence_and_ops() {
    let mut f = FleetRegistry::new(10_000, 60_000);
    f.on_message("gs-1", reg("gs-1", "eu", 100), 0);
    f.note_room(&spec(1, "zone", 3), "gs-1", 0);
    f.note_room(&spec(2, "zone", 3), "gs-1", 0);
    f.on_message(
        "gs-1",
        hb(
            2,
            vec![
                RoomStatus {
                    room_id: RoomId(1),
                    mode: "zone".into(),
                    players: 2,
                    max_players: 3,
                    joinable: true,
                    ..Default::default()
                },
                RoomStatus {
                    room_id: RoomId(2),
                    mode: "zone".into(),
                    players: 0,
                    max_players: 3,
                    joinable: true,
                    ..Default::default()
                },
            ],
        ),
        10,
    );
    let (_, s) = f.open_room("zone", 1, 10, 60_000).unwrap();
    assert_eq!(s.room_id, RoomId(1), "fullest room first");
    let (_, s) = f.open_room("zone", 1, 10, 60_000).unwrap();
    assert_eq!(s.room_id, RoomId(2), "room 1 is now full with the reservation");
    assert!(f.open_room("duel", 1, 10, 60_000).is_none());
    f.on_message(
        "gs-1",
        FleetUp::PlayerJoined {
            room_id: RoomId(2),
            player: PlayerId(3),
        },
        20,
    );
    assert_eq!(f.room_of(PlayerId(3)).unwrap().0, RoomId(2));
    f.on_message(
        "gs-1",
        FleetUp::PlayerLeft {
            room_id: RoomId(2),
            player: PlayerId(3),
        },
        21,
    );
    assert!(f.room_of(PlayerId(3)).is_none());
    let eff = f.on_message(
        "gs-1",
        FleetUp::SubmitScore {
            op_id: "o".into(),
            board: "b".into(),
            player: PlayerId(1),
            score: 1,
            origin: None,
        },
        22,
    );
    assert!(matches!(&eff[0], FleetEffect::Apply { server, .. } if server == "gs-1"));
    f.on_message(
        "gs-1",
        FleetUp::RoomClosed {
            room_id: RoomId(1),
            reason: "done".into(),
            restorable: false,
        },
        23,
    );
    assert!(f.room(RoomId(1)).is_none());
    let (states, free) = f.census();
    assert_eq!(states[&("eu".to_owned(), "ready")], 1);
    assert!(free["eu"] > 0);
}
