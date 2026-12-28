//! What deleting an account removes and keeps, and what is refused afterwards.

use crate::harness::{Ps, count, err, ok, row_id, secrets, stored};
use serde_json::{Value, json};
use space3d_db::{Db, KvStore};
use space3d_net::Method;
use space3d_replication::api::{PutPlayerDataRequest, RegisterRequest};
use space3d_replication::services::{DeviceCredentials, OnlineError};
use space3d_replication::{MatchId, PlayerId, RoomId};
use space3d_server::gs::fleet::DataWrite;
use space3d_server::gs::room::{MatchResult, PlayerResult};
use space3d_server::ps::store::StoreError;

fn write(key: &str) -> Vec<DataWrite> {
    vec![DataWrite {
        key: key.into(),
        value: json!(1),
        expected_version: None,
    }]
}

/// A match that `winner` won against `other`, as a room reports it.
fn duel(id: u64, winner: PlayerId, other: PlayerId) -> MatchResult {
    let player = |player, score, placement| PlayerResult {
        player,
        team: None,
        score,
        placement: Some(placement),
        stats: json!({ "kills": score }),
    };
    MatchResult {
        match_id: MatchId(id),
        room_id: RoomId(1),
        mode: "duel".into(),
        started_ms: 0,
        ended_ms: 0,
        winner_team: None,
        players: vec![player(winner, 2, 1), player(other, 1, 2)],
        scores: vec![("wins".into(), winner, 1), ("wins".into(), other, 1)],
        data: Value::Null,
    }
}

/// How many rows of each kind are about `player`.
fn rows(db: &Db, player: PlayerId) -> [(&'static str, i64); 7] {
    let (id, hex) = (row_id(player), player.to_string());
    [
        ("account", count(db, "SELECT COUNT(*) FROM accounts WHERE id = ?1", id)),
        (
            "sessions",
            count(db, "SELECT COUNT(*) FROM refresh_tokens WHERE account_id = ?1", id),
        ),
        (
            "saved data",
            count(db, "SELECT COUNT(*) FROM player_data WHERE account_id = ?1", id),
        ),
        (
            "matches played",
            count(db, "SELECT COUNT(*) FROM match_players WHERE account_id = ?1", id),
        ),
        (
            "leaderboard rows",
            count(
                db,
                "SELECT COUNT(*) FROM space3d_leaderboard WHERE player = ?1",
                hex.clone(),
            ),
        ),
        (
            "match results",
            count(
                db,
                "SELECT COUNT(*) FROM matches WHERE instr(result, ?1) > 0",
                hex.clone(),
            ),
        ),
        (
            "own writes",
            count(db, "SELECT COUNT(*) FROM applied_ops WHERE instr(op_id, ?1) > 0", hex),
        ),
    ]
}

#[track_caller]
fn assert_nothing_left(db: &Db, player: PlayerId) {
    for (what, n) in rows(db, player) {
        assert_eq!(n, 0, "{what} of the deleted player");
    }
}

#[test]
fn a_deleted_account_is_gone_and_nothing_brings_it_back() {
    let db = Db::open_in_memory();
    let ps = Ps::start(&db);
    let device = DeviceCredentials::generate();
    let alice = ps.guest(&device, "alice");
    let bob = ps.guest(&DeviceCredentials::generate(), "bob");
    let tokens = alice.session().unwrap();
    let alice_id = tokens.profile.player_id;
    let bob_id = bob.session().unwrap().profile.player_id;
    ok(alice.put_data(
        "settings",
        &PutPlayerDataRequest {
            value: json!({ "volume": 3 }),
            expected_version: None,
        },
    ));
    let (store, now) = (ps.service().store.clone(), ps.service().now_ms());
    stored(store.apply_writes("gs:1".into(), alice_id, write("progress"), now)).unwrap();
    stored(store.apply_writes("gs:2".into(), bob_id, write("progress"), now)).unwrap();
    stored(store.apply_match("room:match:1".into(), duel(1, alice_id, bob_id), now)).unwrap();
    for (what, n) in rows(&db, alice_id) {
        assert!(n > 0, "no {what} to delete");
    }

    assert_eq!(ps.public(Method::DELETE, "/v1/me", None).0, 401);
    assert_eq!(ps.public(Method::DELETE, "/v1/me", Some("not-a-token")).0, 401);
    assert_eq!(ps.public(Method::DELETE, "/v1/me", Some(&tokens.access_token)).0, 204);
    // The answer may have been lost on the way: asked again, it is the same.
    assert_eq!(ps.public(Method::DELETE, "/v1/me", Some(&tokens.access_token)).0, 204);

    assert_nothing_left(&db, alice_id);
    let audited = "SELECT COUNT(*) FROM audit_log WHERE action = 'account_delete' AND actor = ?1";
    assert_eq!(count(&db, audited, "player".to_string()), 1);
    // The others' part of the match stays.
    let bobs = "SELECT COUNT(*) FROM match_players WHERE account_id = ?1";
    assert_eq!(count(&db, bobs, row_id(bob_id)), 1);
    let result: String = db
        .blocking()
        .query_one("SELECT result FROM matches", ())
        .unwrap()
        .unwrap();
    let result: Value = serde_json::from_str(&result).unwrap();
    assert_eq!(result["players"].as_array().unwrap().len(), 1);
    assert_eq!(result["players"][0]["player"], bob_id.to_string());
    assert_eq!(result["scores"], json!([["wins", bob_id.to_string(), 1]]));
    assert!(stored(store.leaderboard_rank("wins".into(), bob_id)).unwrap().is_some());
    assert_eq!(
        stored(store.get_data(bob_id, vec!["progress".into()])).unwrap().len(),
        1
    );

    // The tokens count no more.
    assert_eq!(ps.public(Method::GET, "/v1/me", Some(&tokens.access_token)).0, 401);
    assert_eq!(err(alice.refresh()).status(), Some(401));

    // What a room, or a sign-in that was under way, brings for the player afterwards is refused.
    let late = stored(store.apply_writes("gs:3".into(), alice_id, write("progress"), now));
    assert!(matches!(late, Err(StoreError::NotFound)), "{late:?}");
    let late = stored(store.submit_score("gs:4".into(), "wins".into(), alice_id, 9, now));
    assert!(matches!(late, Err(StoreError::NotFound)), "{late:?}");
    let late = stored(store.insert_refresh(alice_id, [7; 16], [7; 32], now + 60_000));
    assert!(matches!(late, Err(StoreError::NotFound)), "{late:?}");
    stored(store.apply_match("room:match:2".into(), duel(2, alice_id, bob_id), now)).unwrap();
    assert_nothing_left(&db, alice_id);
    assert_eq!(count(&db, bobs, row_id(bob_id)), 2);

    // The same device starts anew.
    let again = ps.guest(&device, "alice");
    assert_ne!(again.session().unwrap().profile.player_id, alice_id);
    assert_eq!(err(again.get_data("settings")).status(), Some(404));
}

#[test]
fn an_account_stays_deleted_after_a_restart() {
    let (db, secrets) = (Db::open_in_memory(), secrets());
    let ps = Ps::start_with(&db, secrets.clone());
    let device = DeviceCredentials::generate();
    let tokens = ps.guest(&device, "alice").session().unwrap();
    let bob = ps.guest(&DeviceCredentials::generate(), "bob").session().unwrap();
    assert_eq!(ps.public(Method::DELETE, "/v1/me", Some(&tokens.access_token)).0, 204);
    drop(ps);

    let ps = Ps::start_with(&db, secrets);
    // The service reads the tokens of the one before: bob's still counts, alice's does not.
    assert_eq!(ps.public(Method::GET, "/v1/me", Some(&bob.access_token)).0, 200);
    assert_eq!(ps.public(Method::GET, "/v1/me", Some(&tokens.access_token)).0, 401);
    assert_eq!(ps.public(Method::DELETE, "/v1/me", Some(&tokens.access_token)).0, 204);
    let old = ps.client();
    old.set_session(Some(tokens.clone()));
    assert_eq!(err(old.refresh()).status(), Some(401));
    let again = ps.guest(&device, "alice").session().unwrap();
    assert_ne!(again.profile.player_id, tokens.profile.player_id);
}

#[test]
fn a_password_account_frees_its_name_and_forgets_its_password() {
    let db = Db::open_in_memory();
    let ps = Ps::start(&db);
    let register = RegisterRequest {
        username: "carol".into(),
        password: "correct horse battery".into(),
        display_name: "Carol".into(),
    };
    let client = ps.client();
    ok(client.register(&register));
    let tokens = client.session().unwrap();
    assert_eq!(ps.public(Method::DELETE, "/v1/me", Some(&tokens.access_token)).0, 204);
    let login = ps.client().login_password("carol", "correct horse battery");
    assert_eq!(err(login).status(), Some(401));
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM accounts WHERE username = ?1",
            "carol".to_string()
        ),
        0
    );
    // The name is anyone's again.
    let new = ok(ps.client().register(&register));
    assert_ne!(new.profile.player_id, tokens.profile.player_id);
}

/// What the device keeps as its guest credentials.
fn credentials(device: &KvStore) -> Option<DeviceCredentials> {
    let stored = device.get::<DeviceCredentials>(DeviceCredentials::KEY).block();
    stored.expect("task").expect("read")
}

#[test]
fn the_client_deletes_the_account_and_forgets_the_device() {
    let db = Db::open_in_memory();
    let ps = Ps::start(&db);
    let device = Db::open_in_memory().kv("space3d.device");
    let secret = ok(DeviceCredentials::load_or_create(&device));
    let client = ps.guest(&secret, "alice");
    let id = client.session().unwrap().profile.player_id;

    ok(client.delete_account(Some(&device)));
    assert!(!client.is_logged_in());
    assert_eq!(credentials(&device), None);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM accounts WHERE id = ?1", row_id(id)), 0);
    assert_eq!(err(client.delete_account(Some(&device))), OnlineError::NotLoggedIn);

    // Without the store, what it holds stays.
    let secret = ok(DeviceCredentials::load_or_create(&device));
    let client = ps.guest(&secret, "bob");
    assert_ne!(client.session().unwrap().profile.player_id, id);
    ok(client.delete_account(None));
    assert_eq!(credentials(&device), Some(secret));
}

/// An all-in-one server, as games ship it: the operator finds the account that a player asks about by its name.
#[test]
fn an_operator_finds_an_account_by_name_and_deletes_it() {
    let db = Db::open_in_memory();
    let ps = Ps::start_all_in_one(&db);
    let client = ps.guest(&DeviceCredentials::generate(), "Annika");
    let id = client.session().unwrap().profile.player_id;
    let (status, found) = ps.admin(Method::GET, "/admin/v1/players?q=Ann", None);
    assert_eq!(status, 200, "{found}");
    assert!(found.contains(&id.to_string()), "{found}");
    // Without a prefix it lists who is in a room, as before.
    assert_eq!(ps.admin(Method::GET, "/admin/v1/players", None), (200, "[]".into()));
    assert_eq!(
        ps.admin(Method::DELETE, &format!("/admin/v1/players/{id}"), None).0,
        204
    );
    assert_eq!(
        ps.admin(Method::GET, "/admin/v1/players?q=Ann", None),
        (200, "[]".into())
    );
}

/// A table with a column for a player is one that deletion has to know about.
#[test]
fn every_table_with_a_players_column_is_handled() {
    let db = Db::open_in_memory();
    let _ps = Ps::start(&db);
    let found: Vec<(String, String)> = db
        .blocking()
        .query(
            "SELECT m.name, c.name FROM sqlite_master m JOIN pragma_table_info(m.name) c
             WHERE m.type = 'table' AND c.name IN ('account_id', 'player', 'player_id') ORDER BY m.name",
            (),
        )
        .unwrap();
    let handled = [
        ("bans", "account_id"), // kept
        ("match_players", "account_id"),
        ("player_data", "account_id"),
        ("refresh_tokens", "account_id"),
        ("space3d_leaderboard", "player"),
    ];
    assert_eq!(
        found,
        handled.map(|(table, column)| (table.to_string(), column.to_string())),
        "a new table with a player's data: decide in space3d_server_erasure::erase what deletion does with it, \
         then name it here"
    );
}
