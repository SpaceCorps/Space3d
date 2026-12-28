use super::*;

#[test]
fn saved_data_is_there_in_the_next_run() {
    let server = server(free_port(), Db::open_in_memory());
    let (url, folder) = (&server.url, tempfile::tempdir().unwrap());
    let mut player = Player::new(protocol(false));
    // No room is needed, and the calls are answered in their order.
    let data = |player: &Player, op, id, texts: &[&str]| player.data(op, url, "", folder.path(), id, texts);
    data(&player, wire::NET_LOAD, 1, &["settings"]);
    data(&player, wire::NET_SAVE, 2, &["settings", "dark"]);
    data(&player, wire::NET_LOAD, 3, &["settings"]);
    data(&player, wire::NET_SAVE, 4, &["progress", "9"]);
    data(&player, wire::NET_SAVE, 5, &["settings", &"v".repeat(16 * 1024 + 1)]);
    assert_eq!(
        player.answers(5),
        [
            done(1),
            done(2),
            value(3, "dark"),
            failed(4, "only the server writes this key"),
            failed(5, "a value is at most 16 KiB of text"),
        ]
    );
    // The same account in the next run, with the longest value.
    drop(player);
    let mut player = Player::new(protocol(false));
    data(&player, wire::NET_LOAD, 1, &["settings"]);
    assert_eq!(player.answers(1), [value(1, "dark")]);
    let long = "é".repeat(8 * 1024);
    data(&player, wire::NET_SAVE, 2, &["settings", &long]);
    data(&player, wire::NET_LOAD, 3, &["settings"]);
    assert_eq!(player.answers(2), [done(2), value(3, &long)]);
}

#[test]
fn a_new_name_is_kept_and_saved_data_goes_with_the_sign_in() {
    let server = server(free_port(), Db::open_in_memory());
    let (url, folder) = (&server.url, tempfile::tempdir().unwrap());
    let mut player = Player::new(protocol(false));
    // Asked while the sign-in is under way: it waits for that session.
    player.sign_in(url, "", folder.path(), "play");
    player.data(wire::NET_SAVE, url, "", folder.path(), 1, &["settings", "mine"]);
    assert_eq!(player.answers(1), [done(1)]);
    run_until(&mut [&mut player], "in a room", SOON, |g| {
        g[0].status == wire::NET_ONLINE
    });
    player.data(wire::NET_NAME, url, "Dana", folder.path(), 0, &[]);
    run_until(&mut [&mut player], "renamed", SOON, |g| g[0].name == "Dana");
    drop(player);

    // Without a room too: the session of a load takes the new name.
    let mut player = Player::new(protocol(false));
    player.data(wire::NET_LOAD, url, "", folder.path(), 1, &["settings"]);
    assert_eq!(player.answers(1), [value(1, "mine")]);
    assert_eq!(player.game().name, "Dana");
    player.data(wire::NET_NAME, url, "Eve", folder.path(), 0, &[]);
    player.data(wire::NET_LOAD, url, "", folder.path(), 2, &["settings"]);
    assert_eq!(player.answers(1), [value(2, "mine")]);
    drop(player);

    let mut player = Player::new(protocol(false));
    player.sign_in(url, "", folder.path(), "play");
    run_until(&mut [&mut player], "in a room", SOON, |g| {
        g[0].status == wire::NET_ONLINE
    });
    assert_eq!(player.game().name, "Eve");
}

#[test]
fn what_cannot_be_read_says_why() {
    let folder = tempfile::tempdir().unwrap();
    let mut player = Player::new(protocol(false));
    let nobody = format!("http://127.0.0.1:{}", free_port());
    for (id, url) in [(1, "ws://127.0.0.1:1/play"), (2, "http://192.168.0.2"), (3, &nobody)] {
        player.data(wire::NET_LOAD, url, "", folder.path(), id, &["settings"]);
    }
    let answers = player.answers(3);
    assert_eq!(
        answers[0],
        failed(1, "saved data needs a server with accounts: connect with https://host")
    );
    assert_eq!((answers[1].0, answers[1].1), (2, wire::DATA_FAILED));
    assert!(
        answers[1].2.ends_with("Write https://host or https://host:port"),
        "{}",
        answers[1].2
    );
    assert_eq!(answers[2], failed(3, &format!("cannot reach {nobody}")));
}

#[test]
fn a_reason_from_a_server_is_cut_to_what_an_answer_holds() {
    // Longer than the 64 KiB that an answer to C# has room for.
    let body = format!(r#"{{"code":"broken","message":"{}"}}"#, "é".repeat(50_000));
    let server = Fake::start(move |_| Answer::json(400, body.clone()));
    let folder = tempfile::tempdir().unwrap();
    let mut player = Player::new(protocol(false));
    player.data(wire::NET_LOAD, &server.url, "", folder.path(), 1, &["settings"]);
    assert_eq!(player.answers(1), [failed(1, &"é".repeat(512))]);
}

#[test]
fn new_names_take_no_room_from_loads_and_saves() {
    let server = server(free_port(), Db::open_in_memory());
    let (url, folder) = (&server.url, tempfile::tempdir().unwrap());
    let mut player = Player::new(protocol(false));
    // All in one tick, as of `Net.Name` set again and again while a load is under way.
    player.data(wire::NET_LOAD, url, "", folder.path(), 1, &["settings"]);
    for n in 1..=100 {
        player.data(wire::NET_NAME, url, &format!("Name{n}"), folder.path(), 0, &[]);
    }
    player.data(wire::NET_LOAD, url, "", folder.path(), 2, &["settings"]);
    assert_eq!(player.answers(2), [done(1), done(2)]);
    assert_eq!(player.game().name, "Name100");
}

/// Only the newest of the new names counts. It goes after what was asked before it, which `Net` wrote with the name of
/// that time: a load that signs in first would else name the account as it was called then.
#[test]
fn a_name_set_after_a_load_is_the_one_kept() {
    let server = server(free_port(), Db::open_in_memory());
    let (url, folder) = (&server.url, tempfile::tempdir().unwrap());
    let mut player = Player::new(protocol(false));
    // All in one tick, before the first sign-in.
    player.data(wire::NET_NAME, url, "Ann", folder.path(), 0, &[]);
    player.data(wire::NET_LOAD, url, "Ann", folder.path(), 1, &["settings"]);
    player.data(wire::NET_NAME, url, "Bob", folder.path(), 0, &[]);
    player.data(wire::NET_LOAD, url, "Bob", folder.path(), 2, &["settings"]);
    assert_eq!(player.answers(2), [done(1), done(2)]);
    assert_eq!(player.game().name, "Bob");
}

/// Two sign-ins at once on a new device would each make a secret, so one waits for the session of the other.
#[test]
fn a_load_and_a_sign_in_into_a_room_sign_in_once_between_them() {
    for load_first in [false, true] {
        // A server that takes requests and never answers them.
        let silent = TcpListener::bind("127.0.0.1:0").unwrap();
        silent.set_nonblocking(true).unwrap();
        let url = format!("http://{}", silent.local_addr().unwrap());
        let folder = tempfile::tempdir().unwrap();
        let mut player = Player::new(protocol(false));
        let call = |player: &Player, load: bool| {
            if load {
                player.data(wire::NET_LOAD, &url, "", folder.path(), 1, &["settings"]);
            } else {
                player.sign_in(&url, "", folder.path(), "play");
            }
        };
        call(&player, load_first);
        // A new device makes its secret before it asks, and a busy machine takes a while for that. The first request
        // is held open: closing it would end that sign-in, and the other call would try for itself.
        let started = Instant::now();
        let _first = loop {
            if let Ok((request, _)) = silent.accept() {
                break request;
            }
            assert!(started.elapsed() < SOON, "no sign-in, the load first: {load_first}");
            run_for(&mut [&mut player], Duration::from_millis(4));
        };
        call(&player, !load_first);
        run_for(&mut [&mut player], Duration::from_millis(700));
        let second = silent.accept().map(|_| ());
        assert!(
            second.is_err_and(|err| err.kind() == std::io::ErrorKind::WouldBlock),
            "a second sign-in, the load first: {load_first}"
        );
    }
}

/// Fault 5 of the design: what could not be read must not look like nothing saved, or a room would write its defaults
/// over the player's progress.
#[test]
fn a_room_is_told_when_saved_data_cannot_be_read() {
    let (db, told) = (Db::open_in_memory(), Told::default());
    let arena = Arena(protocol(false), Some(told.clone()), Seats::default());
    let server = Server::start(arena, free_port(), db.clone());
    let folder = tempfile::tempdir().unwrap();
    let join = |name: &str, joins: usize| {
        let mut player = Player::new(protocol(false));
        player.sign_in(&server.url, name, folder.path(), "play");
        run_until(&mut [&mut player], "answered", SOON, |g| {
            g[0].status == wire::NET_ONLINE && told.lock().unwrap().len() == joins
        });
        player
    };
    let _one = join("one", 1);
    let progress = vec!["progress".to_owned()];
    assert_eq!(*told.lock().unwrap(), [(progress.clone(), 0, false)]);
    db.blocking().execute_batch("DROP TABLE player_data").unwrap();
    let _two = join("two", 2);
    assert_eq!(told.lock().unwrap()[1], (progress, 0, true));
}
