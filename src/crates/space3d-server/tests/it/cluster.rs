//! Split-topology integration tests on the in-process `TestCluster`: one player service and
//! separate game servers (fleet links, tickets, gatekeepers, rooms, outbox, checkpoints),
//! clients over the memory network, manual clocks.

use crate::common;

use common::{DuelGame, DuelProtocol, Finish, SetHealth, healths, pawn_health, pawns, remote_count};
use space3d_net::{Http, HttpRequest};
use space3d_replication::api::SessionTokens;
use space3d_replication::client::{ConnectionState, FailReason, NetClient};
use space3d_replication::harness::ClientHandle;
use space3d_replication::protocol::handshake::{DisconnectCode, RejectCode};
use space3d_replication::{PlayerId, RoomId};
use space3d_server::gs::checkpoint::Checkpoint;
use space3d_server::ps::fleet::ServerState;
use space3d_server::testing::{TEST_ADMIN_TOKEN, TestCluster, TestClusterConfig};
use std::time::Duration;

fn cluster(game_servers: usize) -> TestCluster {
    TestCluster::new(
        DuelGame,
        TestClusterConfig {
            game_servers,
            ..Default::default()
        },
    )
}

fn player(t: &SessionTokens) -> PlayerId {
    t.profile.player_id
}

fn connected_pair(c: &mut TestCluster, a: &SessionTokens, b: &SessionTokens) -> (ClientHandle, ClientHandle, RoomId) {
    let found = c.matchmake(&[a, b], "duel");
    assert_eq!(found[0].room_id, found[1].room_id, "a duel shares one room");
    assert_eq!(found[0].server_id, found[1].server_id);
    let ca = c.connect(&found[0], |app| {
        app.add_plugin(DuelProtocol);
    });
    let cb = c.connect(&found[1], |app| {
        app.add_plugin(DuelProtocol);
    });
    let ok = c.run_until(600, |c| {
        c.client_net(ca).is_connected()
            && c.client_net(cb).is_connected()
            && remote_count(c.client(ca)) == 2
            && remote_count(c.client(cb)) == 2
    });
    assert!(ok, "both players connected and see both pawns");
    (ca, cb, found[0].room_id)
}

fn send<M: space3d_replication::NetMessage>(c: &mut TestCluster, client: ClientHandle, msg: &M) {
    c.client_mut(client)
        .resources
        .expect_mut::<NetClient>()
        .send(msg)
        .expect("send");
}

fn failed_with(c: &TestCluster, client: ClientHandle, code: DisconnectCode) -> bool {
    matches!(
        c.client_net(client).state(),
        ConnectionState::Failed(FailReason::Disconnected(got, _)) if *got == code
    )
}

fn admin(
    c: &TestCluster,
    node: &str,
    method: &str,
    path: &str,
    body: Option<serde_json::Value>,
    token: bool,
) -> (u16, String) {
    let mut req = HttpRequest::new(method.parse().unwrap(), format!("{}{path}", c.admin_url(node)));
    if token {
        req = req.header("authorization", format!("Bearer {TEST_ADMIN_TOKEN}"));
    }
    if let Some(b) = body {
        req = req.json(&b).unwrap();
    }
    let res = Http::new().request(req).block().unwrap().unwrap();
    (res.status, res.text())
}

trait UnixMs {
    fn unix_clock_ms(&self) -> i64;
}

impl UnixMs for TestCluster {
    fn unix_clock_ms(&self) -> i64 {
        use space3d_server::clock::UnixClock;
        self.unix_clock().now_ms()
    }
}

/// [`TestCluster::run_until`] that also gives background work real time (≥ 2 ms per tick):
/// checkpoint uploads, database writes and the player service's async answers finish in real
/// time, while cluster time can race ahead of them.
fn run_until_bg(c: &mut TestCluster, max_ticks: u64, mut pred: impl FnMut(&TestCluster) -> bool) -> bool {
    for _ in 0..max_ticks {
        if pred(c) {
            return true;
        }
        c.step();
        std::thread::sleep(Duration::from_millis(2));
    }
    pred(c)
}

fn persistent_cluster(game_servers: usize) -> TestCluster {
    use space3d_server::config::QueueConfig;
    let mut config = TestClusterConfig {
        game_servers,
        ..Default::default()
    };
    // Only the drain checkpoint captures state changed right before the drain.
    config.server.persistence.checkpoint_interval = Duration::from_secs(600);
    config.server.matchmaking.queues.push(QueueConfig {
        name: "world".into(),
        mode: "world".into(),
        teams: 1,
        team_size: 8,
        min_players: 1,
        backfill: true,
        params: [("persistent".to_owned(), "true".to_owned())].into(),
        ..Default::default()
    });
    TestCluster::new(DuelGame, config)
}

mod handoff;
mod matchmaking;
mod partition;
mod persistent_worlds;
mod player_data;
mod recovery;
