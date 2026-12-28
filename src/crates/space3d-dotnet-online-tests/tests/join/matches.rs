use super::*;

/// The player looks for a match, and has for a while.
pub(super) fn searching(game: &Game) -> bool {
    game.owns && game.status == wire::NET_SEARCHING && game.waited > 1.0
}

#[test]
fn two_who_look_for_a_match_get_a_room_of_teams_that_quick_play_keeps_out_of() {
    // Two teams of two that start with two players after some seconds: a matched room with seats to spare.
    let seats = Seats::default();
    let server = matching(
        free_port(),
        Db::open_in_memory(),
        2,
        2,
        Duration::from_secs(4),
        seats.clone(),
    );
    let folder = tempfile::tempdir().unwrap();
    let (mut one, mut two) = (Player::new(protocol(false)), Player::new(protocol(false)));
    one.look_for(&server.url, "", folder.path(), "versus");
    run_until(&mut [&mut one], "searching", SOON, |g| searching(g[0]));
    two.look_for(&server.url, "", folder.path(), "versus");
    let online = |games: &[&Game]| games.iter().all(|g| g.status == wire::NET_ONLINE);
    run_until(&mut [&mut one, &mut two], "matched", SOON, online);
    assert_eq!(one.client().room_id(), two.client().room_id());
    for player in [&one, &two] {
        let game = player.game();
        assert!(!game.owns && game.waited == 0.0, "{}", game.waited);
        assert!(entered_room(&game.statuses, wire::NET_SEARCHING), "{:?}", game.statuses);
    }
    run_until(&mut [&mut one, &mut two], "seated", SOON, |_| {
        seats.lock().unwrap().len() == 2
    });
    let mut teams: Vec<_> = seats.lock().unwrap().iter().map(|(_, team)| *team).collect();
    teams.sort();
    assert_eq!(teams, [Some(0), Some(1)]);

    let mut three = Player::new(protocol(false));
    three.sign_in(&server.url, "", folder.path(), "versus");
    run_until(&mut [&mut one, &mut two, &mut three], "in a room", SOON, |g| {
        g[2].status == wire::NET_ONLINE
    });
    assert_ne!(three.client().room_id(), one.client().room_id());
}

#[test]
fn a_search_that_is_given_up_matches_nobody() {
    let server = matching(
        free_port(),
        Db::open_in_memory(),
        2,
        1,
        Duration::from_secs(60),
        Seats::default(),
    );
    let folder = tempfile::tempdir().unwrap();
    let mut one = Player::new(protocol(false));
    one.look_for(&server.url, "", folder.path(), "versus");
    run_until(&mut [&mut one], "searching", SOON, |g| searching(g[0]));
    one.command(wire::NET_SIGN_OUT, &[]);
    run_until(&mut [&mut one], "out", SOON, |g| !g[0].owns);
    // The one who has looked longest is matched first: the first ticket would get one of these two, were it still there.
    let (mut two, mut three) = (Player::new(protocol(false)), Player::new(protocol(false)));
    two.look_for(&server.url, "", folder.path(), "versus");
    three.look_for(&server.url, "", folder.path(), "versus");
    run_until(&mut [&mut one, &mut two, &mut three], "matched", SOON, |g| {
        g[1].status == wire::NET_ONLINE && g[2].status == wire::NET_ONLINE
    });
    assert_eq!(two.client().room_id(), three.client().room_id());
    let game = one.game();
    assert_eq!(
        (game.owns, game.status, game.why.as_str()),
        (false, wire::NET_OFFLINE, "")
    );
}

#[test]
fn a_search_that_finds_nobody_ends_offline() {
    let server = matching(
        free_port(),
        Db::open_in_memory(),
        2,
        1,
        Duration::from_secs(2),
        Seats::default(),
    );
    let folder = tempfile::tempdir().unwrap();
    let mut player = Player::new(protocol(false));
    player.look_for(&server.url, "", folder.path(), "versus");
    run_until(&mut [&mut player], "given up", SOON, |g| gave_up(g[0]));
    let game = player.game();
    assert_eq!((game.why.as_str(), game.waited), ("no match found", 0.0));
    assert!(
        game.statuses.ends_with(&[wire::NET_SEARCHING, wire::NET_OFFLINE]),
        "{:?}",
        game.statuses
    );
}

#[test]
fn a_match_that_is_lost_is_over() {
    let (port, db) = (free_port(), Db::open_in_memory());
    let first = matching(port, db.clone(), 2, 1, Duration::from_secs(60), Seats::default());
    let folder = tempfile::tempdir().unwrap();
    let (mut one, mut two) = (Player::new(protocol(false)), Player::new(protocol(false)));
    one.look_for(&first.url, "", folder.path(), "versus");
    two.look_for(&first.url, "", folder.path(), "versus");
    let online = |games: &[&Game]| games.iter().all(|g| g.status == wire::NET_ONLINE);
    run_until(&mut [&mut one, &mut two], "matched", SOON, online);
    drop(first);
    let _second = matching(port, db, 2, 1, Duration::from_secs(60), Seats::default());
    let over = |games: &[&Game]| games.iter().all(|g| g.status == wire::NET_OFFLINE && !g.why.is_empty());
    run_until(&mut [&mut one, &mut two], "over", Duration::from_secs(60), over);
    // Quick play would ask for another room after two seconds.
    run_for(&mut [&mut one, &mut two], Duration::from_secs(5));
    for player in [&one, &two] {
        let game = player.game();
        assert_eq!(
            (game.owns, game.status),
            (false, wire::NET_OFFLINE),
            "{:?} {}",
            game.statuses,
            game.why
        );
        drop(game);
        assert!(matches!(player.client().state(), ConnectionState::Failed(_)));
    }
}
