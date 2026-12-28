use super::*;

#[test]
fn a_room_submits_scores_and_lets_newcomers_in_or_not() {
    let game = game();
    let mut h = server(&game);
    let alice = join(&mut h, game.schema(), "alice");
    joined_up(&mut h, &[alice]);
    let player = h.player(alice);
    let mut reader = EventReader::default();
    // A board keeps each player's highest, so a score that is not higher than an earlier one does not go out.
    let words = [
        "score arena.points 12",
        "score bad/board 1",
        "score .. 2",
        "score arena.points 12",
        "score arena.points 5",
        "score arena.points 13",
        "score arena.wins 1",
        "who",
        "open?",
    ];
    assert_eq!(
        exchange(&mut h, alice, &mut reader, &words),
        ["refused", "refused", "-1 1500", "open 1"]
    );
    let sent = ["score arena.points 12", "score arena.points 13", "score arena.wins 1"];
    assert_eq!(asked(&mut h), sent.map(|score| (player, score.to_owned())));

    assert_eq!(exchange(&mut h, alice, &mut reader, &["shut", "open?"]), ["open 0"]);
    let bob = join(&mut h, game.schema(), "bob");
    is_refused(&mut h, bob);
    assert_eq!(exchange(&mut h, alice, &mut reader, &["open", "open?"]), ["open 1"]);
    let carol = join(&mut h, game.schema(), "carol");
    joined_up(&mut h, &[alice, carol]);
    // Each player has their own best.
    let mut other = EventReader::default();
    assert!(exchange(&mut h, carol, &mut other, &["score arena.points 5"]).is_empty());
    assert_eq!(asked(&mut h), [(h.player(carol), "score arena.points 5".to_owned())]);

    assert_eq!(
        exchange(&mut h, alice, &mut reader, &["close bye", "close "]),
        [] as [&str; 0]
    );
    let closes = ["close bye", "close closed by the game"].map(|why| (PlayerId(0), why.to_owned()));
    assert_eq!(asked(&mut h), closes);
}

#[test]
fn a_room_that_is_made_again_under_its_number_rates_its_match_too() {
    let protocol = game().schema().clone();
    let mut cluster = TestCluster::new(game(), TestClusterConfig::default());
    let players = ["alice", "bob", "carol", "dan"].map(|name| cluster.guest(name));
    // Four tickets for one room: two are used before it closes, two after.
    let tickets = [0, 1, 2, 3].map(|i| cluster.quick_play(&players[i], "play").expect("a room"));
    assert!(tickets.iter().all(|ticket| ticket.room_id == tickets[0].room_id));
    for pair in tickets.chunks(2) {
        let [a, b] = [0, 1].map(|i| enter(&mut cluster, &protocol, &pair[i]));
        connected(&mut cluster, &[a, b]);
        assert_eq!(hears(&mut cluster, a, "end"), "ended 1");
        send(cluster.client_mut(a), text("close over"));
        assert!(cluster.run_until(600, |c| matches!(c.client_net(a).state(), ConnectionState::Failed(_))));
        cluster.step_ticks(30);
    }
    ratings_are(&mut cluster, &players, &[1516.0, 1484.0, 1516.0, 1484.0]);
}

#[test]
fn a_server_that_stops_keeps_its_rooms_closed() {
    let protocol = game().schema().clone();
    let mut cluster = TestCluster::new(game(), TestClusterConfig::default());
    let alice = cluster.guest("alice");
    let ticket = cluster.quick_play(&alice, "play").expect("a room");
    let a = enter(&mut cluster, &protocol, &ticket);
    connected(&mut cluster, &[a]);
    assert_eq!(hears(&mut cluster, a, "open?"), "open 1");
    let server = cluster.game_server_app("gs-1").expect("the game server");
    server.resources.expect::<LifecycleHandle>().drain();
    cluster.step_ticks(30);
    assert_eq!(hears(&mut cluster, a, "open?"), "open 0");
    send(cluster.client_mut(a), text("open"));
    cluster.step_ticks(5);
    assert_eq!(hears(&mut cluster, a, "open?"), "open 0");
}
