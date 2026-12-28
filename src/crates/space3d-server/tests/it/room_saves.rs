//! What a room saves of a player: stored in the order saved, and still when the room closes or the server stops, which
//! the room hears as each player leaving. Such a leave ends no match.

use crate::common::{DuelGame, DuelProtocol, GAME_ID};
use crate::e2e::{all_in_one, client, pump_until};
use parking_lot::Mutex;
use space3d_core::{App, EventReader, Events, Stage};
use space3d_db::Db;
use space3d_replication::api::{PlayerDataEntry, QuickPlayRequest};
use space3d_replication::client::{ConnectTarget, NetClient};
use space3d_replication::server::{PlayerJoined, PlayerLeft};
use space3d_replication::services::{DeviceCredentials, PlayerServiceClient};
use space3d_replication::{PlayerId, RoomId};
use space3d_server::clock::ManualUnixClock;
use space3d_server::config::CheckpointStoreKind;
use space3d_server::game::{GameDefinition, RoomSpec};
use space3d_server::gs::fleet::{FleetDown, FleetError, FleetLink, FleetUp};
use space3d_server::gs::outbox::{OUTBOX_CHANNEL, Outbox, OutboxSender};
use space3d_server::gs::room::{
    MatchResult, PlayerResult, RoomBuild, RoomContext, RoomControl, RoomRuntime, build_room_app, run_tick,
};
use space3d_server::gs::rooms::{RoomCommand, RoomPhase};
use space3d_server::health::HealthState;
use space3d_server::lifecycle::LifecycleHandle;
use space3d_server::ps::PlayerServiceHandle;
use space3d_server::security::Secrets;
use space3d_server::testing::{TestCluster, TestClusterConfig};
use space3d_server::{BuildOptions, ServerMain};
use std::sync::Arc;
use std::time::{Duration, Instant};

const SOON: Duration = Duration::from_secs(60);
const STEP: Duration = Duration::from_nanos(16_666_667);

/// For a player who comes, "count" is saved 12 times in one tick; for one who leaves, "left".
struct Keeper;

impl GameDefinition for Keeper {
    fn game_id(&self) -> &str {
        GAME_ID
    }

    fn protocol(&self, app: &mut App) {
        app.add_plugin(DuelProtocol);
    }

    fn build_room(&self, app: &mut App, _spec: &RoomSpec) {
        let (mut joined, mut left) = (EventReader::default(), EventReader::default());
        app.add_system_named(Stage::Update, "keeper", move |ctx| {
            let came: Vec<_> = joined
                .read(ctx.resources.expect::<Events<PlayerJoined>>())
                .map(|j| j.identity.player)
                .collect();
            let went: Vec<_> = left
                .read(ctx.resources.expect::<Events<PlayerLeft>>())
                .map(|l| l.player)
                .collect();
            let control = ctx.resources.expect_mut::<RoomControl>();
            for player in came {
                for n in 1..=12 {
                    control.write_player_data(player, "count", n.into());
                }
            }
            for player in went {
                control.write_player_data(player, "left", true.into());
            }
        });
    }
}

#[test]
fn a_rooms_saves_stay_in_order_and_a_shutdown_saves_who_leaves() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = all_in_one(dir.path());
    // Nothing restores its rooms: a shutdown ends them.
    config.persistence.checkpoint_store = CheckpointStoreKind::None;
    let mut server = ServerMain::with_config(Keeper, config)
        .options(BuildOptions {
            secrets: Some(Secrets::for_tests("fleet", &["admin"])),
            ..Default::default()
        })
        .build()
        .expect("server starts");
    let ps = server.resources.expect::<PlayerServiceHandle>().clone();
    let health = server.resources.expect::<HealthState>().clone();
    assert!(pump_until(&mut server, &mut [], Duration::from_secs(5), |_, _| health
        .is_registered()));

    let api = PlayerServiceClient::new(&space3d_net::Http::new(), &ps.url());
    let session = api
        .login_guest(&DeviceCredentials::generate(), Some("ann"))
        .block()
        .unwrap()
        .unwrap();
    let player = session.profile.player_id;
    let room = api
        .quick_play(&QuickPlayRequest {
            mode: "ffa".into(),
            ..Default::default()
        })
        .block()
        .unwrap()
        .unwrap();
    let mut app = client();
    app.resources.expect_mut::<NetClient>().connect(ConnectTarget::Ticket {
        url: room.server_url,
        ticket: room.join_ticket,
    });
    let mut clients = [app];
    let saved = |key: &str| {
        let read = ps.service.store.get_data(player, vec![key.into()]);
        read.block().unwrap().unwrap().pop()
    };
    let all_counted = |_: &App, _: &[App]| saved("count").is_some_and(|count| count.version == 12);
    let counted = pump_until(&mut server, &mut clients, Duration::from_secs(10), all_counted);
    assert!(counted, "{:?}", saved("count"));
    assert_eq!(saved("count").unwrap().value, serde_json::json!(12));
    assert_eq!(saved("left"), None);

    server.resources.expect::<LifecycleHandle>().drain();
    assert!(pump_until(
        &mut server,
        &mut clients,
        Duration::from_secs(30),
        |server, _| server.should_exit()
    ));
    let left = saved("left").expect("saved while the server stopped");
    assert_eq!(left.value, serde_json::json!(true));
}

/// A game of two in which who leaves forfeits. Who leaves is saved too: "count" `saves` times (1, 2, ...) by the
/// rules, and "last" by a system that runs after them, in `Stage::Last`.
#[derive(Clone, Copy)]
struct Forfeit {
    saves: u32,
}

impl GameDefinition for Forfeit {
    fn game_id(&self) -> &str {
        GAME_ID
    }

    fn protocol(&self, app: &mut App) {
        app.add_plugin(DuelProtocol);
    }

    fn build_room(&self, app: &mut App, _spec: &RoomSpec) {
        let saves = self.saves;
        let mut left = EventReader::default();
        app.add_system_named(Stage::Update, "forfeit", move |ctx| {
            let went: Vec<PlayerId> = left
                .read(ctx.resources.expect::<Events<PlayerLeft>>())
                .map(|l| l.player)
                .collect();
            let spec = ctx.resources.expect::<RoomContext>().spec.clone();
            let control = ctx.resources.expect_mut::<RoomControl>();
            if let Some(&loser) = went.first() {
                control.end_match(lost_by(&spec, loser));
            }
            for player in went {
                for n in 1..=saves {
                    control.write_player_data(player, "count", n.into());
                }
            }
        });
        let mut left = EventReader::default();
        app.add_system_named(Stage::Last, "after the rules", move |ctx| {
            let went: Vec<PlayerId> = left
                .read(ctx.resources.expect::<Events<PlayerLeft>>())
                .map(|l| l.player)
                .collect();
            let control = ctx.resources.expect_mut::<RoomControl>();
            for player in went {
                control.write_player_data(player, "last", true.into());
            }
        });
    }
}

/// The result of a duel that `loser` lost.
fn lost_by(spec: &RoomSpec, loser: PlayerId) -> MatchResult {
    let players = spec.teams.iter().enumerate().flat_map(|(team, players)| {
        players.iter().map(move |&player| PlayerResult {
            player,
            team: Some(team as u16),
            score: 0,
            placement: Some(if player == loser { 2 } else { 1 }),
            stats: serde_json::Value::Null,
        })
    });
    MatchResult {
        match_id: spec.match_id.unwrap_or_default(),
        room_id: spec.room_id,
        mode: spec.mode.clone(),
        started_ms: 0,
        ended_ms: 0,
        winner_team: spec.teams.iter().position(|t| !t.contains(&loser)).map(|t| t as u16),
        players: players.collect(),
        scores: Vec::new(),
        data: serde_json::Value::Null,
    }
}

/// A duel that an admin closes, run until the room is gone.
fn closed_duel(game: Forfeit) -> (TestCluster, [PlayerId; 2]) {
    let mut c = TestCluster::new(game, TestClusterConfig::default());
    let tokens = [c.guest("ann"), c.guest("ben")];
    let found = c.matchmake(&[&tokens[0], &tokens[1]], "duel");
    let room = found[0].room_id;
    let clients: Vec<_> = found
        .iter()
        .map(|assignment| {
            c.connect(assignment, |app| {
                app.add_plugin(DuelProtocol);
            })
        })
        .collect();
    let joined = c.run_until(600, |c| {
        clients.iter().all(|&client| c.client_net(client).is_connected())
    });
    assert!(joined, "both players are in the room");
    let hosted = c.game_server("gs-1").unwrap().rooms.get(room).unwrap();
    let close = RoomCommand::Close { reason: "admin".into() };
    hosted.command(close).unwrap();
    assert!(c.run_until(600, |c| c.room(room).is_none()), "the room closes");
    (c, tokens.each_ref().map(TestCluster::player_of))
}

fn stored(c: &TestCluster, player: PlayerId, key: &str) -> Option<PlayerDataEntry> {
    let read = c.player_service().store.get_data(player, vec![key.into()]);
    read.block().unwrap().unwrap().pop()
}

fn rating(c: &TestCluster, player: PlayerId) -> f64 {
    let read = c.player_service().store.account(player);
    read.block().unwrap().unwrap().expect("an account").rating
}

#[test]
fn a_room_that_an_admin_closes_takes_no_match_result() {
    let (mut c, players) = closed_duel(Forfeit { saves: 1 });
    // The rules heard them leave, and what those saved is stored.
    let heard = c.settle(SOON, |c| players.iter().all(|&p| stored(c, p, "count").is_some()));
    assert!(heard);
    // A result would be applied about as soon as that.
    let scored = c.settle(Duration::from_secs(1), |c| {
        players.iter().any(|&p| rating(c, p) != 1500.0)
    });
    assert!(!scored, "{:?}", players.map(|p| rating(&c, p)));
}

#[test]
fn a_closing_room_stores_what_a_system_of_stage_last_saves() {
    let (mut c, players) = closed_duel(Forfeit { saves: 1 });
    let kept = c.settle(SOON, |c| players.iter().all(|&p| stored(c, p, "count").is_some()));
    assert!(kept);
    let kept = c.settle(Duration::from_secs(5), |c| {
        players.iter().all(|&p| stored(c, p, "last").is_some())
    });
    assert!(kept, "{:?}", players.map(|p| stored(&c, p, "last")));
}

#[test]
fn a_closing_room_stores_every_save_also_more_than_the_outbox_takes_at_once() {
    // Both players together.
    let saves = OUTBOX_CHANNEL as u32 / 2 + 1_000;
    let (mut c, players) = closed_duel(Forfeit { saves });
    let all = c.settle(SOON, |c| {
        let counted = |p| stored(c, p, "count").is_some_and(|count| count.version == i64::from(saves));
        players.iter().all(|&p| counted(p))
    });
    assert!(all, "{:?}", players.map(|p| stored(&c, p, "count")));
    for player in players {
        assert_eq!(stored(&c, player, "count").unwrap().value, serde_json::json!(saves));
    }
}

/// A room with nobody in it, as a shard hosts it, whose saves go to `outbox`.
fn empty_room(outbox: OutboxSender) -> (TestCluster, App) {
    let cluster = TestCluster::new(DuelGame, TestClusterConfig::default());
    let mut env = cluster.game_server("gs-1").unwrap().rooms.env().clone();
    env.outbox = outbox;
    let (_sender, inbox) = space3d_replication::server::room_channel(8);
    let (_sender, commands) = crossbeam_channel::unbounded();
    let spec = RoomSpec {
        room_id: RoomId(7),
        persistent: true,
        ..Default::default()
    };
    let app = build_room_app(RoomBuild {
        spec,
        env,
        inbox,
        commands,
        status: Default::default(),
        restore: None,
        created_ms: 0,
        epoch: None,
    })
    .unwrap();
    (cluster, app)
}

/// A fleet link that keeps the numbers that rooms saved, in the order they went out.
#[derive(Default)]
struct Sent(Mutex<Vec<u64>>);

impl FleetLink for Sent {
    fn send(&self, msg: FleetUp) -> Result<(), FleetError> {
        if let FleetUp::PlayerDataWrite { writes, .. } = msg {
            self.0.lock().extend(writes.iter().filter_map(|w| w.value.as_u64()));
        }
        Ok(())
    }

    fn try_recv(&self) -> Option<FleetDown> {
        None
    }

    fn is_connected(&self) -> bool {
        true
    }
}

#[test]
fn saves_stay_in_order_while_the_outbox_is_full() {
    const SAVES: usize = 3 * OUTBOX_CHANNEL;
    let clock = Arc::new(ManualUnixClock::at(0));
    let mut outbox = Outbox::open(Db::open_in_memory(), "gs-1", clock)
        .block()
        .unwrap()
        .unwrap();
    let (_cluster, mut room) = empty_room(outbox.sender());
    let control = room.resources.expect_mut::<RoomControl>();
    for n in 0..SAVES {
        control.write_player_data(PlayerId(1), "n", n.into());
    }
    // As on a server: the outbox is emptied on one thread while the room fills it on another.
    let supervisor = std::thread::spawn(move || {
        let sent = Sent::default();
        let started = Instant::now();
        while sent.0.lock().len() < SAVES && started.elapsed() < SOON {
            outbox.pump(&sent);
        }
        sent.0.into_inner()
    });
    while !supervisor.is_finished() {
        run_tick(&mut room, STEP);
        std::thread::sleep(Duration::from_millis(1));
    }
    let sent = supervisor.join().unwrap();
    assert_eq!(sent.len(), SAVES);
    let out_of_order = sent.iter().zip(0..).find(|(value, place)| **value != *place);
    assert_eq!(out_of_order, None, "(the value sent, its place)");
}

#[test]
fn a_room_whose_saves_go_nowhere_still_closes() {
    let (_cluster, mut room) = empty_room(OutboxSender::detached());
    let control = room.resources.expect_mut::<RoomControl>();
    control.write_player_data(PlayerId(1), "n", 1.into());
    control.close("done");
    run_tick(&mut room, STEP);
    assert_eq!(room.resources.expect::<RoomRuntime>().phase(), RoomPhase::Closed);
}
