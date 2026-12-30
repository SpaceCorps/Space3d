//! What game servers hear of a deletion: the player is removed and their join tickets are refused, also by a server
//! that was cut off from the player service then, however long that lasted. A kick by the operator is no such thing.

use crate::harness::{Ps, call, secrets};
use crate::room::{Game, Protocol};
use serde::Deserialize;
use space3d_db::Db;
use space3d_net::{Http, Method, WsClient, WsConfig, WsEventKind};
use space3d_replication::PlayerId;
use space3d_replication::api::{Assignment, SessionTokens};
use space3d_replication::client::{ConnectionState, FailReason};
use space3d_replication::harness::ClientHandle;
use space3d_replication::protocol::handshake::{DisconnectCode, RejectCode};
use space3d_replication::services::DeviceCredentials;
use space3d_server::clock::UnixClock;
use space3d_server::gs::fleet::{Capacity, FleetDown, FleetUp, MAX_FLEET_MESSAGE, ServerRegistration};
use space3d_server::security::bans::Ban;
use space3d_server::security::deleted::{DeletedAccount, DeletedList};
use space3d_server::testing::{TEST_ADMIN_TOKEN, TestCluster, TestClusterConfig};
use std::time::{Duration, Instant};

/// How long a join ticket lasts in [`cluster`].
const TICKET_TTL: Duration = Duration::from_secs(5);

fn cluster() -> TestCluster {
    let mut config = TestClusterConfig::default();
    config.server.player_service.join_ticket_ttl = TICKET_TTL;
    TestCluster::new(Game, config)
}

/// A client in the room that quick play finds for `player`, and the id of that room's server.
fn play(c: &mut TestCluster, player: &SessionTokens) -> (ClientHandle, String) {
    let assignment = c.quick_play(player, "duel").expect("quick play");
    let client = c.connect(&assignment, |app| {
        app.add_plugin(Protocol);
    });
    assert!(c.run_until(600, |c| c.client_net(client).is_connected()));
    (client, assignment.server_id)
}

/// `DELETE /v1/me`.
fn delete(c: &TestCluster, player: &SessionTokens) {
    let url = format!("{}/v1/me", c.player_service_url());
    let (status, body) = call(&Http::new(), Method::DELETE, url, Some(&player.access_token), None);
    assert_eq!(status, 204, "{body}");
}

fn kicked(c: &TestCluster, client: ClientHandle) -> bool {
    matches!(
        c.client_net(client).state(),
        ConnectionState::Failed(FailReason::Disconnected(DisconnectCode::Kicked, _))
    )
}

/// The ticket of `assignment` is refused as one of a deleted account.
fn assert_ticket_refused(c: &mut TestCluster, assignment: &Assignment) {
    let client = c.connect(assignment, |app| {
        app.add_plugin(Protocol);
    });
    assert!(c.run_until(600, |c| c.client_net(client).is_connected()
        || matches!(c.client_net(client).state(), ConnectionState::Failed(_))));
    match c.client_net(client).state() {
        ConnectionState::Failed(FailReason::Rejected(refused)) => {
            assert_eq!(refused.code, RejectCode::BadTicket, "{refused:?}");
            assert_eq!(refused.message, "account deleted");
        }
        other => panic!("the ticket was to be refused: {other:?}"),
    }
}

#[test]
fn a_join_ticket_made_before_the_deletion_is_refused() {
    let mut c = cluster();
    let alice = c.guest("alice");
    let assignment = c.quick_play(&alice, "duel").expect("quick play");
    delete(&c, &alice);
    // The game server hears of it.
    c.step_ticks(30);
    assert_ticket_refused(&mut c, &assignment);
}

/// The server does not hear the kick: the link loses it. When it registers again it is told of the account.
#[test]
fn a_game_server_that_missed_the_deletion_refuses_its_tickets_once_it_registers_again() {
    let mut c = cluster();
    let alice = c.guest("alice");
    let assignment = c.quick_play(&alice, "duel").expect("quick play");

    c.set_fleet_swallow(&assignment.server_id, true);
    delete(&c, &alice);
    c.step_ticks(30);
    c.set_fleet_swallow(&assignment.server_id, false);
    c.player_service()
        .send_fleet(&assignment.server_id, FleetDown::Reregister);
    c.step_ticks(60);
    assert_ticket_refused(&mut c, &assignment);
}

/// The server hears nothing until long after the tickets made before the deletion have run out: its heartbeat still
/// says that it seats the player, and it is told to remove them.
#[test]
fn a_game_server_that_missed_the_deletion_removes_the_player_however_long_after() {
    let mut c = cluster();
    let alice = c.guest("alice");
    let (client, server) = play(&mut c, &alice);

    c.set_fleet_swallow(&server, true);
    delete(&c, &alice);
    // Three times as long as game servers are told of the account.
    let long_after = (TICKET_TTL + Duration::from_secs(10)) * 3;
    c.step_ticks(long_after.as_secs() * 60);
    assert!(c.client_net(client).is_connected(), "the server did not hear of it");

    c.set_fleet_swallow(&server, false);
    assert!(
        c.run_until(600, |c| kicked(c, client)),
        "{:?}",
        c.client_net(client).state()
    );
}

/// However many accounts were deleted a moment ago, a server that registers gets an answer that the fleet link carries:
/// it is told of the newest.
#[test]
fn a_flood_of_deletions_does_not_stop_a_game_server_from_registering() {
    let mut ps = Ps::start(&Db::open_in_memory());
    let service = ps.service();
    let now = ps.clock.now_ms();
    // More than 16 MiB of them.
    let flood = (1..=400_000).map(|i| DeletedAccount {
        player: PlayerId(i),
        until_ms: now + 60_000 + i as i64,
    });
    service.deleted.add(flood, now);

    let url = format!("{}/internal/v1/fleet", ps.url.replacen("http", "ws", 1));
    let config = WsConfig::default()
        .max_message_size(MAX_FLEET_MESSAGE)
        .header("authorization", "Bearer fleet");
    let link = WsClient::connect_with(url, config);
    let register = FleetUp::Register(ServerRegistration {
        token: "fleet".into(),
        server_id: "gs-test".into(),
        region: String::new(),
        public_url: "ws://127.0.0.1:1/play".into(),
        game_id: String::new(),
        build: String::new(),
        protocol: 0,
        schema_hash: 0,
        capacity: Capacity {
            max_rooms: 1,
            max_players: 1,
        },
        modes: Vec::new(),
    });
    link.send(serde_json::to_string(&register).unwrap()).unwrap();

    let end = Instant::now() + Duration::from_secs(60);
    let answer = loop {
        // The service's supervisor answers.
        ps.app.update(Duration::from_millis(10));
        match link.poll_event() {
            Some(WsEventKind::Message(message)) => break message,
            Some(WsEventKind::Closed { reason, .. }) => panic!("the link closed: {reason}"),
            _ => std::thread::sleep(Duration::from_millis(10)),
        }
        assert!(Instant::now() < end, "no answer to the registration");
    };
    let text = answer.as_text().expect("text");
    let Ok(FleetDown::Registered { deleted, .. }) = serde_json::from_str(text) else {
        panic!("not the answer to a registration");
    };
    assert_eq!(deleted.len(), 100_000);
    assert!(
        deleted.iter().all(|account| account.player.0 > 300_000),
        "the newest are told of"
    );
}

/// The list that game servers are told of is read from the database again, but not for a deletion long past.
#[test]
fn a_restarted_player_service_still_tells_of_the_deletion() {
    let (db, secrets) = (Db::open_in_memory(), secrets());
    let ps = Ps::start_with(&db, secrets.clone());
    let tokens = ps.guest(&DeviceCredentials::generate(), "alice").session().unwrap();
    assert_eq!(ps.public(Method::DELETE, "/v1/me", Some(&tokens.access_token)).0, 204);
    // How long game servers are told of it: a join ticket's time and some more.
    let tickets = ps.service().config.player_service.join_ticket_ttl.as_millis() as i64 + 10_000;
    drop(ps);

    let ps = Ps::start_with(&db, secrets.clone());
    let now = ps.clock.now_ms();
    let told = ps.service().deleted.snapshot(now);
    assert_eq!(
        told.iter().map(|a| a.player).collect::<Vec<_>>(),
        [tokens.profile.player_id]
    );
    assert!(told[0].until_ms <= now + tickets, "{told:?}");
    drop(ps);

    // Deleted longer ago than a server is told of.
    db.with_connection(move |c| {
        Ok(c.execute(
            "UPDATE deleted_accounts SET deleted_ms = deleted_ms - ?1",
            [tickets + 60_000],
        )?)
    })
    .block()
    .expect("task")
    .expect("the database");
    let ps = Ps::start_with(&db, secrets);
    assert!(ps.service().deleted.snapshot(ps.clock.now_ms()).is_empty());
}

#[test]
fn a_player_kicked_by_the_operator_joins_again() {
    let mut c = cluster();
    let alice = c.guest("alice");
    let (client, _) = play(&mut c, &alice);

    let kick = format!(
        "{}/admin/v1/players/{}/kick",
        c.admin_url("ps"),
        alice.profile.player_id
    );
    let (status, body) = call(&Http::new(), Method::POST, kick, Some(TEST_ADMIN_TOKEN), None);
    assert_eq!(status, 202, "{body}");
    assert!(c.run_until(600, |c| kicked(c, client)));
    play(&mut c, &alice);
}

/// The messages of a player service that does not know of deletions are read, and an operator's kick is written as it
/// was, so that a game server that does not know of them reads what is written.
#[test]
fn a_kick_and_a_registration_without_deletions_still_parse() {
    let player = PlayerId(0xa1);
    let kick: FleetDown = serde_json::from_str(r#"{"Kick":{"player":"00000000000000a1","reason":"bye"}}"#).unwrap();
    let admin = FleetDown::Kick {
        player,
        reason: "bye".into(),
        refuse_until_ms: None,
    };
    assert_eq!(kick, admin);
    let written = serde_json::to_string(&admin).unwrap();
    assert!(!written.contains("refuse_until_ms"), "{written}");

    let registered: FleetDown = serde_json::from_str(r#"{"Registered":{"lease_ttl_ms":10000,"bans":[]}}"#).unwrap();
    let none = FleetDown::Registered {
        lease_ttl_ms: 10_000,
        bans: Vec::new(),
        deleted: Vec::new(),
    };
    assert_eq!(registered, none);

    // What the new player service writes, the old game server reads.
    #[derive(Debug, Deserialize)]
    #[allow(dead_code)]
    enum Before {
        Kick { player: PlayerId, reason: String },
        Registered { lease_ttl_ms: u64, bans: Vec<Ban> },
    }
    let account = DeletedAccount { player, until_ms: 1 };
    for message in [
        FleetDown::Kick {
            player,
            reason: "account deleted".into(),
            refuse_until_ms: Some(account.until_ms),
        },
        FleetDown::Registered {
            lease_ttl_ms: 10_000,
            bans: Vec::new(),
            deleted: vec![account],
        },
    ] {
        let written = serde_json::to_string(&message).unwrap();
        serde_json::from_str::<Before>(&written).unwrap_or_else(|e| panic!("{written}: {e}"));
    }
}

#[test]
fn a_deleted_account_is_refused_until_its_time() {
    let list = DeletedList::default();
    let (alice, bob) = (PlayerId(1), PlayerId(2));
    let account = |player, until_ms| DeletedAccount { player, until_ms };
    let seen = list.generation();
    // Past already: nothing to keep.
    list.add([account(alice, 500)], 1_000);
    assert!(!list.refuses(alice, 0) && list.snapshot(0).is_empty());
    assert_eq!(list.generation(), seen);

    list.add([account(alice, 5_000)], 1_000);
    assert_ne!(list.generation(), seen);
    assert!(list.refuses(alice, 4_999) && !list.refuses(alice, 5_000) && !list.refuses(bob, 0));
    // The longer time stays.
    list.add([account(alice, 3_000)], 1_000);
    assert!(list.refuses(alice, 4_999));
    // One added later forgets those whose time is past.
    list.add([account(bob, 9_000)], 6_000);
    assert_eq!(list.snapshot(0), [account(bob, 9_000)]);
}
