//! What deleting an account removes and keeps, and what is refused afterwards.

use crate::harness::{Ps, count, err, ok, row_id, secrets, stored};
use serde_json::{Value, json};
use space3d_db::{Db, KvStore};
use space3d_net::Method;
use space3d_replication::api::{CreateLobbyRequest, MatchmakeRequest, PutPlayerDataRequest, RegisterRequest};
use space3d_replication::services::{DeviceCredentials, OnlineError};
use space3d_replication::{MatchId, PlayerId, RoomId};
use space3d_server::clock::UnixClock;
use space3d_server::gs::fleet::DataWrite;
use space3d_server::gs::room::{MatchResult, PlayerResult};
use space3d_server::ps::matchmaker::TicketState;
use space3d_server::ps::store::StoreError;
use std::path::Path;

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

    // The tokens count no more, also where the account itself is not asked for.
    for path in ["/v1/me", "/v1/me/data/settings"] {
        assert_eq!(
            ps.public(Method::GET, path, Some(&tokens.access_token)).0,
            401,
            "{path}"
        );
    }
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

    // The same device starts anew, once the tokens of the account count no more.
    ps.outlast_deletions();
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
    for path in ["/v1/me", "/v1/me/data/settings"] {
        assert_eq!(
            ps.public(Method::GET, path, Some(&tokens.access_token)).0,
            401,
            "{path}"
        );
    }
    assert_eq!(ps.public(Method::DELETE, "/v1/me", Some(&tokens.access_token)).0, 204);
    let old = ps.client();
    old.set_session(Some(tokens.clone()));
    assert_eq!(err(old.refresh()).status(), Some(401));
    assert_eq!(
        err(ps.client().login_guest(&device, None)).code(),
        Some("account_deleted")
    );
    ps.outlast_deletions();
    let again = ps.guest(&device, "alice").session().unwrap();
    assert_ne!(again.profile.player_id, tokens.profile.player_id);
}

/// A copy of the game that signs in while its account is being deleted gets no account with the secret, which the
/// deleting copy forgets next: for as long as the access tokens of the account count.
#[test]
fn the_device_of_a_deleted_account_gets_no_new_one_while_its_tokens_count() {
    let db = Db::open_in_memory();
    let ps = Ps::start(&db);
    let device = DeviceCredentials::generate();
    let tokens = ps.guest(&device, "alice").session().unwrap();
    assert_eq!(ps.public(Method::DELETE, "/v1/me", Some(&tokens.access_token)).0, 204);

    let deleted_at = ps.clock.now_ms();
    let session = ps.service().config.player_service.session_ttl.as_millis() as i64;
    let sign_in = || ps.client().login_guest(&device, None).block().expect("task");
    // Until the last access token is refused: its end, and the leeway of the check.
    for after in [0, session / 2, session + 4_000] {
        ps.clock.set_ms(deleted_at + after);
        let refused = sign_in().expect_err("a new account");
        let code = (refused.status(), refused.code());
        assert_eq!(code, (Some(403), Some("account_deleted")), "after {after} ms");
    }
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM accounts WHERE kind = ?1",
            "guest".to_string()
        ),
        0
    );
    // Another device is not held, and this one is free after that.
    ok(ps.client().login_guest(&DeviceCredentials::generate(), None));
    ps.clock.set_ms(deleted_at + session + 6_000);
    let again = sign_in().expect("a new account");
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

/// Deleted is not readable either: SQLite would leave the old bytes in the free space of its pages.
#[test]
fn nothing_of_a_deleted_account_stays_readable_in_the_database_file() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("players.db");
    let db = Db::open(&path);
    let ps = Ps::start(&db);
    let client = ps.guest(&DeviceCredentials::generate(), "Zyxwvutsrqpon");
    ok(client.put_data(
        "settings",
        &PutPlayerDataRequest {
            // Long, so that it has pages of its own.
            value: json!("Mlkjihgfedcba".repeat(1000)),
            expected_version: None,
        },
    ));
    let token = client.session().unwrap().access_token;
    // In the file or in the write-ahead log beside it.
    let in_file = |text: &str| {
        let holds =
            |path: &Path| std::fs::read(path).is_ok_and(|file| file.windows(text.len()).any(|w| w == text.as_bytes()));
        holds(&path) || holds(&folder.path().join("players.db-wal"))
    };
    // What the write-ahead log holds goes to the file, and the log is emptied.
    db.with_connection(|c| Ok(c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?))
        .block()
        .expect("task")
        .expect("checkpoint");
    assert!(in_file("Zyxwvutsrqpon") && in_file("Mlkjihgfedcba"));

    // Nobody runs a checkpoint after this: the deletion does that itself.
    assert_eq!(ps.public(Method::DELETE, "/v1/me", Some(&token)).0, 204);
    assert!(!in_file("Zyxwvutsrqpon"), "the name");
    assert!(!in_file("Mlkjihgfedcba"), "the saved data");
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

/// What was stored before the server could delete accounts is found too.
#[test]
fn match_results_of_an_older_database_are_found() {
    let db = Db::open_in_memory();
    let older = space3d_server::ps::schema::migrations();
    db.blocking()
        .migrate(older.into_iter().filter(|m| m.version < 103))
        .expect("the schema of before");
    // Alice played; carol is in the scores alone.
    let [alice, bob, carol] = [PlayerId(0xa11ce), PlayerId(0xb0b), PlayerId(0xca401)];
    for player in [alice, carol] {
        let account = "INSERT INTO accounts(id, kind, display_name, created_ms) VALUES (?1, 'guest', 'x', 0)";
        db.blocking().execute(account, [row_id(player)]).expect("an account");
    }
    let mut result = duel(1, alice, bob);
    result.scores.push(("wins".into(), carol, 1));
    let insert = "INSERT INTO matches(id, result) VALUES (1, ?1)";
    db.blocking()
        .execute(insert, [serde_json::to_string(&result).unwrap()])
        .expect("a match");

    let ps = Ps::start(&db);
    let names = |player: PlayerId| {
        let sql = "SELECT COUNT(*) FROM matches WHERE instr(result, ?1) > 0";
        count(&db, sql, player.to_string())
    };
    for player in [alice, carol] {
        assert_eq!(names(player), 1);
        let path = format!("/admin/v1/players/{player}");
        assert_eq!(ps.admin(Method::DELETE, &path, None).0, 204);
        assert_eq!(names(player), 0);
    }
    assert_eq!(names(bob), 1);

    // What is stored from now on is noted as it comes, also a player whom the scores alone name.
    let dan = ps.guest(&DeviceCredentials::generate(), "dan").session().unwrap();
    let dan = dan.profile.player_id;
    let mut later = duel(2, bob, PlayerId(0xe4e));
    later.scores.push(("wins".into(), dan, 1));
    let (store, now) = (ps.service().store.clone(), ps.service().now_ms());
    stored(store.apply_match("room:match:2".into(), later, now)).unwrap();
    assert_eq!(names(dan), 1);
    let path = format!("/admin/v1/players/{dan}");
    assert_eq!(ps.admin(Method::DELETE, &path, None).0, 204);
    assert_eq!(names(dan), 0);
}

/// A stored result that is damaged, by hand or by the disk, names no one: the server starts over it all the same, and
/// finds the players of the others.
#[test]
fn a_damaged_match_result_does_not_stop_the_upgrade() {
    let db = Db::open_in_memory();
    let older = space3d_server::ps::schema::migrations();
    db.blocking()
        .migrate(older.into_iter().filter(|m| m.version < 103))
        .expect("the schema of before");
    let alice = PlayerId(0xa11ce);
    let account = "INSERT INTO accounts(id, kind, display_name, created_ms) VALUES (?1, 'guest', 'x', 0)";
    db.blocking().execute(account, [row_id(alice)]).expect("an account");
    let good = serde_json::to_string(&duel(1, alice, PlayerId(0xb0b))).unwrap();
    let damaged = [
        // Cut off, empty, entries of another kind, and no lists at all.
        r#"{"players":[{"player":"#,
        "",
        r#"{"players":["00000000000a11ce"],"scores":["wins"]}"#,
        r#"{"players":7,"scores":{"wins":"00000000000a11ce"}}"#,
    ];
    for (id, result) in [good.as_str()].into_iter().chain(damaged).enumerate() {
        let insert = "INSERT INTO matches(id, result) VALUES (?1, ?2)";
        db.blocking()
            .execute(insert, (id as i64 + 1, result.to_owned()))
            .expect("a match");
    }

    let ps = Ps::start(&db);
    let noted = "SELECT COUNT(*) FROM match_names WHERE player = ?1";
    assert_eq!(count(&db, noted, alice.to_string()), 1);
    let path = format!("/admin/v1/players/{alice}");
    assert_eq!(ps.admin(Method::DELETE, &path, None).0, 204);
    let named = "SELECT COUNT(*) FROM matches WHERE id = 1 AND instr(result, ?1) > 0";
    assert_eq!(count(&db, named, alice.to_string()), 0);
}

/// A deleted player is in no queue and no lobby: not matched, and a lobby that they hosted is closed.
#[test]
fn a_deleted_player_leaves_queues_and_lobbies() {
    let db = Db::open_in_memory();
    let ps = Ps::start(&db);
    let alice = ps.guest(&DeviceCredentials::generate(), "alice");
    let bob = ps.guest(&DeviceCredentials::generate(), "bob");
    let lobby = ok(alice.create_lobby(&CreateLobbyRequest {
        mode: "duel".into(),
        max_players: 2,
        game_id: String::new(),
        schema_hash: 0,
    }));
    let ticket = ok(alice.matchmake(&MatchmakeRequest {
        queue: "duel".into(),
        region_pings: Default::default(),
        game_id: String::new(),
        schema_hash: 0,
    }))
    .ticket_id;
    let state = || {
        let now = ps.service().now_ms();
        ps.service().matchmaker.lock().state(&ticket, now)
    };
    assert!(matches!(state(), Some(TicketState::Searching { .. })), "{:?}", state());

    ok(alice.delete_account(None));
    assert_eq!(state(), Some(TicketState::Cancelled));
    assert_eq!(err(bob.join_lobby(&lobby.code)).status(), Some(404));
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

/// The search takes `_` and `%` as the letters they are, and says enough to check what a player tells about their account.
#[test]
fn an_operator_searches_a_username_as_it_is_written() {
    let db = Db::open_in_memory();
    let ps = Ps::start_all_in_one(&db);
    let client = ps.client();
    ok(client.register(&RegisterRequest {
        username: "bob_smith".into(),
        password: "correct horse battery".into(),
        display_name: "Robert".into(),
    }));
    let id = client.session().unwrap().profile.player_id;
    let search = |q: &str| -> Value {
        let (status, found) = ps.admin(Method::GET, &format!("/admin/v1/players?q={q}"), None);
        assert_eq!(status, 200, "{found}");
        serde_json::from_str(&found).unwrap()
    };
    let found = search("bob_s");
    assert_eq!(found[0]["player_id"], id.to_string(), "{found}");
    assert_eq!(found[0]["username"], "bob_smith", "{found}");
    assert_eq!(found[0]["display_name"], "Robert", "{found}");
    assert!(found[0]["created_ms"].as_i64().unwrap() > 0, "{found}");
    assert!(found[0]["last_login_ms"].as_i64().unwrap() > 0, "{found}");
    for nothing in ["bo_", "%25", "%5C"] {
        assert_eq!(search(nothing), json!([]), "{nothing}");
    }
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
        ("match_names", "player"),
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
