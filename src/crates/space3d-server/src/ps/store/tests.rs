use super::*;
use crate::gs::room::PlayerResult;
use crate::security::bans::BanTarget;
use crate::security::netaddr::Cidr;
use space3d_replication::MatchId;

fn store() -> SqliteStore {
    let db = Db::open_in_memory();
    db.blocking().migrate(super::super::schema::migrations()).unwrap();
    SqliteStore::new(db)
}

fn b<T>(t: Task<T>) -> T {
    t.block().unwrap()
}

#[test]
fn guest_accounts_are_bound_to_devices() {
    let s = store();
    let a = b(s.guest([1; 32], Some("alice".into()), 10, 0)).unwrap();
    let again = b(s.guest([1; 32], None, 20, 0)).unwrap();
    assert_eq!(a.id, again.id);
    assert_eq!(again.display_name, "alice");
    assert_eq!(a.kind, AccountKind::Guest);
    let other = b(s.guest([2; 32], None, 30, 0)).unwrap();
    assert_ne!(other.id, a.id);
    assert!(other.display_name.starts_with("Guest-"));
    assert_eq!(
        b(s.set_display_name(a.id, "Alice".into())).unwrap().display_name,
        "Alice"
    );
    assert_eq!(b(s.search_accounts("Ali".into(), 10)).unwrap().len(), 1);
}

#[test]
fn password_accounts_upgrade_and_conflicts() {
    let s = store();
    let guest = b(s.guest([1; 32], None, 0, 0)).unwrap();
    let up = b(s.create_password("alice".into(), "$phc".into(), "Alice".into(), Some(guest.id), 1)).unwrap();
    assert_eq!(up.id, guest.id);
    assert_eq!(up.kind, AccountKind::Password);
    assert!(matches!(
        b(s.create_password("alice".into(), "x".into(), "A2".into(), None, 2)),
        Err(StoreError::Conflict(_))
    ));
    let (acc, phc) = b(s.by_username("alice".into())).unwrap().unwrap();
    assert_eq!((acc.id, phc.as_str()), (guest.id, "$phc"));
    assert!(b(s.by_username("bob".into())).unwrap().is_none());
}

#[test]
fn refresh_rotation_and_reuse_detection() {
    let s = store();
    let a = b(s.guest([1; 32], None, 0, 0)).unwrap();
    b(s.insert_refresh(a.id, [5; 16], [10; 32], 1_000)).unwrap();
    assert_eq!(
        b(s.rotate_refresh([10; 32], [11; 32], 2_000, 100)).unwrap(),
        Rotation::Rotated {
            player: a.id,
            family: [5; 16]
        }
    );
    // Presenting the old token again: theft signal, family revoked.
    assert_eq!(
        b(s.rotate_refresh([10; 32], [12; 32], 2_000, 100)).unwrap(),
        Rotation::ReuseDetected { family: [5; 16] }
    );
    assert_eq!(
        b(s.rotate_refresh([11; 32], [13; 32], 2_000, 100)).unwrap(),
        Rotation::Invalid
    );
    assert_eq!(b(s.revoked_families(0)).unwrap(), vec![[5; 16]]);
    b(s.insert_refresh(a.id, [6; 16], [20; 32], 1_000)).unwrap();
    assert_eq!(
        b(s.rotate_refresh([20; 32], [21; 32], 2_000, 5_000)).unwrap(),
        Rotation::Invalid,
        "expired"
    );
    b(s.insert_refresh(a.id, [7; 16], [30; 32], 9_000)).unwrap();
    assert_eq!(b(s.revoke_token([30; 32])).unwrap(), Some([7; 16]));
    assert_eq!(
        b(s.rotate_refresh([30; 32], [31; 32], 9_000, 100)).unwrap(),
        Rotation::Invalid
    );
}

#[test]
fn data_writes_are_idempotent_and_versioned() {
    let s = store();
    let p = b(s.guest([1; 32], None, 0, 0)).unwrap().id;
    let w = |key: &str, v: i64, expected: Option<i64>| DataWrite {
        key: key.into(),
        value: serde_json::json!({ "v": v }),
        expected_version: expected,
    };
    let out = b(s.apply_writes("op1".into(), p, vec![w("progress", 1, Some(0))], 1)).unwrap();
    assert_eq!(out[0].version, 1);
    // Retry of the same op: no double apply.
    let out = b(s.apply_writes("op1".into(), p, vec![w("progress", 1, Some(0))], 2)).unwrap();
    assert_eq!(out[0].version, 1);
    assert_eq!(
        b(s.apply_writes("op2".into(), p, vec![w("progress", 2, Some(0))], 3)),
        Err(StoreError::VersionMismatch)
    );
    let out = b(s.apply_writes("op3".into(), p, vec![w("progress", 3, Some(1)), w("inv", 9, None)], 4)).unwrap();
    assert_eq!(out.len(), 2);
    assert_eq!(out[0].value["v"], 3);
    assert_eq!(out[0].version, 2);
    let got = b(s.get_data(p, vec!["inv".into(), "missing".into(), "progress".into()])).unwrap();
    assert_eq!(
        got.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(),
        vec!["inv", "progress"]
    );
}

#[test]
fn match_results_update_ratings_history_and_boards_once() {
    let s = store();
    let a = b(s.guest([1; 32], None, 0, 0)).unwrap().id;
    let c = b(s.guest([2; 32], None, 0, 0)).unwrap().id;
    let result = MatchResult {
        match_id: MatchId(77),
        room_id: RoomId(5),
        mode: "duel".into(),
        started_ms: 0,
        ended_ms: 100,
        winner_team: Some(0),
        players: vec![
            PlayerResult {
                player: a,
                team: Some(0),
                score: 10,
                placement: Some(1),
                stats: serde_json::json!({"kills": 3}),
            },
            PlayerResult {
                player: c,
                team: Some(1),
                score: 4,
                placement: Some(2),
                stats: serde_json::Value::Null,
            },
            PlayerResult {
                player: PlayerId(999),
                team: Some(1),
                score: 0,
                placement: None,
                stats: serde_json::Value::Null,
            },
        ],
        scores: vec![("kills".into(), a, 3), ("kills".into(), c, 1)],
        data: serde_json::Value::Null,
    };
    b(s.apply_match("gs-1:5:match".into(), result.clone(), 100)).unwrap();
    b(s.apply_match("gs-1:5:match".into(), result, 100)).unwrap();
    let ra = b(s.account(a)).unwrap().unwrap().rating;
    let rc = b(s.account(c)).unwrap().unwrap().rating;
    assert!((ra - 1516.0).abs() < 1e-6, "applied exactly once: {ra}");
    assert!((rc - 1484.0).abs() < 1e-6);
    let top = b(s.leaderboard_top("kills".into(), 10)).unwrap();
    assert_eq!(top.len(), 2);
    assert_eq!((top[0].player_id, top[0].rank, top[0].score), (a, 1, 3));
    assert!(top[0].display_name.starts_with("Guest-"));
    b(s.submit_score("op-s".into(), "kills".into(), c, 7, 200)).unwrap();
    b(s.submit_score("op-s".into(), "kills".into(), c, 99, 201)).unwrap();
    let rank = b(s.leaderboard_rank("kills".into(), c)).unwrap().unwrap();
    assert_eq!((rank.rank, rank.score), (1, 7));
    assert!(b(s.leaderboard_rank("kills".into(), PlayerId(4))).unwrap().is_none());
}

#[test]
fn checkpoints_bans_audit_backup() {
    use crate::gs::checkpoint::CheckpointKey;
    let key = |epoch, saved_ms| CheckpointKey { epoch, saved_ms };
    let s = store();
    assert!(b(s.put_checkpoint(RoomId(1), vec![1, 2, 3], key(1, 50))).unwrap());
    assert!(b(s.put_checkpoint(RoomId(1), vec![4], key(1, 60))).unwrap());
    assert_eq!(b(s.get_checkpoint(RoomId(1))).unwrap(), Some((60, vec![4])));
    assert_eq!(b(s.recent_checkpoints(55)).unwrap(), vec![RoomId(1)]);
    // Stale uploads (older capture, or an older epoch) are refused.
    assert!(!b(s.put_checkpoint(RoomId(1), vec![5], key(1, 55))).unwrap());
    assert!(b(s.put_checkpoint(RoomId(1), vec![6], key(2, 10))).unwrap());
    assert!(!b(s.put_checkpoint(RoomId(1), vec![7], key(1, 99))).unwrap());
    assert_eq!(b(s.get_checkpoint(RoomId(1))).unwrap(), Some((10, vec![6])));
    b(s.delete_checkpoint(RoomId(1), u32::MAX)).unwrap();
    assert_eq!(b(s.get_checkpoint(RoomId(1))).unwrap(), None);
    assert!(b(s.put_checkpoint(RoomId(2), vec![1], key(1, 100))).unwrap());
    assert!(b(s.put_checkpoint(RoomId(3), vec![2], key(1, 300))).unwrap());
    assert_eq!(b(s.prune_checkpoints(200)).unwrap(), 1, "only the expired one");
    assert_eq!(b(s.get_checkpoint(RoomId(2))).unwrap(), None);
    assert_eq!(b(s.get_checkpoint(RoomId(3))).unwrap(), Some((300, vec![2])));

    let p = b(s.guest([1; 32], None, 0, 0)).unwrap().id;
    let ban = b(s.add_ban(
        Ban {
            id: 0,
            target: BanTarget::Player(p),
            until_ms: Some(1_000),
            reason: "cheating".into(),
        },
        5,
    ))
    .unwrap();
    assert!(ban.id > 0);
    assert_eq!(b(s.account(p)).unwrap().unwrap().banned_until_ms, Some(1_000));
    b(s.add_ban(
        Ban {
            id: 0,
            target: BanTarget::Ip(Cidr::parse("10.0.0.0/8").unwrap()),
            until_ms: None,
            reason: "abuse".into(),
        },
        5,
    ))
    .unwrap();
    assert_eq!(b(s.bans()).unwrap().len(), 2);
    assert!(b(s.remove_ban(ban.id)).unwrap());
    assert!(!b(s.remove_ban(ban.id)).unwrap());
    assert_eq!(b(s.account(p)).unwrap().unwrap().banned_until_ms, None);
    b(s.audit("admin".into(), "ban".into(), serde_json::json!({"id": 1}), 9)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("backup.db");
    b(s.backup(path.display().to_string())).unwrap();
    assert!(path.exists());
}
