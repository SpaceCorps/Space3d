//! Lobbies over HTTP: friends who gather by a code, what their tickets say, their room, and the budget of the rooms
//! that starting them makes.

use space3d_core::{App, EventReader, Events, Stage};
use space3d_replication::api::{Assignment, CreateLobbyRequest, LobbyPhase, LobbyState, SessionTokens};
use space3d_replication::server::PlayerJoined;
use space3d_replication::services::OnlineError;
use space3d_replication::{MatchId, PlayerId, RoomId};
use space3d_server::game::{GameDefinition, RoomSpec};
use space3d_server::gs::room::{MatchResult, PlayerResult};
use space3d_server::ps::QUICK_PLAY_ROOMS_BURST;
use space3d_server::security::token::{JoinClaims, verify};
use space3d_server::testing::{TestCluster, TestClusterConfig};
use std::sync::{Arc, Mutex};

/// Who joined a room: the player, their team, and the rating that their ticket said.
type Seats = Arc<Mutex<Vec<(PlayerId, Option<u16>, Option<f64>)>>>;

/// A game that notes who joins its rooms, which do nothing else.
struct Seating(Seats);

impl GameDefinition for Seating {
    fn game_id(&self) -> &str {
        "idle"
    }

    fn modes(&self) -> Vec<String> {
        vec!["world".into()]
    }

    fn protocol(&self, _app: &mut App) {}

    fn build_room(&self, app: &mut App, _spec: &RoomSpec) {
        let (seats, mut joined) = (self.0.clone(), EventReader::default());
        app.add_system_named(Stage::Update, "seating", move |ctx| {
            let joined = joined.read(ctx.resources.expect::<Events<PlayerJoined>>());
            seats.lock().unwrap().extend(joined.map(|joined: &PlayerJoined| {
                let identity = &joined.identity;
                let rating = identity.extra.get("rating").and_then(|rating| rating.as_f64());
                (identity.player, identity.team, rating)
            }));
        });
    }
}

fn lobby_of(mode: &str) -> CreateLobbyRequest {
    CreateLobbyRequest {
        mode: mode.into(),
        max_players: 4,
        ..Default::default()
    }
}

fn create(cluster: &TestCluster, host: &SessionTokens, request: &CreateLobbyRequest) -> LobbyState {
    let answer = cluster.api(host).create_lobby(request).block();
    answer.expect("an answer").expect("a lobby")
}

fn start(cluster: &TestCluster, player: &SessionTokens, lobby: &str) -> Result<LobbyState, OnlineError> {
    let answer = cluster.api(player).lobby_action(lobby, "start").block();
    answer.expect("an answer")
}

fn state(cluster: &TestCluster, player: &SessionTokens, lobby: &str) -> LobbyState {
    let answer = cluster.api(player).poll_lobby(lobby, 0).block();
    answer.expect("an answer").expect("the lobby")
}

/// Step until the lobby is in this phase, and give it as the player sees it.
fn until(cluster: &mut TestCluster, player: &SessionTokens, lobby: &str, phase: LobbyPhase) -> LobbyState {
    for _ in 0..600 {
        let seen = state(cluster, player, lobby);
        if seen.phase == phase {
            return seen;
        }
        cluster.step();
    }
    panic!("the lobby is not {phase:?}: {:?}", state(cluster, player, lobby));
}

fn assigned(cluster: &mut TestCluster, player: &SessionTokens, lobby: &str) -> Assignment {
    let seen = until(cluster, player, lobby, LobbyPhase::InGame);
    seen.assignment.expect("an assignment of one's own")
}

/// A match of one against one that `winner` won: their ratings are 1516 and 1484 after it.
fn won(cluster: &TestCluster, winner: &SessionTokens, loser: &SessionTokens) {
    let players = [(winner, 0, 1), (loser, 1, 2)].map(|(player, team, placement)| PlayerResult {
        player: player.profile.player_id,
        team: Some(team),
        score: 0,
        placement: Some(placement),
        stats: Default::default(),
    });
    let result = MatchResult {
        match_id: MatchId(1),
        room_id: RoomId(1),
        mode: "world".into(),
        started_ms: 0,
        ended_ms: 0,
        winner_team: Some(0),
        players: players.into(),
        scores: Vec::new(),
        data: Default::default(),
    };
    let store = &cluster.player_service().store;
    let applied = store.apply_match("won".into(), result, 0).block();
    applied.expect("an answer").expect("recorded");
}

#[test]
fn friends_gather_by_a_code_and_get_a_room_of_their_own() {
    let seats = Seats::default();
    let mut cluster = TestCluster::new(Seating(seats.clone()), TestClusterConfig::default());
    let [ann, ben, cem] = ["ann", "ben", "cem"].map(|name| cluster.guest(name));
    // Each with a rating of their own.
    won(&cluster, &ann, &ben);
    let lobby = create(&cluster, &ann, &lobby_of("world"));
    let joined = cluster.api(&ben).join_lobby(&lobby.code.to_lowercase()).block();
    let joined = joined.expect("an answer").expect("joined");
    assert_eq!((&joined.lobby_id, joined.members.len()), (&lobby.lobby_id, 2));

    // Ready, not ready, and ready again.
    for ready in [true, false, true] {
        let answer = cluster.api(&ben).lobby_ready(&lobby.lobby_id, ready).block();
        let seen = answer.expect("an answer").expect("a lobby");
        assert_eq!(seen.members[1].ready, ready);
    }
    let refused = start(&cluster, &ben, &lobby.lobby_id).expect_err("only the host starts");
    assert_eq!(refused.code(), Some("lobby"));
    let starting = start(&cluster, &ann, &lobby.lobby_id).expect("started");
    assert_eq!(starting.phase, LobbyPhase::Starting);

    let tickets = [&ann, &ben].map(|player| assigned(&mut cluster, player, &lobby.lobby_id));
    assert_eq!(tickets[0].room_id, tickets[1].room_id);
    for ticket in &tickets {
        cluster.connect(ticket, |_| {});
    }
    assert!(
        cluster.run_until(600, |_| seats.lock().unwrap().len() == 2),
        "not both joined"
    );
    // Friends, not a side: no team, and each the rating of their account.
    let mut seated = seats.lock().unwrap().clone();
    seated.sort_by_key(|seat| seat.0);
    let of = |player: &SessionTokens, rating: f64| (player.profile.player_id, None, Some(rating));
    assert_eq!(seated, [of(&ann, 1516.0), of(&ben, 1484.0)]);
    // A ticket to come back with names no team either.
    cluster.step_ticks(60);
    let back = cluster.rejoin(&ben).expect("asked").expect("a room to come back to");
    let service = cluster.player_service();
    let claims: JoinClaims = verify(&service.keys, &back.join_ticket, service.now_ms(), 0).expect("signed");
    assert_eq!((claims.room, claims.team), (tickets[0].room_id, None));

    // Quick play goes elsewhere.
    let other = cluster.quick_play(&cem, "world").expect("a room");
    assert_ne!(other.room_id, tickets[0].room_id);
}

#[test]
fn starting_lobbies_draws_on_the_budget_of_new_rooms() {
    let mut cluster = TestCluster::new(Seating(Seats::default()), TestClusterConfig::default());
    let (ann, ben) = (cluster.guest("ann"), cluster.guest("ben"));
    // Of another build of the game: no server can open its room, so the start costs nothing, however often.
    let other_build = CreateLobbyRequest {
        game_id: "idle".into(),
        schema_hash: 1,
        ..lobby_of("world")
    };
    let lobby = create(&cluster, &ann, &other_build);
    for _ in 0..=QUICK_PLAY_ROOMS_BURST as u32 + 1 {
        start(&cluster, &ann, &lobby.lobby_id).expect("no room was made");
        until(&mut cluster, &ann, &lobby.lobby_id, LobbyPhase::Open);
    }
    // One that is refused costs nothing either.
    for _ in 0..=QUICK_PLAY_ROOMS_BURST as u32 {
        let refused = start(&cluster, &ben, &lobby.lobby_id).expect_err("not a member");
        assert_eq!(refused.code(), Some("lobby"));
    }

    for host in [&ann, &ben] {
        for _ in 0..QUICK_PLAY_ROOMS_BURST as u32 {
            let lobby = create(&cluster, host, &lobby_of("world"));
            start(&cluster, host, &lobby.lobby_id).expect("within the budget");
            assigned(&mut cluster, host, &lobby.lobby_id);
        }
        let lobby = create(&cluster, host, &lobby_of("world"));
        let limited = start(&cluster, host, &lobby.lobby_id).expect_err("the budget is used up");
        assert_eq!((limited.status(), limited.code()), (Some(429), Some("rate_limited")));
    }
}
