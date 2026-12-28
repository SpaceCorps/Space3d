use super::*;

#[test]
fn a_room_moves_each_player_and_carries_messages() {
    let game = game();
    let mut h = server(&game);
    let alice = join(&mut h, game.schema(), "alice");
    let bob = join(&mut h, game.schema(), "bob");
    joined_up(&mut h, &[alice, bob]);

    // Alice walks to the right for a second and stands.
    h.client_mut(alice).resources.insert(keys(1.0, 0.0));
    h.step_ticks(6);
    let (on_client, on_server) = (mine(h.client(alice)).unwrap(), runner_of(&h, alice));
    assert!(
        pose(h.client(alice), on_client).position[0] > pose(h.server(), on_server).position[0],
        "her own client is ahead of the server: it predicts"
    );
    h.step_ticks(54);
    h.client_mut(alice).resources.insert(keys(0.0, 0.0));
    h.step_ticks(90);

    let at = pose(h.server(), on_server);
    assert!(at.position[0] > 4.0 && at.position[0] < 6.0, "{at:?}");
    let walked = steps(h.server(), on_server);
    assert!(walked >= 50, "{walked}");
    assert_eq!(pose(h.client(alice), on_client), at);
    assert_eq!(steps(h.client(alice), on_client), walked);
    let mispredicted = h.client(alice).resources.expect::<Events<Mispredicted>>();
    assert_eq!(EventReader::default().read(mispredicted).count(), 0);
    let seen_by_bob = h.client_entity(bob, on_server).expect("bob sees her");
    assert_eq!(pose(h.client(bob), seen_by_bob), at);
    assert_eq!(steps(h.client(bob), seen_by_bob), walked);
    assert_eq!(
        h.client(bob).world.get::<&space3d_core::Name>(seen_by_bob).unwrap().0,
        "alice"
    );
    // Bob did not move.
    assert_eq!(pose(h.server(), runner_of(&h, bob)).position, [0.0; 3]);

    say(&mut h, alice, text("hello"));
    assert!(h.run_until(120, |h| heard(h.client(bob)).is_some()));
    let (player, said, who) = heard(h.client(bob)).unwrap();
    assert_eq!((player, said.as_str()), (h.player(alice).0, "hello"));
    // The thing in the message is the same one on bob's side.
    let entity = h.client_net(bob).entity(NetId(who as u32));
    assert_eq!(entity, Some(seen_by_bob));
}

#[test]
fn a_player_who_leaves_and_comes_again_within_one_tick_keeps_a_runner() {
    let game = game();
    let mut h = server(&game);
    let first = join(&mut h, game.schema(), "alice");
    joined_up(&mut h, &[first]);
    // The second opens its link now, so that its hello arrives in the tick in which the first one's leave does.
    let second = join(&mut h, game.schema(), "alice");
    h.client_mut(second).update(Duration::from_millis(16));
    h.client_mut(first).resources.expect_mut::<NetClient>().disconnect();
    h.step();
    let happened = &h.server().resources;
    let left = EventReader::default()
        .read(happened.expect::<Events<PlayerLeft>>())
        .count();
    let came = EventReader::default()
        .read(happened.expect::<Events<PlayerJoined>>())
        .count();
    assert_eq!((left, came), (1, 1), "she left and came in one tick");
    h.step_ticks(60);
    assert!(mine(h.client(second)).is_some(), "her runner was taken away");
    assert_eq!(runners(h.client(second)), 1);
}

#[test]
fn a_game_built_from_other_code_is_refused_and_told_why() {
    let game = game();
    let mut h = server(&game);
    let other = Protocol::parse(&description(true, false)).unwrap();
    let eve = join(&mut h, &other, "eve");
    assert!(h.run_until(600, |h| matches!(h.client_net(eve).state(), ConnectionState::Failed(_))));
    let ConnectionState::Failed(FailReason::Rejected(reject)) = h.client_net(eve).state() else {
        panic!("{:?}", h.client_net(eve).state());
    };
    assert_eq!(reject.code, RejectCode::SchemaMismatch);
    assert!(
        reject
            .message
            .contains("client and server are built from different code"),
        "{}",
        reject.message
    );
}

#[test]
fn a_client_that_sends_no_message_of_the_game_is_thrown_out() {
    let game = game();
    let mut h = server(&game);
    let mallory = join(&mut h, game.schema(), "mallory");
    let alice = join(&mut h, game.schema(), "alice");
    joined_up(&mut h, &[mallory, alice]);
    // A text that says it has 30 bytes and has one.
    say(&mut h, mallory, vec![30, 0, b'a']);
    assert!(h.run_until(120, |h| matches!(
        h.client_net(mallory).state(),
        ConnectionState::Failed(_)
    )));
    assert!(matches!(
        h.client_net(mallory).state(),
        ConnectionState::Failed(FailReason::Disconnected(DisconnectCode::ProtocolViolation, _))
    ));
    // Their runner left with them.
    assert!(h.run_until(120, |h| runners(h.client(alice)) == 1));
    assert!(h.client_net(alice).is_connected());
}

#[test]
fn an_error_in_the_room_fails_the_room_with_its_text() {
    let game = game();
    let mut h = server(&game);
    let alice = join(&mut h, game.schema(), "alice");
    joined_up(&mut h, &[alice]);
    say(&mut h, alice, text("crash"));
    // The engine catches this panic and rebuilds the room.
    let panic = catch_unwind(AssertUnwindSafe(|| h.step_ticks(30))).expect_err("the room fails");
    let said = panic.downcast_ref::<String>().expect("a message");
    assert!(
        said.contains("a message handler: System.InvalidOperationException: boom"),
        "{said}"
    );
}

#[test]
fn a_thing_that_a_player_names_in_their_input_is_the_rooms_own() {
    let game = game_of(description(false, true));
    let mut h = server(&game);
    let alice = join(&mut h, game.schema(), "alice");
    let bob = join(&mut h, game.schema(), "bob");
    joined_up(&mut h, &[alice, bob]);

    // Alice aims at bob's runner by the number her client knows it by, and walks: the movement does not get it.
    let bobs = runner_of(&h, bob);
    let seen = h.client_entity(alice, bobs).expect("alice sees him");
    let number = h.client_net(alice).net_id(seen).expect("its number");
    let input = [
        &1.0f32.to_le_bytes()[..],
        &0.0f32.to_le_bytes(),
        &u64::from(number.0).to_le_bytes(),
    ]
    .concat();
    h.client_mut(alice).resources.insert(Keys(CsInput::new(&input)));
    h.step_ticks(30);
    assert!(pose(h.server(), runner_of(&h, alice)).position[0] > 1.0);

    say(&mut h, alice, text("aim"));
    assert!(h.run_until(120, |h| heard(h.client(bob)).is_some()));
    let (_, _, who) = heard(h.client(bob)).unwrap();
    assert_eq!(h.client_net(bob).entity(NetId(who as u32)), mine(h.client(bob)));
}

#[test]
fn a_long_name_is_cut_and_does_not_stop_the_room() {
    let game = game();
    let mut h = server(&game);
    let alice = join(&mut h, game.schema(), "alice");
    joined_up(&mut h, &[alice]);
    say(&mut h, alice, text("name"));
    h.step_ticks(30);
    let longest = h
        .server()
        .world
        .query::<&space3d_core::Name>()
        .iter()
        .map(|name| name.0.clone())
        .max_by_key(String::len);
    // 42 of the 60: as many whole characters as go into 128 bytes.
    assert_eq!(longest, Some("\u{20ac}".repeat(42)));
}

#[test]
fn a_number_that_the_movement_cannot_keep_does_not_stay() {
    let game = game_of(description(true, false));
    let mut h = server(&game);
    let alice = join(&mut h, game.schema(), "alice");
    joined_up(&mut h, &[alice]);
    h.client_mut(alice).resources.insert(keys(1000.0, 0.0));
    h.step_ticks(10);
    let thing = runner_of(&h, alice);
    let state = h.server().world.get::<&StateSlot<0>>(thing).unwrap().bytes().to_vec();
    assert!(u32::from_le_bytes(state[..4].try_into().unwrap()) > 0, "it moved");
    assert_eq!(state[4..], 0.0f32.to_le_bytes());
}

#[test]
fn the_limit_of_messages_is_one_for_all_kinds_together() {
    let game = game();
    let spec = game.dev_room_spec();
    let mut config = HarnessConfig::default();
    config.server.game_id = game.game_id().to_owned();
    // More than the engine's limit of one kind (30 a second, 60 at once).
    config.server.limits.messages_per_sec = 500;
    let mut h = NetHarness::new(config, |app| {
        game.protocol(app);
        game.build_room(app, &spec);
    });
    let alice = join(&mut h, game.schema(), "alice");
    let bob = join(&mut h, game.schema(), "bob");
    joined_up(&mut h, &[alice, bob]);
    let mut reader = EventReader::default();
    let mut heard = 0;
    for tick in 0..60 {
        // 100 within four ticks: a packet holds only so many.
        if tick < 4 {
            for _ in 0..25 {
                say(&mut h, alice, text("hi"));
            }
        }
        h.step();
        let events = h.client(bob).resources.expect::<Events<FromServer<MessageSlot<0>>>>();
        heard += reader.read(events).count();
    }
    assert_eq!(heard, 100);
    assert!(h.client_net(alice).is_connected());
}
