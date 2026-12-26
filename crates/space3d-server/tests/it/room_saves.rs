//! What a room saves of a player: stored in the order saved, and still when the server stops, which the room hears as
//! each player leaving.

use crate::common::{DuelProtocol, GAME_ID};
use crate::e2e::{all_in_one, client, pump_until};
use space3d_core::{App, EventReader, Events, Stage};
use space3d_replication::api::QuickPlayRequest;
use space3d_replication::client::{ConnectTarget, NetClient};
use space3d_replication::server::{PlayerJoined, PlayerLeft};
use space3d_replication::services::{DeviceCredentials, PlayerServiceClient};
use space3d_server::config::CheckpointStoreKind;
use space3d_server::game::{GameDefinition, RoomSpec};
use space3d_server::gs::room::RoomControl;
use space3d_server::health::HealthState;
use space3d_server::lifecycle::LifecycleHandle;
use space3d_server::ps::PlayerServiceHandle;
use space3d_server::security::Secrets;
use space3d_server::{BuildOptions, ServerMain};
use std::time::Duration;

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
