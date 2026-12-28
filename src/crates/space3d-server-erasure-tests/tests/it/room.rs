//! A player who deletes their account while in a room: their seat goes, and what the room still reports for them is
//! not stored.

use crate::harness::{call, stored};
use serde::{Deserialize, Serialize};
use space3d_core::prelude::*;
use space3d_net::{Http, Method};
use space3d_replication::client::{ConnectionState, FailReason, NetClient};
use space3d_replication::prelude::*;
use space3d_replication::protocol::handshake::DisconnectCode;
use space3d_server::game::{GameDefinition, RoomSpec};
use space3d_server::gs::room::{MatchResult, PlayerResult, RoomContext, RoomControl};
use space3d_server::testing::{TestCluster, TestClusterConfig};
use std::time::Duration;

/// Client → server: the room saves data for this player, submits their score and reports a match with them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Report(PlayerId);
impl NetMessage for Report {}

struct Protocol;

impl Plugin for Protocol {
    fn build(&self, app: &mut App) {
        app.add_plugin(ReplicationPlugin::default())
            .add_message::<Report>("report", MessageConfig::reliable(Direction::ClientToServer));
    }
}

struct Rules;

impl Plugin for Rules {
    fn build(&self, app: &mut App) {
        let mut reports = EventReader::default();
        app.add_system_named(Stage::Update, "report", move |ctx| {
            let reports: Vec<FromClient<Report>> = reports
                .read(ctx.resources.expect::<Events<FromClient<Report>>>())
                .cloned()
                .collect();
            for report in reports {
                let (sender, about) = (report.player, report.message.0);
                let spec = ctx.resources.expect::<RoomContext>().spec.clone();
                let control = ctx.resources.expect_mut::<RoomControl>();
                control.write_player_data(about, "progress", serde_json::json!(1));
                control.submit_score("kills", about, 7);
                control.end_match(MatchResult {
                    match_id: spec.match_id.unwrap_or_default(),
                    room_id: spec.room_id,
                    mode: spec.mode,
                    started_ms: 0,
                    ended_ms: 0,
                    winner_team: None,
                    players: [sender, about]
                        .map(|player| PlayerResult {
                            player,
                            team: None,
                            score: 0,
                            placement: None,
                            stats: serde_json::Value::Null,
                        })
                        .to_vec(),
                    scores: vec![("wins".into(), sender, 1), ("wins".into(), about, 1)],
                    data: serde_json::Value::Null,
                });
            }
        });
    }
}

#[derive(Clone, Copy)]
struct Game;

impl GameDefinition for Game {
    fn game_id(&self) -> &str {
        "erasure-test"
    }

    fn protocol(&self, app: &mut App) {
        app.add_plugin(Protocol);
    }

    fn build_room(&self, app: &mut App, _spec: &RoomSpec) {
        app.add_plugin(Rules);
    }
}

#[test]
fn a_room_in_play_does_not_bring_a_deleted_player_back() {
    let mut c = TestCluster::new(Game, TestClusterConfig::default());
    let alice = c.guest("alice");
    let bob = c.guest("bob");
    let (alice_id, bob_id) = (alice.profile.player_id, bob.profile.player_id);
    let found = c.matchmake(&[&alice, &bob], "duel");
    let ca = c.connect(&found[0], |app| {
        app.add_plugin(Protocol);
    });
    let cb = c.connect(&found[1], |app| {
        app.add_plugin(Protocol);
    });
    assert!(c.run_until(600, |c| c.client_net(ca).is_connected()
        && c.client_net(cb).is_connected()));

    let url = format!("{}/v1/me", c.player_service_url());
    let deleted = call(&Http::new(), Method::DELETE, url, Some(&alice.access_token), None);
    assert_eq!(deleted.0, 204, "{}", deleted.1);
    // Their seat in the room is taken away.
    assert!(c.run_until(600, |c| matches!(
        c.client_net(ca).state(),
        ConnectionState::Failed(FailReason::Disconnected(DisconnectCode::Kicked, _))
    )));
    assert!(c.client_net(cb).is_connected());

    // The room still reports them.
    c.client_mut(cb)
        .resources
        .expect_mut::<NetClient>()
        .send(&Report(alice_id))
        .unwrap();
    c.step_ticks(60);
    let store = c.player_service().store.clone();
    assert!(
        c.settle(Duration::from_secs(10), |_| {
            stored(store.leaderboard_rank("wins".into(), bob_id)).unwrap().is_some()
        }),
        "the result arrived"
    );
    assert!(stored(store.account(alice_id)).unwrap().is_none());
    for board in ["wins", "kills"] {
        let rank = stored(store.leaderboard_rank(board.into(), alice_id)).unwrap();
        assert!(rank.is_none(), "{board}: {rank:?}");
    }
    let data = stored(store.get_data(alice_id, vec!["progress".into()])).unwrap();
    assert!(data.is_empty(), "{data:?}");
}
