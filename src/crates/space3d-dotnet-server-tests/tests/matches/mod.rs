use super::*;

#[test]
fn quick_play_keeps_out_of_a_matched_room() {
    let protocol = game().schema().clone();
    let mut config = TestClusterConfig::default();
    // Two teams of two that start with two players: a matched room with seats to spare.
    config.server.matchmaking.queues = vec![QueueConfig {
        name: "pairs".into(),
        mode: "play".into(),
        teams: 2,
        team_size: 2,
        min_players: 2,
        max_wait: Duration::from_secs(1),
        ..Default::default()
    }];
    let mut cluster = TestCluster::new(game(), config);
    let players = ["alice", "bob", "carol"].map(|name| cluster.guest(name));
    let matched = cluster.matchmake(&[&players[0], &players[1]], "pairs");
    assert_eq!(matched[0].room_id, matched[1].room_id);
    let clients = [0, 1].map(|i| enter(&mut cluster, &protocol, &matched[i]));
    connected(&mut cluster, &clients);
    let mut told = clients.map(|client| hears(&mut cluster, client, "who"));
    told.sort();
    assert_eq!(told, ["0 1500", "1 1500"]);
    // The two free seats are the match's.
    let carol = cluster.quick_play(&players[2], "play").expect("a room");
    assert_ne!(carol.room_id, matched[0].room_id);
}

#[test]
fn a_match_of_a_mode_without_teams_is_free_for_all() {
    let game = || game_with(description(false, false), &[("ffa", 0, 4), ("coop", 1, 2)]);
    let protocol = game().schema().clone();
    let mut config = TestClusterConfig::default();
    let mut queues = game().queues();
    queues[0].max_wait = Duration::from_secs(1);
    config.server.matchmaking.queues = queues;
    let mut cluster = TestCluster::new(game(), config);
    let players = ["alice", "bob", "carol"].map(|name| cluster.guest(name));
    let matched = cluster.matchmake(&[&players[0], &players[1]], "ffa");
    assert_eq!(matched[0].room_id, matched[1].room_id);
    let clients = [0, 1].map(|i| enter(&mut cluster, &protocol, &matched[i]));
    connected(&mut cluster, &clients);
    // One team for the player service, none for the room.
    for client in clients {
        assert_eq!(hears(&mut cluster, client, "who"), "-1 1500");
        assert_eq!(hears(&mut cluster, client, "mode"), "ffa");
    }
    // It is the match's room all the same: quick play opens another.
    let carol = cluster.quick_play(&players[2], "ffa").expect("a room");
    assert_ne!(carol.room_id, matched[0].room_id);
    // The one team of a mode that names it is a team.
    let others = ["dave", "erin"].map(|name| cluster.guest(name));
    let matched = cluster.matchmake(&[&others[0], &others[1]], "coop");
    let clients = [0, 1].map(|i| enter(&mut cluster, &protocol, &matched[i]));
    connected(&mut cluster, &clients);
    for client in clients {
        assert_eq!(hears(&mut cluster, client, "who"), "0 1500");
    }
}
