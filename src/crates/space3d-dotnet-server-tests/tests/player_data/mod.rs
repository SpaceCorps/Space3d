use super::*;

#[test]
fn a_room_loads_one_key_of_a_player_at_a_time_and_is_told_what_is_there() {
    let game = game();
    let mut h = server(&game);
    let alice = join(&mut h, game.schema(), "alice");
    joined_up(&mut h, &[alice]);
    let player = h.player(alice);
    let mut reader = EventReader::default();
    let words = ["load settings", "load progress", "load nothing", "load settings"];
    assert_eq!(exchange(&mut h, alice, &mut reader, &words), [] as [&str; 0]);
    // One at a time: the engine's answer names the key, not the request.
    assert_eq!(asked(&mut h), [(player, "load settings".to_owned())]);
    let answers = [
        ("settings", Some("dark".into()), false, "1 0 dark"),
        (
            "progress",
            Some(serde_json::json!({ "level": 3 })),
            false,
            "2 0 {\"level\":3}",
        ),
        ("nothing", None, false, "3 1 "),
        // Not read: that is not the same as nothing saved.
        ("settings", None, true, "4 2 "),
    ];
    for (key, value, failed, told) in answers {
        // An answer for another key is not this load's.
        answer(&mut h, player, "other", None, false);
        answer(&mut h, player, key, value, failed);
        assert_eq!(listen(&mut h, alice, &mut reader, 60), [told]);
        asked(&mut h);
    }
}

#[test]
fn a_load_that_nothing_answers_fails_after_a_while() {
    let game = game();
    let mut h = server(&game);
    let alice = join(&mut h, game.schema(), "alice");
    joined_up(&mut h, &[alice]);
    let mut reader = EventReader::default();
    say(&mut h, alice, text("load settings"));
    assert_eq!(listen(&mut h, alice, &mut reader, 14 * 60), [] as [&str; 0]);
    assert_eq!(listen(&mut h, alice, &mut reader, 3 * 60), ["1 2 "]);
}

#[test]
fn a_player_who_left_is_told_nothing_and_their_answer_is_no_later_ones() {
    let game = game();
    let mut h = server(&game);
    let alice = join(&mut h, game.schema(), "alice");
    let bob = join(&mut h, game.schema(), "bob");
    joined_up(&mut h, &[alice, bob]);
    let player = h.player(alice);
    say(&mut h, alice, text("load settings"));
    h.step_ticks(30);
    assert_eq!(asked(&mut h), [(player, "load settings".to_owned())]);
    h.client_mut(alice).resources.expect_mut::<NetClient>().disconnect();
    let mut reader = EventReader::default();
    assert_eq!(listen(&mut h, bob, &mut reader, 30), [] as [&str; 0]);
    // What `left` saved for her is written all the same.
    assert_eq!(asked(&mut h), [(player, "save last \"left\"".to_owned())]);

    // She is back before the answer of before came: that one is not the answer of her new load.
    let again = join(&mut h, game.schema(), "alice");
    joined_up(&mut h, &[again, bob]);
    assert_eq!(h.player(again), player);
    say(&mut h, again, text("load settings"));
    assert_eq!(listen(&mut h, bob, &mut reader, 30), [] as [&str; 0]);
    assert_eq!(asked(&mut h), [], "it waits");
    answer(&mut h, player, "settings", Some("old".into()), false);
    assert_eq!(listen(&mut h, bob, &mut reader, 30), [] as [&str; 0]);
    assert_eq!(asked(&mut h), [(player, "load settings".to_owned())]);
    answer(&mut h, player, "settings", Some("new".into()), false);
    assert_eq!(listen(&mut h, bob, &mut reader, 30), ["2 0 new"]);
}

#[test]
fn a_room_saves_what_it_is_told_and_refuses_what_is_no_key_or_too_long() {
    let game = game();
    let mut h = server(&game);
    let alice = join(&mut h, game.schema(), "alice");
    joined_up(&mut h, &[alice]);
    let player = h.player(alice);
    let mut reader = EventReader::default();
    assert_eq!(
        exchange(&mut h, alice, &mut reader, &["save progress level 3"]),
        [] as [&str; 0]
    );
    assert_eq!(asked(&mut h), [(player, "save progress \"level 3\"".to_owned())]);
    let words = ["save bad/key x", "load bad/key", "load ", "save . x", "load .."];
    assert_eq!(exchange(&mut h, alice, &mut reader, &words), ["refused"; 5]);
    assert_eq!(asked(&mut h), []);
    assert_eq!(exchange(&mut h, alice, &mut reader, &["big"]), ["big 1 0"]);
    let most = "a".repeat(16 * 1024);
    assert_eq!(asked(&mut h), [(player, format!("save big \"{most}\""))]);
}
