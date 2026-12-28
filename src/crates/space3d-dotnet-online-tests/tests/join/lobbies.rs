use super::*;

/// The player is in a lobby with so many in it.
fn gathered(game: &Game, count: usize) -> bool {
    game.status == wire::NET_LOBBY && game.lobby.as_ref().is_some_and(|lobby| lobby.members.len() == count)
}

fn all_online(games: &[&Game]) -> bool {
    games.iter().all(|g| g.status == wire::NET_ONLINE)
}

#[test]
fn two_gather_in_a_lobby_by_its_code_and_get_a_room_that_is_theirs_alone() {
    let (port, db, seats) = (free_port(), Db::open_in_memory(), Seats::default());
    let first = Server::start(Arena(protocol(false), None, seats.clone()), port, db.clone());
    let folder = tempfile::tempdir().unwrap();
    let (mut one, mut two) = (Player::new(protocol(false)), Player::new(protocol(false)));
    one.host(&first.url, folder.path(), "play", 4);
    run_until(&mut [&mut one], "hosting", SOON, |g| gathered(g[0], 1));
    // A code counts in small letters too.
    two.join(&first.url, folder.path(), &one.code().to_lowercase());
    run_until(&mut [&mut one, &mut two], "gathered", SOON, |g| {
        gathered(g[0], 2) && gathered(g[1], 2)
    });
    {
        let (host, guest) = (one.game(), two.game());
        let (host, guest) = (host.lobby.as_ref().unwrap(), guest.lobby.as_ref().unwrap());
        assert!(host.hosting && !guest.hosting);
        assert_eq!(host.members, guest.members);
        assert_eq!(host.members, [(host.me, false, true), (guest.me, false, false)]);
    }
    let ready = |games: &[&Game], ready: bool| {
        let lobbies = games.iter().map(|g| g.lobby.as_ref().unwrap());
        lobbies.into_iter().all(|lobby| lobby.members[1].1 == ready)
    };
    two.ready(true);
    run_until(&mut [&mut one, &mut two], "ready", SOON, |g| ready(g, true));
    two.ready(false);
    run_until(&mut [&mut one, &mut two], "not ready", SOON, |g| ready(g, false));
    // Only the host starts it.
    two.start_lobby();
    run_for(&mut [&mut one, &mut two], Duration::from_secs(2));
    assert!(gathered(&one.game(), 2) && gathered(&two.game(), 2));

    one.start_lobby();
    run_until(&mut [&mut one, &mut two], "in the room", SOON, all_online);
    assert_eq!(one.client().room_id(), two.client().room_id());
    for player in [&one, &two] {
        let game = player.game();
        assert!(!game.owns && game.lobby.is_none(), "{:?}", game.lobby);
        assert!(entered_room(&game.statuses, wire::NET_LOBBY), "{:?}", game.statuses);
    }
    run_until(&mut [&mut one, &mut two], "seated", SOON, |_| {
        seats.lock().unwrap().len() == 2
    });
    assert!(seats.lock().unwrap().iter().all(|(_, team)| team.is_none()));

    // The room is the lobby's: once it is lost, there is no other one like it.
    drop(first);
    let _second = server(port, db);
    let over = |games: &[&Game]| games.iter().all(|g| g.status == wire::NET_OFFLINE && !g.why.is_empty());
    run_until(&mut [&mut one, &mut two], "over", Duration::from_secs(60), over);
    run_for(&mut [&mut one, &mut two], Duration::from_secs(5));
    for player in [&one, &two] {
        assert_eq!(player.game().status, wire::NET_OFFLINE);
        assert!(matches!(player.client().state(), ConnectionState::Failed(_)));
    }
}

#[test]
fn a_lobby_is_left_and_closed_and_says_why_one_cannot_get_in() {
    let server = server(free_port(), Db::open_in_memory());
    let folder = tempfile::tempdir().unwrap();
    let [mut one, mut two, mut three] = [(); 3].map(|()| Player::new(protocol(false)));
    one.host(&server.url, folder.path(), "play", 2);
    run_until(&mut [&mut one], "hosting", SOON, |g| gathered(g[0], 1));
    let code = one.code();
    two.join(&server.url, folder.path(), &code);
    run_until(&mut [&mut one, &mut two], "gathered", SOON, |g| gathered(g[0], 2));
    three.join(&server.url, folder.path(), &code);
    run_until(&mut [&mut one, &mut two, &mut three], "full", SOON, |g| gave_up(g[2]));
    assert_eq!(three.game().why, "lobby full");

    // A guest leaves, and the host has the lobby to themselves again.
    two.command(wire::NET_SIGN_OUT, &[]);
    run_until(&mut [&mut one, &mut two], "left", SOON, |g| {
        gathered(g[0], 1) && !g[1].owns
    });
    assert!(two.game().lobby.is_none() && two.game().why.is_empty());

    // The host leaves, and it closes.
    two.join(&server.url, folder.path(), &code);
    run_until(&mut [&mut one, &mut two], "back", SOON, |g| {
        gathered(g[0], 2) && gathered(g[1], 2)
    });
    one.command(wire::NET_SIGN_OUT, &[]);
    run_until(&mut [&mut one, &mut two], "closed", SOON, |g| gave_up(g[1]));
    assert_eq!(two.game().why, "the lobby was closed");
    assert!(two.game().lobby.is_none());
    three.join(&server.url, folder.path(), &code);
    run_until(&mut [&mut three], "refused", SOON, |g| {
        gave_up(g[0]) && g[0].why == "lobby not found"
    });
}

#[test]
fn a_guest_who_gets_ready_as_the_host_starts_gets_into_the_room() {
    let server = server(free_port(), Db::open_in_memory());
    let folder = tempfile::tempdir().unwrap();
    let (mut one, mut two) = (Player::new(protocol(false)), Player::new(protocol(false)));
    one.host(&server.url, folder.path(), "play", 4);
    run_until(&mut [&mut one], "hosting", SOON, |g| gathered(g[0], 1));
    two.join(&server.url, folder.path(), &one.code());
    run_until(&mut [&mut one, &mut two], "gathered", SOON, |g| {
        gathered(g[0], 2) && gathered(g[1], 2)
    });
    // The guest presses Ready, and before their program says so to the server, the host has started.
    two.ready(true);
    run_until(&mut [&mut two], "pressed", SOON, |g| g[0].commands.is_empty());
    one.start_lobby();
    run_until(&mut [&mut one], "the host in the room", SOON, all_online);
    run_until(&mut [&mut one, &mut two], "both in the room", SOON, all_online);
    assert_eq!(one.client().room_id(), two.client().room_id());
}

#[test]
fn a_start_that_no_server_takes_says_why_and_the_lobby_goes_on() {
    let server = server(free_port(), Db::open_in_memory());
    let folder = tempfile::tempdir().unwrap();
    // Another build of the game, of which the server has no room.
    let (mut one, mut two) = (Player::new(protocol(true)), Player::new(protocol(true)));
    one.host(&server.url, folder.path(), "play", 4);
    run_until(&mut [&mut one], "hosting", SOON, |g| gathered(g[0], 1));
    one.start_lobby();
    let why = "no room on the server for the lobby: it may be full, or run another version of the game";
    run_until(&mut [&mut one], "told", SOON, |g| g[0].why == why);
    assert!(gathered(&one.game(), 1));
    // The lobby goes on: another comes into it.
    two.join(&server.url, folder.path(), &one.code());
    run_until(&mut [&mut one, &mut two], "gathered", SOON, |g| {
        gathered(g[0], 2) && gathered(g[1], 2)
    });
}

/// What a player service that has one lobby answers: the session of its host, and the lobby.
const SESSION: &str = r#"{"access_token":"a","access_expires_ms":9999999999999,"refresh_token":"r",
    "refresh_expires_ms":9999999999999,"profile":{"player_id":"0000000000000007","display_name":"ann","kind":"guest",
    "rating":1500,"created_ms":0}}"#;
const LOBBY: &str = r#"{"lobby_id":"L1","code":"ABCDEF","host":"0000000000000007","mode":"play","max_players":4,
    "members":[{"player_id":"0000000000000007","display_name":"ann","ready":false}],"phase":"open"}"#;

#[test]
fn a_refused_start_is_not_sent_again_in_every_frame() {
    let server = Fake::start(|path| match path {
        "/v1/auth/guest" => Answer::json(200, SESSION),
        "/v1/lobbies/L1/start" => Answer::json(429, r#"{"code":"rate_limited","message":"slow down"}"#),
        _ => Answer::json(200, LOBBY),
    });
    let folder = tempfile::tempdir().unwrap();
    let mut player = Player::new(protocol(false));
    player.host(&server.url, folder.path(), "play", 4);
    run_until(&mut [&mut player], "hosting", SOON, |g| gathered(g[0], 1));
    // A game that asks for the start in every tick.
    let from = Instant::now();
    while from.elapsed() < Duration::from_secs(5) {
        player.start_lobby();
        run_for(&mut [&mut player], Duration::from_millis(16));
    }
    assert_eq!(player.game().why, "too many tries, wait a moment");
    let asked = server.asked();
    let starts = asked.iter().filter(|path| path.ends_with("/start")).count();
    let questions = asked.iter().filter(|path| path.contains("?wait=")).count();
    assert!((2..=4).contains(&starts), "{starts} starts in 5 seconds");
    assert!(questions >= 6, "{questions} questions about the lobby in 5 seconds");
}

#[test]
fn a_lobby_is_kept_while_the_server_does_not_answer() {
    let down = Arc::new(AtomicBool::new(false));
    let seen = down.clone();
    let server = Fake::start(move |path| match path {
        "/v1/auth/guest" => Answer::json(200, SESSION),
        _ if seen.load(Relaxed) => Answer::json(503, r#"{"code":"unavailable","message":"not now"}"#),
        _ => Answer::json(200, LOBBY),
    });
    let folder = tempfile::tempdir().unwrap();
    let mut player = Player::new(protocol(false));
    player.host(&server.url, folder.path(), "play", 4);
    run_until(&mut [&mut player], "hosting", SOON, |g| gathered(g[0], 1));
    down.store(true, Relaxed);
    run_until(&mut [&mut player], "told", SOON, |g| g[0].why == "not now");
    assert!(gathered(&player.game(), 1));
    down.store(false, Relaxed);
    run_until(&mut [&mut player], "heard again", SOON, |g| {
        g[0].why.is_empty() && gathered(g[0], 1)
    });
}

#[test]
fn a_lobby_is_gone_with_the_server_that_had_it() {
    let (port, db) = (free_port(), Db::open_in_memory());
    let first = server(port, db.clone());
    let folder = tempfile::tempdir().unwrap();
    let mut player = Player::new(protocol(false));
    player.host(&first.url, folder.path(), "play", 4);
    run_until(&mut [&mut player], "hosting", SOON, |g| gathered(g[0], 1));
    drop(first);
    let _second = server(port, db);
    run_until(&mut [&mut player], "over", Duration::from_secs(60), |g| gave_up(g[0]));
    assert_eq!(
        player.game().why,
        "the lobby is gone, or this player was away from it too long"
    );
    assert!(player.game().lobby.is_none());
}

#[test]
fn a_lobby_that_is_still_being_made_is_left_once_it_is_there() {
    let server = Fake::start(|path| match path {
        "/v1/auth/guest" => Answer::json(200, SESSION),
        "/v1/lobbies" => {
            std::thread::sleep(Duration::from_secs(1));
            Answer::json(200, LOBBY)
        }
        _ => Answer::json(200, LOBBY),
    });
    let folder = tempfile::tempdir().unwrap();
    let mut player = Player::new(protocol(false));
    player.host(&server.url, folder.path(), "play", 4);
    run_until(&mut [&mut player], "asked", SOON, |_| {
        server.asked().iter().any(|path| path == "/v1/lobbies")
    });
    player.command(wire::NET_SIGN_OUT, &[]);
    run_until(&mut [&mut player], "left", SOON, |g| {
        !g[0].owns && server.asked().iter().any(|path| path == "/v1/lobbies/L1/leave")
    });
    assert!(player.game().lobby.is_none());
}

#[test]
fn going_elsewhere_or_loading_the_game_again_leaves_the_lobby() {
    let server = server(free_port(), Db::open_in_memory());
    let folder = tempfile::tempdir().unwrap();
    let (mut one, mut two) = (Player::new(protocol(false)), Player::new(protocol(false)));
    one.host(&server.url, folder.path(), "play", 4);
    run_until(&mut [&mut one], "hosting", SOON, |g| gathered(g[0], 1));
    let code = one.code();
    two.join(&server.url, folder.path(), &code);
    run_until(&mut [&mut one, &mut two], "gathered", SOON, |g| gathered(g[0], 2));
    // The guest asks for a room of quick play instead.
    two.sign_in(&server.url, "", folder.path(), "play");
    run_until(&mut [&mut one, &mut two], "elsewhere", SOON, |g| {
        gathered(g[0], 1) && g[1].status == wire::NET_ONLINE
    });
    two.join(&server.url, folder.path(), &code);
    run_until(&mut [&mut one, &mut two], "back", SOON, |g| {
        gathered(g[0], 2) && gathered(g[1], 2)
    });
    // The host's program loads its game again, as after a change of its code.
    one.app.resources.expect_mut::<Bridge>().begin();
    run_until(&mut [&mut one, &mut two], "closed", SOON, |g| gave_up(g[1]));
    assert_eq!(two.game().why, "the lobby was closed");
}
