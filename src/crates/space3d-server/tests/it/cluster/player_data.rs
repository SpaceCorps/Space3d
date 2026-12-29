use super::*;

/// §12 regression: `RoomControl::load_player_data` reaches the player service and back
/// (`PlayerDataLoaded`), a fetch during a fleet outage is answered empty, and
/// `RoomControl::submit_score` reaches the leaderboard through the outbox (replayed after an
/// outage, applied once).
#[test]
fn rooms_load_player_data_and_submit_scores() {
    use common::{LoadData, Loaded, Score};
    let mut c = cluster(1);
    let alice = c.guest("alice");
    let bob = c.guest("bob");
    let (ca, _cb, room) = connected_pair(&mut c, &alice, &bob);
    let server = c.room_server(room).unwrap().to_owned();
    c.api(&alice)
        .put_data(
            "settings",
            &space3d_replication::api::PutPlayerDataRequest {
                value: serde_json::json!({ "fov": 90 }),
                expected_version: None,
            },
        )
        .block()
        .unwrap()
        .unwrap();
    let loaded = |c: &TestCluster| c.room(room).unwrap().resources.expect::<Loaded>().0.clone();
    send(&mut c, ca, &LoadData(vec!["settings".into(), "missing".into()]));
    // The player service's answer takes real time, and the game server gives up on it after `FETCH_TIMEOUT` of
    // cluster time: tick slowly, for half that time.
    for _ in 0..300 {
        if !loaded(&c).is_empty() {
            break;
        }
        c.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    let got = loaded(&c);
    assert!(!got.is_empty(), "answer arrived");
    assert_eq!(got[0].player, player(&alice));
    assert_eq!(got[0].entries.len(), 1, "missing keys are absent");
    assert_eq!(got[0].entries[0].key, "settings");
    assert_eq!(got[0].entries[0].value, serde_json::json!({ "fov": 90 }));

    // Player service unreachable: the game still gets an (empty) answer.
    c.set_fleet_outage(&server, true);
    send(&mut c, ca, &LoadData(vec!["settings".into()]));
    assert!(c.run_until(300, |c| loaded(c).len() == 2), "answered during the outage");
    assert!(loaded(&c)[1].entries.is_empty());

    // Score submitted during the outage: buffered, replayed, on the board once.
    send(&mut c, ca, &Score(7));
    c.step_ticks(30);
    c.set_fleet_outage(&server, false);
    let board = c.api(&alice);
    let on_board = c.run_until_done(|_| {
        board
            .leaderboard("kills", 10)
            .block()
            .unwrap()
            .is_ok_and(|rows| rows.len() == 1)
    });
    assert!(on_board, "score reached the leaderboard");
    let rows = board.leaderboard("kills", 10).block().unwrap().unwrap();
    assert_eq!((rows[0].player_id, rows[0].score), (player(&alice), 7));
}

/// A fetch the player service never answers (the link dropped after the request went out) is
/// answered empty after `FETCH_TIMEOUT`, so the game is never left waiting.
#[test]
fn unanswered_player_data_fetches_time_out() {
    use common::{LoadData, Loaded};
    let mut c = cluster(1);
    let alice = c.guest("alice");
    let bob = c.guest("bob");
    let (ca, _cb, room) = connected_pair(&mut c, &alice, &bob);
    let server = c.room_server(room).unwrap().to_owned();
    c.set_fleet_swallow(&server, true);
    send(&mut c, ca, &LoadData(vec!["settings".into()]));
    let loaded = |c: &TestCluster| c.room(room).unwrap().resources.expect::<Loaded>().0.clone();
    let ticks = (space3d_server::gs::FETCH_TIMEOUT.as_secs_f64() * 60.0) as u64 + 120;
    assert!(
        c.run_until(ticks, |c| !loaded(c).is_empty()),
        "answered after the timeout"
    );
    assert!(loaded(&c)[0].entries.is_empty());
}
