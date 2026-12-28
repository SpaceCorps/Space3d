use super::*;

#[test]
fn a_room_of_a_lobby_keeps_what_its_mode_says() {
    let game = game_with(description(false, false), &[("play", 0, 4), ("duel", 2, 1)]);
    let spec = |mode: &str, max_players: u16, teams: &[&[u64]], match_id: Option<u64>| RoomSpec {
        mode: mode.into(),
        max_players,
        teams: teams
            .iter()
            .map(|team| team.iter().map(|&id| PlayerId(id)).collect())
            .collect(),
        match_id: match_id.map(MatchId),
        ..Default::default()
    };
    // A lobby's: its members on one team, and no match.
    assert!(game.validate_spec(&spec("play", 4, &[&[1, 2, 3]], None)).is_ok());
    // More players than the mode takes, a mode with teams, and one that the game does not have.
    assert!(game.validate_spec(&spec("play", 5, &[&[1, 2, 3]], None)).is_err());
    assert!(game.validate_spec(&spec("duel", 2, &[&[1, 2]], None)).is_err());
    assert!(game.validate_spec(&spec("other", 2, &[&[1, 2]], None)).is_err());
    // A match's, and a room of quick play.
    assert!(game.validate_spec(&spec("duel", 2, &[&[1], &[2]], Some(7))).is_ok());
    assert!(game.validate_spec(&spec("play", 4, &[], None)).is_ok());
}

#[test]
fn a_room_of_a_lobby_is_told_so_and_rates_nobody() {
    let protocol = game().schema().clone();
    let mut cluster = TestCluster::new(game(), TestClusterConfig::default());
    let players = ["alice", "bob", "carol"].map(|name| cluster.guest(name));
    let request = CreateLobbyRequest {
        mode: "play".into(),
        max_players: 4,
        ..Default::default()
    };
    let lobby = cluster.api(&players[0]).create_lobby(&request).block();
    let lobby = lobby.expect("an answer").expect("a lobby");
    let joined = cluster.api(&players[1]).join_lobby(&lobby.code).block();
    joined.expect("an answer").expect("in");
    let started = cluster.api(&players[0]).lobby_action(&lobby.lobby_id, "start").block();
    started.expect("an answer").expect("started");
    let tickets = [0, 1].map(|i| {
        for _ in 0..600 {
            let seen = cluster.api(&players[i]).poll_lobby(&lobby.lobby_id, 0).block();
            if let Some(assignment) = seen.expect("an answer").expect("the lobby").assignment {
                return assignment;
            }
            cluster.step();
        }
        panic!("no room");
    });
    let clients = tickets.map(|ticket| enter(&mut cluster, &protocol, &ticket));
    connected(&mut cluster, &clients);
    for client in clients {
        assert_eq!(hears(&mut cluster, client, "lobby?"), "lobby 1");
        assert_eq!(hears(&mut cluster, client, "who"), "-1 1500");
    }
    // A match that is ended there is recorded, on one team: nobody gains or loses by it.
    assert_eq!(hears(&mut cluster, clients[0], "end"), "ended 1");
    let teams = |c: &TestCluster| -> Vec<Option<i64>> {
        let rows = c
            .player_service()
            .db
            .query("SELECT team FROM match_players", ())
            .block();
        rows.expect("an answer").expect("rows")
    };
    assert!(
        cluster.settle(Duration::from_secs(20), |c| teams(c).len() == 2),
        "not recorded"
    );
    assert_eq!(teams(&cluster), [Some(0), Some(0)]);
    assert_eq!([0, 1].map(|i| rating(&cluster, &players[i])), [1500.0; 2]);
    // The room of quick play is none of a lobby.
    let ticket = cluster.quick_play(&players[2], "play").expect("a room");
    let carol = enter(&mut cluster, &protocol, &ticket);
    connected(&mut cluster, &[carol]);
    assert_eq!(hears(&mut cluster, carol, "lobby?"), "lobby 0");
}
