//! Requests that a deletion crosses say that the account is deleted: long polls that waited through it, and reads,
//! writes and sign-ins that were let in before it and get to the database after it. One that crosses a deletion which
//! then fails, or comes while it is under way, is answered as if there had been none: it waits to hear how the deletion
//! ends.

use crate::harness::{Ps, call, ok, until};
use crate::room::{Game, Protocol};
use crate::under_way::{Answer, alice, answered, assert_refused, request, send};
use serde_json::{Value, json};
use space3d_db::Db;
use space3d_net::{Http, HttpRequest, Method};
use space3d_replication::PlayerId;
use space3d_replication::api::{CreateLobbyRequest, RegisterRequest, SessionTokens, TicketId};
use space3d_replication::services::{DeviceCredentials, OnlineError, PlayerServiceClient};
use space3d_server::clock::UnixClock;
use space3d_server::testing::{TestCluster, TestClusterConfig};
use space3d_tasks::{Task, TaskState};
use std::sync::mpsc;
use std::time::Duration;

/// A job that holds the database until it is opened.
struct Gate {
    reached: mpsc::Receiver<()>,
    open: mpsc::Sender<()>,
    job: Task<space3d_db::Result<()>>,
}

impl Gate {
    fn hold(db: &Db) -> Self {
        let (reached_at, reached) = mpsc::channel();
        let (open, held) = mpsc::channel::<()>();
        let job = db.with_connection(move |_| {
            let _ = reached_at.send(());
            let _ = held.recv();
            Ok(())
        });
        Self { reached, open, job }
    }

    fn open(self) {
        self.open.send(()).unwrap();
        self.job.block().expect("task").expect("the database");
    }

    /// Wait until the database stands at this gate.
    fn wait(&self) {
        self.reached
            .recv_timeout(Duration::from_secs(30))
            .expect("the gate is reached");
    }
}

/// Let the database do the job that waits behind `held`, which is a request's, and hold it before the next one that the
/// request asks for.
fn step(db: &Db, held: Gate) -> Gate {
    let next = Gate::hold(db);
    held.open();
    next.wait();
    until("the request asks the database again", || db.queue_depth() == 2);
    next
}

/// Make the database refuse to delete an account.
fn keep_accounts(db: &Db) {
    db.blocking()
        .execute_batch("CREATE TRIGGER kept BEFORE DELETE ON accounts BEGIN SELECT RAISE(ABORT, 'kept'); END")
        .unwrap();
}

/// The deletion failed on the trigger of [`keep_accounts`].
#[track_caller]
fn assert_kept(answer: Answer) {
    let (status, body) = answered(answer);
    assert!(body.contains("kept"), "{status}: {body}");
}

/// Wait until a request of `player` waits to hear how their deletion ends.
fn waits_for_the_deletion(ps: &Ps, player: PlayerId) {
    let service = ps.service();
    until("a request waits for the deletion", || {
        service.waiting_for_deletion(player) == 1
    });
}

/// Delete the signed-in player of `token`, without waiting for the answer: it waits for the database that is held.
fn ask_to_delete(ps: &Ps, db: &Db, token: &str) -> Answer {
    send(&ps.http, db, token, Method::DELETE, format!("{}/v1/me", ps.url), None)
}

fn delete(ps: &Ps, token: &str) {
    let (status, body) = ps.public(Method::DELETE, "/v1/me", Some(token));
    assert_eq!(status, 204, "{body}");
}

/// `POST` as the player of `token`, which succeeds: the answer.
fn post(ps: &Ps, token: &str, path: &str, body: Value) -> Value {
    let url = format!("{}{path}", ps.url);
    let (status, body) = call(&ps.http, Method::POST, url, Some(token), Some(body));
    assert_eq!(status, 200, "{body}");
    serde_json::from_str(&body).unwrap()
}

/// A `GET` of the player of `token` that waits, sent and not yet answered.
fn long_poll(ps: &Ps, token: &str, path: &str) -> Answer {
    let request =
        HttpRequest::new(Method::GET, format!("{}{path}", ps.url)).header("authorization", format!("Bearer {token}"));
    ps.http.request(request)
}

#[track_caller]
fn assert_signed_out(what: &str, refused: Result<SessionTokens, OnlineError>) -> OnlineError {
    let refused = refused.expect_err(what);
    assert!(refused.to_string().contains("account deleted"), "{what}: {refused}");
    assert_eq!(refused.status(), Some(401), "{what}: {refused}");
    refused
}

/// Let in before the deletion, and at the database after it: answered as deleted, not as missing.
#[test]
fn a_request_whose_turn_at_the_database_comes_after_the_deletion_says_so() {
    let db = Db::open_in_memory();
    let ps = Ps::start(&db);
    let (alice_id, token) = alice(&ps);
    // The account goes in this job, ahead of everything that the requests ask the database for. (The deletion that the
    // service is asked for below finds it gone, and does for the player all that it does.)
    let (release, held) = mpsc::channel::<()>();
    let now = ps.clock.now_ms();
    let erasing = db.with_connection(move |c| {
        let _ = held.recv();
        let tx = c.transaction()?;
        space3d_server_erasure::erase(&tx, alice_id, "test", now)?;
        tx.commit()?;
        Ok(())
    });
    let upgrade = json!({ "username": "alice", "password": "a long password", "display_name": "alice" });
    let requests: Vec<_> = [
        (Method::PATCH, "/v1/me", Some(json!({ "display_name": "bob" }))),
        (Method::PUT, "/v1/me/data/settings", Some(json!({ "value": "quiet" }))),
        (Method::GET, "/v1/me/data/settings", None),
        (Method::GET, "/v1/leaderboards/wins/me", None),
        (Method::GET, "/v1/me", None),
        (Method::POST, "/v1/play/quick", Some(json!({ "mode": "duel" }))),
        (Method::POST, "/v1/sessions/rejoin", None),
        (Method::POST, "/v1/auth/register", Some(upgrade)),
    ]
    .into_iter()
    .map(|(method, path, body)| {
        let what = format!("{method} {path}");
        let url = format!("{}{path}", ps.url);
        (what, send(&ps.http, &db, &token, method, url, body))
    })
    .collect();
    let deletion = ask_to_delete(&ps, &db, &token);
    release.send(()).unwrap();
    erasing.block().expect("task").expect("the database");

    let wrong: Vec<_> = requests
        .into_iter()
        .map(|(what, answer)| (what, answered(answer)))
        .filter(|(_, (status, body))| *status != 401 || !body.contains("account deleted"))
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert_eq!(answered(deletion).0, 204);
}

#[test]
fn a_matchmaking_poll_that_waited_through_the_deletion_says_so() {
    let db = Db::open_in_memory();
    let ps = Ps::start(&db);
    let (_, token) = alice(&ps);
    let ticket = post(&ps, &token, "/v1/matchmaking/tickets", json!({ "queue": "duel" }));
    let ticket = ticket["ticket_id"].as_str().unwrap().to_owned();
    // Long after the search was made, only a poll under way says that the player still waits for it.
    ps.clock.set_ms(ps.clock.now_ms() + 60_000);
    let poll = long_poll(&ps, &token, &format!("/v1/matchmaking/tickets/{ticket}?wait=20"));
    let service = ps.service();
    until("the poll waits", || {
        service
            .matchmaker
            .lock()
            .awaited(&TicketId(ticket.clone()), ps.clock.now_ms())
    });

    delete(&ps, &token);
    assert_refused("the poll", answered(poll));
}

/// The host's lobby closes (the poll would say so), a member is taken out of theirs (it would find no lobby).
#[test]
fn a_lobby_poll_that_waited_through_the_deletion_says_so() {
    for alice_hosts in [true, false] {
        let db = Db::open_in_memory();
        let ps = Ps::start(&db);
        let (alice_id, token) = alice(&ps);
        let bob = ps.guest(&DeviceCredentials::generate(), "bob").session().unwrap();
        let (host, member) = if alice_hosts {
            (&token, &bob.access_token)
        } else {
            (&bob.access_token, &token)
        };
        let lobby = post(&ps, host, "/v1/lobbies", json!({ "mode": "duel", "max_players": 2 }));
        post(&ps, member, "/v1/lobbies/join", json!({ "code": lobby["code"] }));
        let lobby_id = lobby["lobby_id"].as_str().unwrap().to_owned();
        // Later than when either was last heard from, so that the lobby tells the poll apart.
        ps.clock.set_ms(ps.clock.now_ms() + 60_000);
        let poll = long_poll(&ps, &token, &format!("/v1/lobbies/{lobby_id}?wait=20"));
        let service = ps.service();
        until("the poll waits", || {
            service.lobbies.lock().last_heard(&lobby_id, alice_id) == Some(ps.clock.now_ms())
        });

        delete(&ps, &token);
        assert_refused(&format!("the poll, alice hosting: {alice_hosts}"), answered(poll));
    }
}

/// A start that passed the token check before the deletion was asked, and gets to the lobbies after it: it starts
/// nothing before it knows how the deletion ends, then the lobby if the deletion failed, and nothing if it did not.
#[test]
fn a_lobby_start_that_a_deletion_overtakes_waits_for_how_it_ends() {
    for fails in [false, true] {
        let db = Db::open_in_memory();
        let ps = Ps::start(&db);
        let (alice_id, token) = alice(&ps);
        let lobby = post(&ps, &token, "/v1/lobbies", json!({ "mode": "duel", "max_players": 2 }));
        if fails {
            keep_accounts(&db);
        }
        let service = ps.service();

        // The start waits for the lobbies, its token checked.
        let lobbies = service.lobbies.lock();
        let url = format!("{}/v1/lobbies/{}/start", ps.url, lobby["lobby_id"].as_str().unwrap());
        let start = request(&ps.http, &token, Method::POST, url, None);
        // It has passed the token check: it has drawn on the budget of rooms.
        until("the start is let in", || service.limits.lock().room_create.len() == 1);
        // The deletion marks the account, and waits for the database.
        let gate = Gate::hold(&db);
        let deleting = service.clone();
        let deletion = space3d_tasks::spawn(async move { deleting.delete_account(alice_id, "player").await });
        until("the deletion is under way", || service.is_deleted(alice_id));
        drop(lobbies);

        // The start waits to hear how the deletion ends.
        waits_for_the_deletion(&ps, alice_id);
        assert!(service.lobbies.lock().starting().is_empty(), "no room is made");
        gate.open();
        let deletion = deletion.block().expect("task");
        let (status, body) = answered(start);
        if fails {
            deletion.expect_err("deleted");
            assert_eq!(status, 200, "{body}");
            assert_eq!(service.lobbies.lock().starting().len(), 1);
        } else {
            deletion.expect("deleted");
            assert_refused("the start", (status, body));
            assert!(service.lobbies.lock().starting().is_empty(), "no room is made");
        }
    }
}

/// The device is told what it is told from then on, once the deletion is done.
#[test]
fn a_device_sign_in_that_a_done_deletion_overtook_says_so() {
    let db = Db::open_in_memory();
    let ps = Ps::start(&db);
    let device = DeviceCredentials::generate();
    let token = ps.guest(&device, "alice").session().unwrap().access_token;
    // The account is read before the deletion, and its tokens are asked for after it.
    let gate = Gate::hold(&db);
    let sign_in = ps.client().login_guest(&device, None);
    until("the sign-in reads the account", || db.queue_depth() == 2);
    let deletion = ask_to_delete(&ps, &db, &token);
    gate.open();

    let refused = sign_in.block().expect("task").expect_err("signed in");
    assert_eq!(
        (refused.status(), refused.code()),
        (Some(403), Some("account_deleted")),
        "{refused}"
    );
    assert_eq!(answered(deletion).0, 204);
}

/// While the deletion is under way it may still fail, so a sign-in waits to hear how it ends: the device is signed in
/// when the account is left, and told that its account is deleted when it is not.
#[test]
fn a_device_sign_in_during_a_deletion_waits_for_how_it_ends() {
    for fails in [false, true] {
        let db = Db::open_in_memory();
        let ps = Ps::start(&db);
        let device = DeviceCredentials::generate();
        let tokens = ps.guest(&device, "alice").session().unwrap();
        if fails {
            keep_accounts(&db);
        }
        let gate = Gate::hold(&db);
        let sign_in = ps.client().login_guest(&device, None);
        until("the sign-in reads the account", || db.queue_depth() == 2);
        // The tokens are asked for; the deletion waits behind them, and behind one more gate.
        let gate = step(&db, gate);
        let last = Gate::hold(&db);
        let deletion = ask_to_delete(&ps, &db, &tokens.access_token);
        gate.open();
        waits_for_the_deletion(&ps, tokens.profile.player_id);
        last.open();

        if fails {
            assert_kept(deletion);
            let signed_in = sign_in.block().expect("task").expect("signed in");
            let me = ps.public(Method::GET, "/v1/me", Some(&signed_in.access_token));
            assert_eq!(me.0, 200, "{}", me.1);
        } else {
            assert_eq!(answered(deletion).0, 204);
            let refused = sign_in.block().expect("task").expect_err("signed in");
            assert_eq!(
                (refused.status(), refused.code()),
                (Some(403), Some("account_deleted")),
                "{refused}"
            );
        }
    }
}

#[test]
fn a_password_sign_in_that_the_deletion_overtakes_says_so() {
    let db = Db::open_in_memory();
    let ps = Ps::start(&db);
    let client: PlayerServiceClient = ps.client();
    let tokens = ok(client.register(&RegisterRequest {
        username: "alice".into(),
        password: "a long password".into(),
        display_name: "alice".into(),
    }));
    // The account is read before the deletion, and its tokens are asked for after it.
    let gate = Gate::hold(&db);
    let sign_in = ps.client().login_password("alice", "a long password");
    until("the sign-in reads the account", || db.queue_depth() == 2);
    let deletion = ask_to_delete(&ps, &db, &tokens.access_token);
    gate.open();

    assert_signed_out("a sign-in", sign_in.block().expect("task"));
    assert_eq!(answered(deletion).0, 204);
}

/// A refresh during a deletion waits to hear how it ends. The deletion fails here: the refresh goes through, and the
/// session is not lost by it.
#[test]
fn a_refresh_during_a_deletion_that_fails_goes_through() {
    let db = Db::open_in_memory();
    let ps = Ps::start(&db);
    let tokens = ps.guest(&DeviceCredentials::generate(), "alice").session().unwrap();
    keep_accounts(&db);
    let url = format!("{}/v1/auth/refresh", ps.url);
    let body = json!({ "refresh_token": tokens.refresh_token });

    // Whose the token is has been looked up, and the account is not read yet, when the deletion is asked for.
    let gate = Gate::hold(&db);
    let refresh = send(
        &ps.http,
        &db,
        &tokens.access_token,
        Method::POST,
        url.clone(),
        Some(body),
    );
    let gate = step(&db, gate);
    let last = Gate::hold(&db);
    let deletion = ask_to_delete(&ps, &db, &tokens.access_token);
    gate.open();
    // It has read its account, and uses up no token before it has heard.
    waits_for_the_deletion(&ps, tokens.profile.player_id);
    last.open();
    assert_kept(deletion);

    let (status, answer) = answered(refresh);
    assert_eq!(status, 200, "{answer}");
    let renewed: SessionTokens = serde_json::from_str(&answer).unwrap();
    let body = json!({ "refresh_token": renewed.refresh_token });
    let (status, answer) = call(&ps.http, Method::POST, url, None, Some(body));
    assert_eq!(status, 200, "{answer}");
}

/// A write that a deletion crosses and that fails keeps its answer: a client told otherwise would send it again.
#[test]
fn a_write_that_a_failed_deletion_crossed_keeps_its_answer() {
    let db = Db::open_in_memory();
    let ps = Ps::start(&db);
    let (alice_id, token) = alice(&ps);
    keep_accounts(&db);
    let gate = Gate::hold(&db);
    // Let in, and ahead of the deletion at the database.
    let url = format!("{}/v1/me", ps.url);
    let name = json!({ "display_name": "bob" });
    let write = send(&ps.http, &db, &token, Method::PATCH, url, Some(name));
    let last = Gate::hold(&db);
    let deletion = ask_to_delete(&ps, &db, &token);
    gate.open();
    waits_for_the_deletion(&ps, alice_id);
    last.open();
    assert_kept(deletion);

    let (status, answer) = answered(write);
    assert_eq!(status, 200, "{answer}");
}

/// Each of these is let in, and has its account being read, when the deletion is asked for. Each looks again before it
/// gives the player a place, while the deletion is under way, and waits there to hear how it ends: nothing has a place
/// for her meanwhile, a place when it fails, and none when it is done.
#[test]
fn a_request_that_looks_again_during_a_deletion_waits_for_how_it_ends() {
    for fails in [true, false] {
        let mut config = TestClusterConfig::default();
        // No room is checkpointed while the test counts what the database is asked.
        config.server.persistence.checkpoint_interval = Duration::from_secs(3600);
        let mut c = TestCluster::new(Game, config);
        let (alice, bob) = (c.guest("alice"), c.guest("bob"));
        let alice_id = alice.profile.player_id;
        // She is in a room, which she can rejoin, and Bob has a lobby that she can join.
        let assignment = c.quick_play(&alice, "duel").expect("quick play");
        c.connect(&assignment, |app| {
            app.add_plugin(Protocol);
        });
        assert!(c.run_until(600, |c| c.player_service().fleet.lock().room_of(alice_id).is_some()));
        let lobby = ok(c.api(&bob).create_lobby(&CreateLobbyRequest {
            mode: "duel".into(),
            max_players: 2,
            ..Default::default()
        }));
        let service = c.player_service().clone();
        let db = service.db.clone();
        if fails {
            keep_accounts(&db);
        }
        assert!(c.settle(Duration::from_secs(10), |c| c.player_service().db.queue_depth() == 0));
        // The places that a request can give her: a seat that quick play holds, a search, a lobby of her own and one
        // in Bob's.
        let places = || {
            let seat = service.fleet.lock().reservations_of(alice_id) > 0;
            let waiting = service.matchmaker.lock().searching("duel");
            let search = waiting.iter().any(|entry| entry.player == alice_id);
            let lobbies = service.lobbies.lock();
            let hosted = lobbies.hosted_by(alice_id) > 0;
            [seat, search, hosted, lobbies.view(&lobby.lobby_id, alice_id).is_some()]
        };

        let (http, url) = (Http::new(), c.player_service_url());
        let first = Gate::hold(&db);
        let requests: Vec<_> = [
            ("/v1/play/quick", Some(json!({ "mode": "duel" }))),
            ("/v1/sessions/rejoin", None),
            ("/v1/matchmaking/tickets", Some(json!({ "queue": "duel" }))),
            ("/v1/lobbies", Some(json!({ "mode": "duel", "max_players": 2 }))),
            ("/v1/lobbies/join", Some(json!({ "code": lobby.code }))),
        ]
        .into_iter()
        .map(|(path, body)| {
            let url = format!("{url}{path}");
            (path, send(&http, &db, &alice.access_token, Method::POST, url, body))
        })
        .collect();
        // The deletion waits behind the reads of the account, and behind one more gate.
        let last = Gate::hold(&db);
        let delete = format!("{url}/v1/me");
        let deletion = send(&http, &db, &alice.access_token, Method::DELETE, delete, None);
        first.open();
        until("the requests wait for the deletion", || {
            service.waiting_for_deletion(alice_id) == requests.len()
        });
        assert_eq!(places(), [false; 4], "while the deletion is under way");
        last.open();

        if fails {
            assert_kept(deletion);
        } else {
            assert_eq!(answered(deletion).0, 204);
        }
        let wrong: Vec<_> = requests
            .into_iter()
            .map(|(path, answer)| (path, answered(answer)))
            .filter(|(_, (status, body))| match fails {
                true => *status != 200,
                false => *status != 401 || !body.contains("account deleted"),
            })
            .collect();
        assert!(wrong.is_empty(), "the deletion fails: {fails}: {wrong:#?}");
        assert_eq!(places(), [fails; 4], "the deletion fails: {fails}");
    }
}

/// Requests that come while a deletion is under way wait to hear how it ends. It fails: each is answered as if it had
/// not been asked for.
#[test]
fn a_request_that_comes_during_a_deletion_that_fails_is_answered_as_usual() {
    let db = Db::open_in_memory();
    let ps = Ps::start(&db);
    let (alice_id, token) = alice(&ps);
    // She is in Bob's lobby.
    let bob = ps.guest(&DeviceCredentials::generate(), "bob").session().unwrap();
    let lobby = post(
        &ps,
        &bob.access_token,
        "/v1/lobbies",
        json!({ "mode": "duel", "max_players": 2 }),
    );
    post(&ps, &token, "/v1/lobbies/join", json!({ "code": lobby["code"] }));
    let lobby_id = lobby["lobby_id"].as_str().unwrap();
    let (theirs, ready) = (
        format!("/v1/lobbies/{lobby_id}"),
        format!("/v1/lobbies/{lobby_id}/ready"),
    );
    keep_accounts(&db);

    let gate = Gate::hold(&db);
    let deletion = ask_to_delete(&ps, &db, &token);
    let account = json!({ "username": "alice", "password": "a long password", "display_name": "alice" });
    // With the status that each gets without a deletion: no game server runs, and there is no room to rejoin.
    let mut requests: Vec<_> = [
        (Method::GET, "/v1/me", None, 200),
        (Method::PATCH, "/v1/me", Some(json!({ "display_name": "bob" })), 200),
        (
            Method::PUT,
            "/v1/me/data/settings",
            Some(json!({ "value": "quiet" })),
            200,
        ),
        (Method::GET, "/v1/me/data/settings", None, 200),
        (Method::GET, "/v1/leaderboards/wins/me", None, 200),
        (
            Method::POST,
            "/v1/matchmaking/tickets",
            Some(json!({ "queue": "duel" })),
            200,
        ),
        (Method::GET, "/v1/matchmaking/tickets/none", None, 404),
        (Method::DELETE, "/v1/matchmaking/tickets/none", None, 404),
        (Method::POST, "/v1/play/quick", Some(json!({ "mode": "duel" })), 503),
        (Method::POST, "/v1/sessions/rejoin", None, 404),
        (
            Method::POST,
            "/v1/lobbies",
            Some(json!({ "mode": "duel", "max_players": 2 })),
            200,
        ),
        (Method::POST, "/v1/lobbies/join", Some(json!({ "code": "ABCDEF" })), 404),
        (Method::GET, theirs.as_str(), None, 200),
        (Method::POST, ready.as_str(), None, 200),
        (Method::POST, "/v1/auth/register", Some(account), 200),
    ]
    .into_iter()
    .map(|(method, path, body, status)| {
        let what = format!("{method} {path}");
        let url = format!("{}{path}", ps.url);
        (what, status, request(&ps.http, &token, method, url, body))
    })
    .collect();
    let service = ps.service();
    until("every request is answered or waits for the deletion", || {
        let answers = requests.iter_mut().map(|(_, _, answer)| answer.state());
        let answered = answers.filter(|state| *state != TaskState::Pending).count();
        answered + service.waiting_for_deletion(alice_id) == requests.len()
    });
    gate.open();
    assert_kept(deletion);

    let wrong: Vec<_> = requests
        .into_iter()
        .map(|(what, status, answer)| (what, status, answered(answer)))
        .filter(|(_, status, (answer, _))| answer != status)
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A refresh asks the database three times: whose the token is, for the account, and to rotate it. The deletion comes
/// after each in turn.
#[test]
fn a_refresh_that_the_deletion_overtakes_says_so() {
    for after in 1..=3 {
        let db = Db::open_in_memory();
        let ps = Ps::start(&db);
        let tokens = ps.guest(&DeviceCredentials::generate(), "alice").session().unwrap();
        let mut gate = Gate::hold(&db);
        let url = format!("{}/v1/auth/refresh", ps.url);
        let body = json!({ "refresh_token": tokens.refresh_token });
        let refresh = send(&ps.http, &db, &tokens.access_token, Method::POST, url, Some(body));
        for _ in 1..after {
            gate = step(&db, gate);
        }
        let deletion = ask_to_delete(&ps, &db, &tokens.access_token);
        gate.open();

        assert_refused(&format!("deleted after job {after}"), answered(refresh));
        assert_eq!(answered(deletion).0, 204);
    }
}
