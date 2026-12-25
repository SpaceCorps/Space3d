//! A real all-in-one server on this machine, stepped on a thread of its own.

use space3d_db::Db;
use space3d_server::config::{Role, ServerConfig};
use space3d_server::game::GameDefinition;
use space3d_server::health::HealthState;
use space3d_server::ps::PlayerServiceHandle;
use space3d_server::security::Secrets;
use space3d_server::{BuildOptions, ServerMain};
use std::sync::mpsc::{Sender, TryRecvError, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

pub struct Server {
    /// `http://127.0.0.1:port`, the player service and the game server.
    pub url: String,
    stop: Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    /// A server of `game` on `port`, with `db` for the player service: the same one again keeps the accounts.
    pub fn start(game: impl GameDefinition, port: u16, db: Db) -> Self {
        let (stop, stopped) = channel();
        let (ready, registered) = channel();
        let thread = std::thread::spawn(move || {
            let dir = tempfile::tempdir().unwrap();
            let mut app = ServerMain::with_config(game, config(port, dir.path()))
                .options(BuildOptions {
                    secrets: Some(Secrets::for_tests("fleet", &["admin"])),
                    db: Some(db),
                    ..Default::default()
                })
                .build()
                .expect("the server starts");
            let url = app.resources.expect::<PlayerServiceHandle>().url();
            let health = app.resources.expect::<HealthState>().clone();
            let (mut last, mut told) = (Instant::now(), false);
            while stopped.try_recv() == Err(TryRecvError::Empty) {
                let now = Instant::now();
                app.update(now - last);
                last = now;
                if !told && health.is_registered() {
                    ready.send(url.clone()).unwrap();
                    told = true;
                }
                std::thread::sleep(Duration::from_millis(4));
            }
        });
        let url = registered
            .recv_timeout(Duration::from_secs(20))
            .expect("the server is ready");
        Self {
            url,
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(thread) = self.thread.take() {
            thread.join().expect("the server thread ends");
        }
    }
}

fn config(port: u16, dir: &std::path::Path) -> ServerConfig {
    let mut config = ServerConfig {
        role: Role::AllInOne,
        server_id: "online-tests".into(),
        ..Default::default()
    };
    let bind = format!("127.0.0.1:{port}").parse().unwrap();
    config.game.bind = bind;
    config.player_service.bind = bind;
    config.admin.bind = "127.0.0.1:0".parse().unwrap();
    config.game.public_url = format!("ws://127.0.0.1:{port}/play");
    config.game.shards = 1;
    config.game.drain_timeout = Duration::from_secs(1);
    config.persistence.data_dir = dir.to_path_buf();
    // Every client of a test is 127.0.0.1.
    config.limits.max_connections_per_ip = 1_000;
    config.limits.handshakes_per_ip_per_min = 10_000;
    config.player_service.http_rps_per_ip = 10_000;
    config.player_service.login_attempts_per_min = 10_000;
    config
}
