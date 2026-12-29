//! While the database deletes an account, the account's tokens are refused, as they are after. A request let through
//! between the deletion and the database's answer found no account, and was answered as if there had never been one
//! (a save as "not found").

use crate::harness::{Ps, ok, row_id};
use serde_json::{Value, json};
use space3d_db::Db;
use space3d_net::{HttpRequest, HttpResponse, Method, NetError};
use space3d_replication::PlayerId;
use space3d_replication::api::PutPlayerDataRequest;
use space3d_replication::services::DeviceCredentials;
use space3d_tasks::{Task, TaskState};
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

#[test]
fn an_account_whose_deletion_is_under_way_is_refused_as_a_deleted_one_is() {
    let db = Db::open_in_memory();
    let ps = Ps::start(&db);
    let (_, token) = alice(&ps);

    // The database is busy, so the deletion waits its turn.
    let (release, busy) = hold(&db, "");
    let deletion = ask(&ps, &db, &token, Method::DELETE, "/v1/me", None);
    // Asked again meanwhile, it is not refused: it waits behind the first and is answered as the first.
    let again = ask(&ps, &db, &token, Method::DELETE, "/v1/me", None);
    // Every other route that takes the token refuses it.
    let account = json!({ "username": "alice", "password": "a long password", "display_name": "alice" });
    let others: Vec<_> = [
        (Method::PUT, "/v1/me/data/settings", Some(json!({ "value": "quiet" }))),
        (Method::GET, "/v1/me/data/settings", None),
        (Method::GET, "/v1/me", None),
        (Method::PATCH, "/v1/me", Some(json!({ "display_name": "bob" }))),
        (
            Method::POST,
            "/v1/matchmaking/tickets",
            Some(json!({ "queue": "duel" })),
        ),
        (Method::GET, "/v1/matchmaking/tickets/none", None),
        (Method::DELETE, "/v1/matchmaking/tickets/none", None),
        (Method::POST, "/v1/play/quick", Some(json!({ "mode": "duel" }))),
        (Method::POST, "/v1/sessions/rejoin", None),
        (
            Method::POST,
            "/v1/lobbies",
            Some(json!({ "mode": "duel", "max_players": 2 })),
        ),
        (Method::POST, "/v1/lobbies/join", Some(json!({ "code": "ABCDEF" }))),
        (Method::GET, "/v1/lobbies/none", None),
        (Method::POST, "/v1/lobbies/none/ready", None),
        (Method::GET, "/v1/leaderboards/wins/me", None),
        (Method::POST, "/v1/auth/register", Some(account)),
    ]
    .into_iter()
    .map(|(method, path, body)| {
        let what = format!("{method} {path}");
        (what, ask(&ps, &db, &token, method, path, body))
    })
    .collect();
    release.send(()).unwrap();
    busy.block().expect("task").expect("the database");

    for (what, answer) in others {
        assert_refused(&what, answered(answer));
    }
    for answer in [deletion, again] {
        let (status, body) = answered(answer);
        assert_eq!(status, 204, "{body}");
    }
}

/// A deletion that fails leaves the player as before. Of two that overlap, the one that is still under way keeps the
/// tokens refused.
#[test]
fn a_deletion_that_fails_leaves_the_player_as_before() {
    let db = Db::open_in_memory();
    let ps = Ps::start(&db);
    let (alice_id, token) = alice(&ps);
    // The database refuses to delete an account.
    db.blocking()
        .execute_batch("CREATE TRIGGER kept BEFORE DELETE ON accounts BEGIN SELECT RAISE(ABORT, 'kept'); END")
        .unwrap();

    // Two at once, and both fail.
    let (release, busy) = hold(&db, "");
    let first = ask(&ps, &db, &token, Method::DELETE, "/v1/me", None);
    let second = ask(&ps, &db, &token, Method::DELETE, "/v1/me", None);
    release.send(()).unwrap();
    busy.block().expect("task").expect("the database");
    for answer in [first, second] {
        assert_kept(answered(answer));
    }
    assert!(!ps.service().is_deleted(alice_id));
    let read = ps.public(Method::GET, "/v1/me/data/settings", Some(&token));
    assert_eq!(read.0, 200, "{}", read.1);

    // Two at once, of which the first fails and the second does not.
    let (release, busy) = hold(&db, "");
    let first = ask(&ps, &db, &token, Method::DELETE, "/v1/me", None);
    let (go_on, mended) = hold(&db, "DROP TRIGGER kept");
    let second = ask(&ps, &db, &token, Method::DELETE, "/v1/me", None);
    release.send(()).unwrap();
    busy.block().expect("task").expect("the database");
    assert_kept(answered(first));
    let meanwhile = ask(&ps, &db, &token, Method::GET, "/v1/me/data/settings", None);
    go_on.send(()).unwrap();
    mended.block().expect("task").expect("the database");
    assert_refused("a read while the second deletion is under way", answered(meanwhile));
    let (status, body) = answered(second);
    assert_eq!(status, 204, "{body}");
}

/// A deletion that finds no account leaves the player as before: the token is not taken for one of a deleted account.
#[test]
fn a_deletion_that_finds_no_account_leaves_the_player_as_before() {
    let db = Db::open_in_memory();
    let ps = Ps::start(&db);
    let (alice_id, token) = alice(&ps);
    db.blocking()
        .execute("DELETE FROM accounts WHERE id = ?1", [row_id(alice_id)])
        .unwrap();
    for _ in 0..2 {
        let (status, body) = ps.public(Method::DELETE, "/v1/me", Some(&token));
        assert_eq!(status, 401, "{body}");
        assert!(body.contains("account gone"), "{body}");
    }
    assert!(!ps.service().is_deleted(alice_id));
}

/// A guest with saved settings: its id and access token.
fn alice(ps: &Ps) -> (PlayerId, String) {
    let client = ps.guest(&DeviceCredentials::generate(), "alice");
    ok(client.put_data(
        "settings",
        &PutPlayerDataRequest {
            value: json!("loud"),
            expected_version: None,
        },
    ));
    let tokens = client.session().unwrap();
    (tokens.profile.player_id, tokens.access_token)
}

/// Keep the database busy until something is sent. `then` runs on it before the next job.
fn hold(db: &Db, then: &'static str) -> (Sender<()>, Task<space3d_db::Result<()>>) {
    let (release, held) = mpsc::channel::<()>();
    let busy = db.with_connection(move |c| {
        let _ = held.recv();
        c.execute_batch(then)?;
        Ok(())
    });
    (release, busy)
}

type Answer = Task<Result<HttpResponse, NetError>>;

/// Send a request, and wait until it is answered or waits for the database, which the caller holds.
fn ask(ps: &Ps, db: &Db, token: &str, method: Method, path: &str, body: Option<Value>) -> Answer {
    let mut request = HttpRequest::new(method, format!("{}{path}", ps.url));
    request = request.header("authorization", format!("Bearer {token}"));
    if let Some(body) = body {
        request = request.json(&body).expect("json");
    }
    let queued = db.queue_depth();
    let mut answer = ps.http.request(request);
    let end = Instant::now() + Duration::from_secs(30);
    while answer.state() == TaskState::Pending && db.queue_depth() == queued {
        assert!(
            Instant::now() < end,
            "{path}: neither answered nor waiting for the database"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    answer
}

fn answered(answer: Answer) -> (u16, String) {
    let response = answer.block().expect("task").expect("http");
    (response.status, response.text())
}

/// The deletion failed on the trigger.
#[track_caller]
fn assert_kept((status, body): (u16, String)) {
    assert!(body.contains("kept"), "{status}: {body}");
}

#[track_caller]
fn assert_refused(what: &str, (status, body): (u16, String)) {
    assert_eq!(status, 401, "{what}: {body}");
    assert!(body.contains("account deleted"), "{what}: {body}");
}
