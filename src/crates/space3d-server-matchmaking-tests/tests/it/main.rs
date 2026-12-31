//! Which searches for a match are matched, and which end: the matchmaker alone, and the player service over HTTP, in
//! a cluster in this process. And lobbies, in the same cluster.
#![cfg(not(target_arch = "wasm32"))]

mod lobbies;

use space3d_core::App;
use space3d_replication::PlayerId;
use space3d_replication::api::{MatchmakeRequest, SessionTokens, TicketId, TicketStatus};
use space3d_replication::protocol::PROTOCOL_VERSION;
use space3d_replication::services::OnlineError;
use space3d_server::config::QueueConfig;
use space3d_server::game::{GameDefinition, RoomSpec};
use space3d_server::gs::fleet::{Capacity, FleetUp, ServerRegistration};
use space3d_server::gs::room::RoomContext;
use space3d_server::ps::MATCH_SEARCHES_BURST;
use space3d_server::ps::fleet::Build;
use space3d_server::ps::matchmaker::{
    AWAITED_MS, Matchmaker, MatchmakingError, PLACE_GRACE_MS, QueueEntry, TicketState,
};
use space3d_server::testing::{TestCluster, TestClusterConfig};
use std::time::{Duration, Instant};

/// Matches of one against one that wait for a minute.
fn queue(name: &str) -> QueueConfig {
    QueueConfig {
        name: name.into(),
        mode: name.into(),
        teams: 2,
        team_size: 1,
        min_players: 2,
        max_wait: Duration::from_secs(60),
        ..Default::default()
    }
}

// ---- the matchmaker ----------------------------------------------------------------------------

/// The search of `player` from `at` on (milliseconds).
fn entry(player: u64, at: i64) -> QueueEntry {
    QueueEntry {
        ticket: TicketId(format!("{player} at {at}")),
        player: PlayerId(player),
        display_name: format!("p{player}"),
        rating: 1500.0,
        region_pings: Default::default(),
        enqueued_ms: at,
        build: Build::default(),
    }
}

/// A search as the HTTP API makes one: its owner has to ask about it.
fn watched(matchmaker: &mut Matchmaker, player: u64, at: i64) -> TicketId {
    let entry = entry(player, at);
    let ticket = entry.ticket.clone();
    matchmaker.enqueue("duel", entry).expect("queued");
    matchmaker.watch(&ticket, at);
    ticket
}

#[test]
fn a_search_that_nobody_asks_about_is_matched_with_nobody() {
    let mut matchmaker = Matchmaker::new(&[queue("duel")]);
    // Ann's program asks nothing: it is gone. Ben's asks, and waits for its answer.
    let ann = watched(&mut matchmaker, 1, 0);
    let ben = watched(&mut matchmaker, 2, 8_000);
    matchmaker.poll_started(&ben);
    assert!(matchmaker.tick(8_000).is_empty());
    // She asks after all. A poll that is under way counts however long it takes.
    matchmaker.poll_started(&ann);
    assert_eq!(matchmaker.tick(30_000).len(), 1);

    // An answer that came a moment ago counts too: the program asks again at once.
    let cy = watched(&mut matchmaker, 3, 40_000);
    let dee = watched(&mut matchmaker, 4, 40_000);
    matchmaker.poll_started(&cy);
    matchmaker.poll_ended(&cy, 48_000);
    matchmaker.poll_started(&dee);
    assert_eq!(matchmaker.tick(48_000 + AWAITED_MS - 1).len(), 1);

    // Unasked about, it runs out like any other.
    let eve = watched(&mut matchmaker, 5, 60_000);
    assert!(matchmaker.tick(120_000).is_empty());
    assert_eq!(matchmaker.state(&eve, 120_000), Some(TicketState::Expired));
}

#[test]
fn a_new_search_takes_the_place_of_one_that_was_left() {
    let mut matchmaker = Matchmaker::new(&[queue("duel")]);
    let first = watched(&mut matchmaker, 1, 0);
    // While the player still waits for it, there is no second one.
    let again = matchmaker.enqueue("duel", entry(1, AWAITED_MS - 1));
    assert_eq!(again, Err(MatchmakingError::AlreadyQueued));
    // Then nobody does: the program was closed, and starts anew.
    watched(&mut matchmaker, 1, AWAITED_MS);
    assert_eq!(matchmaker.state(&first, AWAITED_MS), Some(TicketState::Cancelled));
    assert_eq!(matchmaker.searching("duel").len(), 1);
}

#[test]
fn a_match_that_cannot_be_placed_is_tried_only_a_little_past_the_wait() {
    let mut matchmaker = Matchmaker::new(&[queue("duel")]);
    let (ann, ben) = (entry(1, 0), entry(2, 50_000));
    let (anns, bens) = (ann.ticket.clone(), ben.ticket.clone());
    matchmaker.enqueue("duel", ann).expect("queued");
    matchmaker.enqueue("duel", ben).expect("queued");
    // Ann waits her minute, and a few seconds more: a seat may free in a moment.
    for at in [50_000, 60_000, 60_000 + PLACE_GRACE_MS - 1] {
        let formed = matchmaker.tick(at).remove(0);
        matchmaker.requeue(formed, at);
        assert_eq!(matchmaker.searching("duel").len(), 2);
    }

    let at = 60_000 + PLACE_GRACE_MS;
    let formed = matchmaker.tick(at).remove(0);
    matchmaker.requeue(formed, at);
    // Her search ends. Ben searches on.
    assert_eq!(matchmaker.state(&anns, at), Some(TicketState::Expired));
    let searching = TicketState::Searching { waited_ms: at - 50_000 };
    assert_eq!(matchmaker.state(&bens, at), Some(searching));
    assert_eq!(matchmaker.searching("duel").len(), 1);
}

#[test]
fn a_short_match_that_cannot_be_placed_is_tried_again() {
    let mut matchmaker = Matchmaker::new(&[QueueConfig {
        team_size: 4,
        ..queue("duel")
    }]);
    matchmaker.enqueue("duel", entry(1, 0)).expect("queued");
    matchmaker.enqueue("duel", entry(2, 10_000)).expect("queued");
    // Two for eight seats: the match starts once Ann has waited her minute, and no server takes it.
    assert!(matchmaker.tick(59_999).is_empty());
    let formed = matchmaker.tick(60_000).remove(0);
    matchmaker.requeue(formed, 60_000);
    let again = matchmaker.tick(60_250).remove(0);
    assert_eq!(again.players().count(), 2);
}

/// (A match that no server took once went back into the queue with a player whose account was deleted meanwhile.)
#[test]
fn a_match_that_cannot_be_placed_goes_back_without_a_deleted_player() {
    let mut matchmaker = Matchmaker::new(&[queue("duel")]);
    let (ann, ben) = (entry(1, 0), entry(2, 0));
    let (anns, bens) = (ann.ticket.clone(), ben.ticket.clone());
    matchmaker.enqueue("duel", ann).expect("queued");
    matchmaker.enqueue("duel", ben).expect("queued");
    // The match is formed, and Ann's account is deleted before a server is found for it: there is none.
    let formed = matchmaker.tick(0).remove(0);
    matchmaker.forget(PlayerId(1));
    matchmaker.requeue(formed, 0);

    let waiting: Vec<_> = matchmaker.searching("duel").into_iter().map(|e| e.player).collect();
    assert_eq!(waiting, [PlayerId(2)]);
    assert_eq!(matchmaker.state(&anns, 0), Some(TicketState::Cancelled));
    assert_eq!(
        matchmaker.state(&bens, 0),
        Some(TicketState::Searching { waited_ms: 0 })
    );
}

// ---- the player service ------------------------------------------------------------------------

/// A game whose rooms do nothing, with the modes "versus", "world" and "crowd".
struct Idle;

impl GameDefinition for Idle {
    fn game_id(&self) -> &str {
        "idle"
    }

    fn modes(&self) -> Vec<String> {
        vec!["versus".into(), "world".into(), "crowd".into()]
    }

    fn protocol(&self, _app: &mut App) {}

    fn build_room(&self, _app: &mut App, _spec: &RoomSpec) {}
}

/// A player service with matches in "versus", a queue of "world" that fills open rooms first, one of "crowd" with
/// matches of two teams of 40, and one of a mode that no game server hosts.
fn cluster() -> TestCluster {
    let mut config = TestClusterConfig::default();
    let world = QueueConfig {
        teams: 1,
        team_size: 8,
        min_players: 1,
        backfill: true,
        ..queue("world")
    };
    let crowd = QueueConfig {
        team_size: 40,
        min_players: 80,
        ..queue("crowd")
    };
    config.server.matchmaking.queues = vec![queue("versus"), world, crowd, queue("nowhere")];
    TestCluster::new(Idle, config)
}

fn search(cluster: &TestCluster, player: &SessionTokens, queue: &str) -> Result<TicketId, OnlineError> {
    let request = MatchmakeRequest {
        queue: queue.into(),
        ..Default::default()
    };
    let answer = cluster.api(player).matchmake(&request).block().expect("an answer");
    answer.map(|queued| queued.ticket_id)
}

/// Where the search stands now.
fn status(cluster: &TestCluster, player: &SessionTokens, ticket: &TicketId) -> TicketStatus {
    let answer = cluster.api(player).poll_ticket(ticket, 0).block();
    answer.expect("an answer").expect("a status")
}

#[test]
fn a_search_that_no_server_can_end_is_refused() {
    let mut cluster = cluster();
    let ann = cluster.guest("ann");
    // Another build of the game, as an old program's after an update.
    let old = MatchmakeRequest {
        queue: "versus".into(),
        game_id: "idle".into(),
        schema_hash: 1,
        ..Default::default()
    };
    let refused = cluster.api(&ann).matchmake(&old).block().expect("an answer");
    let refused = refused.expect_err("no server of that build");
    assert_eq!((refused.status(), refused.code()), (Some(503), Some("no_capacity")));
    let unknown = search(&cluster, &ann, "nowhere").expect_err("no server of that mode");
    assert_eq!((unknown.status(), unknown.code()), (Some(404), Some("unknown_mode")));
    search(&cluster, &ann, "versus").expect("queued");
}

#[test]
fn an_account_has_a_budget_of_searches() {
    let mut cluster = cluster();
    let ann = cluster.guest("ann");
    for _ in 1..MATCH_SEARCHES_BURST as u32 {
        let ticket = search(&cluster, &ann, "versus").expect("within the budget");
        let cancelled = cluster.api(&ann).cancel_ticket(&ticket).block();
        cancelled.expect("an answer").expect("cancelled");
    }
    search(&cluster, &ann, "versus").expect("the last of the budget");
    // One that is refused as already queued costs nothing.
    let again = search(&cluster, &ann, "versus").expect_err("already queued");
    assert_eq!(again.code(), Some("already_queued"));
    let other = search(&cluster, &ann, "world").expect_err("already queued");
    assert_eq!(other.code(), Some("already_queued"));

    let ben = cluster.guest("ben");
    for _ in 0..MATCH_SEARCHES_BURST as u32 {
        let ticket = search(&cluster, &ben, "versus").expect("an account's own budget");
        let cancelled = cluster.api(&ben).cancel_ticket(&ticket).block();
        cancelled.expect("an answer").expect("cancelled");
    }
    let limited = search(&cluster, &ben, "versus").expect_err("the budget is used up");
    assert_eq!((limited.status(), limited.code()), (Some(429), Some("rate_limited")));
}

#[test]
fn a_search_is_matched_only_while_its_player_asks_about_it() {
    let mut cluster = cluster();
    let (ann, ben) = (cluster.guest("ann"), cluster.guest("ben"));
    let anns = search(&cluster, &ann, "versus").expect("queued");
    // Ann does not ask for longer than a player counts as waiting.
    let ticks = (AWAITED_MS as u64 / 1000 + 1) * 60;
    cluster.step_ticks(ticks);
    let bens = search(&cluster, &ben, "versus").expect("queued");
    for _ in 0..10 {
        assert!(matches!(status(&cluster, &ben, &bens), TicketStatus::Searching { .. }));
        cluster.step_ticks(30);
    }
    // Both ask now, and wait for the answer: that counts for as long as it takes.
    let mut polls = [(&ann, &anns), (&ben, &bens)].map(|(player, ticket)| cluster.api(player).poll_ticket(ticket, 20));
    let mut found = [None, None];
    let end = Instant::now() + Duration::from_secs(30);
    while found.iter().any(Option::is_none) {
        assert!(Instant::now() < end, "no match: {found:?}");
        cluster.step();
        std::thread::sleep(Duration::from_millis(1));
        for (poll, found) in polls.iter_mut().zip(&mut found) {
            if found.is_none() {
                *found = poll.poll();
            }
        }
    }
    let rooms = found.map(|answer| match answer {
        Some(Ok(TicketStatus::Found { assignment })) => assignment.room_id,
        other => panic!("not matched: {other:?}"),
    });
    assert_eq!(rooms[0], rooms[1]);
}

/// (The player service once locked up here: its queue stayed locked while it was gone through.)
#[test]
fn a_backfill_queue_puts_a_searcher_into_an_open_room() {
    let mut cluster = cluster();
    let (ann, ben) = (cluster.guest("ann"), cluster.guest("ben"));
    let open = cluster.quick_play(&ann, "world").expect("a room");
    let bens = search(&cluster, &ben, "world").expect("queued");
    let found = (0..100).find_map(|_| {
        cluster.step_ticks(6);
        match status(&cluster, &ben, &bens) {
            TicketStatus::Found { assignment } => Some(assignment),
            _ => None,
        }
    });
    assert_eq!(found.expect("matched into the open room").room_id, open.room_id);
}

#[test]
fn backfill_goes_past_a_search_that_no_open_room_takes() {
    let mut cluster = cluster();
    let (ann, ben, cy) = (cluster.guest("ann"), cluster.guest("ben"), cluster.guest("cy"));
    let open = cluster.quick_play(&cy, "world").expect("a room");
    // As during a rolling update: a server of another build of the game, which has no room.
    let old = ServerRegistration {
        token: String::new(),
        server_id: "old".into(),
        region: String::new(),
        public_url: "mem://old/play".into(),
        game_id: "idle".into(),
        build: String::new(),
        protocol: PROTOCOL_VERSION,
        schema_hash: 1,
        capacity: Capacity {
            max_rooms: 8,
            max_players: 64,
        },
        modes: Vec::new(),
    };
    let ps = cluster.player_service().clone();
    ps.fleet.lock().on_message("old", FleetUp::Register(old), ps.now_ms());
    let request = MatchmakeRequest {
        queue: "world".into(),
        game_id: "idle".into(),
        schema_hash: 1,
        ..Default::default()
    };
    let anns = cluster.api(&ann).matchmake(&request).block().expect("an answer");
    let anns = anns.expect("queued").ticket_id;
    // Ann's search is the older one.
    cluster.step_ticks(6);
    let bens = search(&cluster, &ben, "world").expect("queued");
    // All of this within the time that Ann counts as waiting without asking.
    let found = (0..20).find_map(|_| {
        cluster.step_ticks(6);
        match status(&cluster, &ben, &bens) {
            TicketStatus::Found { assignment } => Some(assignment),
            _ => None,
        }
    });
    assert_eq!(found.expect("matched into the open room").room_id, open.room_id);
    assert!(matches!(status(&cluster, &ann, &anns), TicketStatus::Searching { .. }));
}

/// (The rosters of a large match once made its join tickets too long for a `Hello`.)
#[test]
fn a_player_of_a_match_of_80_joins_with_their_ticket() {
    let mut cluster = cluster();
    let players: Vec<SessionTokens> = (0..80).map(|n| cluster.guest(&format!("p{n}"))).collect();
    let players: Vec<&SessionTokens> = players.iter().collect();
    let assignment = cluster.matchmake(&players, "crowd").remove(0);
    let client = cluster.connect(&assignment, |_| {});
    let joined = cluster.run_until(600, |c| c.client_net(client).is_connected());
    assert!(
        joined,
        "not in the room, with a ticket of {}",
        assignment.join_ticket.len()
    );
    // The room has the whole rosters all the same.
    let room = cluster.room(assignment.room_id).expect("the room");
    let teams = &room.resources.expect::<RoomContext>().spec.teams;
    assert_eq!(teams.iter().map(Vec::len).collect::<Vec<_>>(), [40, 40]);
}
