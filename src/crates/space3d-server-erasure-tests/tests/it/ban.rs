//! Deleting an account is no way out of a ban, and the operator deletes on request.

use crate::harness::{Ps, count, err, ok, row_id};
use serde_json::{Value, json};
use space3d_db::Db;
use space3d_net::Method;
use space3d_replication::PlayerId;
use space3d_replication::services::{DeviceCredentials, OnlineError};
use space3d_server::clock::UnixClock;
use std::time::Duration;

/// Ban `player` through the admin API; the ban's id.
pub fn ban(ps: &Ps, player: PlayerId, duration_s: Option<u64>) -> u64 {
    let body = json!({ "player": player, "duration_s": duration_s, "reason": "cheating" });
    let (status, body) = ps.admin(Method::POST, "/admin/v1/bans", Some(body));
    assert_eq!(status, 201, "{body}");
    serde_json::from_str::<Value>(&body).unwrap()["id"].as_u64().unwrap()
}

/// Sign in as the guest of `device`: the new account, or why not.
fn sign_in(ps: &Ps, device: &DeviceCredentials) -> Result<PlayerId, OnlineError> {
    let answer = ps.client().login_guest(device, None).block().expect("task");
    answer.map(|tokens| tokens.profile.player_id)
}

#[track_caller]
fn assert_banned(refused: Result<PlayerId, OnlineError>) {
    let e = refused.expect_err("a new account while banned");
    assert_eq!((e.status(), e.code()), (Some(403), Some("banned")), "{e}");
}

#[test]
fn a_banned_player_is_deleted_by_the_operator_and_their_device_stays_banned() {
    let db = Db::open_in_memory();
    let ps = Ps::start(&db);
    let device = DeviceCredentials::generate();
    let alice = ps.guest(&device, "alice").session().unwrap();
    let id = alice.profile.player_id;
    let ban_id = ban(&ps, id, None);

    // As everywhere, a banned player is refused: they ask the operator.
    assert_eq!(ps.public(Method::DELETE, "/v1/me", Some(&alice.access_token)).0, 403);
    let path = format!("/admin/v1/players/{id}");
    assert_eq!(ps.admin_with(Method::DELETE, &path, None, None).0, 401);
    assert_eq!(ps.admin(Method::DELETE, &path, None).0, 204);
    assert_eq!(ps.admin(Method::DELETE, &path, None).0, 204);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM accounts WHERE id = ?1", row_id(id)), 0);
    // The ban stays, and the audit log says who deleted.
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM bans WHERE account_id = ?1", row_id(id)),
        1
    );
    let audited = "SELECT COUNT(*) FROM audit_log WHERE action = 'account_delete' AND actor LIKE ?1";
    assert_eq!(count(&db, audited, "admin:%".to_string()), 1);

    // The device makes no new account while the ban lasts; other devices do.
    assert_banned(sign_in(&ps, &device));
    let e = err(ps.client().login_guest(&device, Some("not alice")));
    assert!(e.to_string().contains("cheating"), "the reason of the ban: {e}");
    ok(ps.client().login_guest(&DeviceCredentials::generate(), None));

    assert_eq!(
        ps.admin(Method::DELETE, &format!("/admin/v1/bans/{ban_id}"), None).0,
        204
    );
    // Lifted: the device waits only as that of any deleted account does.
    assert_eq!(
        sign_in(&ps, &device).expect_err("so soon").code(),
        Some("account_deleted")
    );
    ps.outlast_deletions();
    assert_ne!(sign_in(&ps, &device).expect("the ban is lifted"), id);
}

#[test]
fn a_ban_that_runs_out_frees_the_device() {
    let db = Db::open_in_memory();
    let ps = Ps::start(&db);
    let device = DeviceCredentials::generate();
    let id = ps.guest(&device, "alice").session().unwrap().profile.player_id;
    ban(&ps, id, Some(3600));
    assert_eq!(
        ps.admin(Method::DELETE, &format!("/admin/v1/players/{id}"), None).0,
        204
    );
    assert_banned(sign_in(&ps, &device));
    ps.clock.set_ms(ps.clock.now_ms() + 2 * 3_600_000);
    assert_ne!(sign_in(&ps, &device).expect("the ban ran out"), id);
    // Nothing of the device is remembered once it has an account again.
    let held = "SELECT COUNT(*) FROM deleted_accounts WHERE id = ?1 AND device_hash IS NOT NULL";
    assert_eq!(count(&db, held, row_id(id)), 0);
}

/// The hash of the device's secret is kept while the account's tokens count and while a ban holds it: after that, or
/// when the ban is lifted, the server forgets it, also when the device never comes back.
#[test]
fn a_device_is_forgotten_when_no_ban_holds_it() {
    let db = Db::open_in_memory();
    let mut ps = Ps::start(&db);
    let banned = |duration_s| {
        let id = ps
            .guest(&DeviceCredentials::generate(), "gus")
            .session()
            .unwrap()
            .profile
            .player_id;
        let ban_id = ban(&ps, id, duration_s);
        let path = format!("/admin/v1/players/{id}");
        assert_eq!(ps.admin(Method::DELETE, &path, None).0, 204);
        (id, ban_id)
    };
    let ((lifted, ban_id), (ran_out, _), (lasts, _)) = (banned(None), banned(Some(60)), banned(Some(86_400)));
    let held = |id| {
        count(
            &db,
            "SELECT COUNT(*) FROM deleted_accounts WHERE id = ?1 AND device_hash IS NOT NULL",
            row_id(id),
        )
    };
    assert_eq!((held(lifted), held(ran_out), held(lasts)), (1, 1, 1));

    let path = format!("/admin/v1/bans/{ban_id}");
    assert_eq!(ps.admin(Method::DELETE, &path, None).0, 204);
    ps.outlast_deletions();
    ps.app.update(Duration::from_millis(100));
    assert_eq!((held(lifted), held(ran_out), held(lasts)), (0, 0, 1));
}

#[test]
fn a_device_that_was_not_banned_is_not_remembered_for_long() {
    let db = Db::open_in_memory();
    let mut ps = Ps::start(&db);
    let id = ps
        .guest(&DeviceCredentials::generate(), "alice")
        .session()
        .unwrap()
        .profile
        .player_id;
    assert_eq!(
        ps.admin(Method::DELETE, &format!("/admin/v1/players/{id}"), None).0,
        204
    );
    let held = "SELECT COUNT(*) FROM deleted_accounts WHERE id = ?1 AND device_hash IS NOT NULL";
    assert_eq!(count(&db, held, row_id(id)), 1);
    ps.outlast_deletions();
    ps.app.update(Duration::from_millis(100));
    assert_eq!(count(&db, held, row_id(id)), 0);

    assert_eq!(
        ps.admin(Method::DELETE, "/admin/v1/players/0123456789abcdef", None).0,
        404
    );
    assert_eq!(ps.admin(Method::DELETE, "/admin/v1/players/alice", None).0, 400);
}
