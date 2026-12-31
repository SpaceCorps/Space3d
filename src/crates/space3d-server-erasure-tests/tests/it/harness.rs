//! A player service on loopback over a database that the test can read.

use space3d_core::App;
use space3d_db::Db;
use space3d_net::{Http, HttpRequest, Method};
use space3d_replication::PlayerId;
use space3d_replication::services::{DeviceCredentials, OnlineError, PlayerServiceClient};
use space3d_server::clock::{ManualUnixClock, SystemUnixClock, UnixClock};
use space3d_server::config::{QueueConfig, Role, ServerConfig};
use space3d_server::ps::store::StoreError;
use space3d_server::ps::{PlayerService, PlayerServiceHandle};
use space3d_server::security::Secrets;
use space3d_server::{AdminHandle, BuildOptions, NoGame, ServerMain};
use space3d_tasks::Task;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const ADMIN: &str = "admin-token";

/// Secrets of one player service: the same ones let a restarted service read the tokens of the one before.
pub fn secrets() -> Secrets {
    Secrets::for_tests("fleet", &[ADMIN])
}

pub struct Ps {
    pub app: App,
    /// Where a game server of the same process keeps its files; goes after the app.
    _data: tempfile::TempDir,
    pub url: String,
    pub clock: ManualUnixClock,
    pub http: Http,
}

impl Ps {
    pub fn start(db: &Db) -> Self {
        Self::start_with(db, secrets())
    }

    pub fn start_with(db: &Db, secrets: Secrets) -> Self {
        Self::start_as(Role::PlayerService, db, secrets)
    }

    /// A player service with a game server in the same process, as games ship it.
    pub fn start_all_in_one(db: &Db) -> Self {
        Self::start_as(Role::AllInOne, db, secrets())
    }

    fn start_as(role: Role, db: &Db, secrets: Secrets) -> Self {
        let data = tempfile::tempdir().expect("a folder");
        let mut config = ServerConfig {
            role,
            server_id: "ps-test".into(),
            ..Default::default()
        };
        config.game.bind = "127.0.0.1:0".parse().unwrap();
        config.persistence.data_dir = data.path().to_path_buf();
        config.player_service.bind = "127.0.0.1:0".parse().unwrap();
        config.admin.bind = "127.0.0.1:0".parse().unwrap();
        config.player_service.password_auth = true;
        config.player_service.client_writable_keys = vec!["settings".into()];
        config.matchmaking.queues = vec![QueueConfig {
            name: "duel".into(),
            mode: "duel".into(),
            teams: 2,
            team_size: 1,
            ..Default::default()
        }];
        // Start the manual clock at real time so client-side expiry checks agree with it.
        let clock = ManualUnixClock::at(SystemUnixClock.now_ms());
        let app = ServerMain::with_config(NoGame, config)
            .unix_clock(Arc::new(clock.clone()))
            .options(BuildOptions {
                secrets: Some(secrets),
                db: Some(db.clone()),
                ..Default::default()
            })
            .build()
            .expect("player service starts");
        let url = app.resources.expect::<PlayerServiceHandle>().url();
        Self {
            app,
            _data: data,
            url,
            clock,
            http: Http::new(),
        }
    }

    /// Move the service's clock past the time for which the device of a deleted account gets no new one.
    pub fn outlast_deletions(&self) {
        let session = self.service().config.player_service.session_ttl.as_millis() as i64;
        self.clock.set_ms(self.clock.now_ms() + session + 6_000);
    }

    pub fn service(&self) -> Arc<PlayerService> {
        self.app.resources.expect::<PlayerServiceHandle>().service.clone()
    }

    pub fn client(&self) -> PlayerServiceClient {
        PlayerServiceClient::new(&self.http, &self.url)
    }

    /// A client signed in as the guest of `device`.
    pub fn guest(&self, device: &DeviceCredentials, name: &str) -> PlayerServiceClient {
        let client = self.client();
        ok(client.login_guest(device, Some(name)));
        client
    }

    /// Status and body of a request to the public API, with `bearer` as the access token.
    pub fn public(&self, method: Method, path: &str, bearer: Option<&str>) -> (u16, String) {
        call(&self.http, method, format!("{}{path}", self.url), bearer, None)
    }

    /// Status and body of a request to the admin API, with `token` as the admin token.
    pub fn admin_with(
        &self,
        method: Method,
        path: &str,
        token: Option<&str>,
        body: Option<serde_json::Value>,
    ) -> (u16, String) {
        let addr = self.app.resources.expect::<AdminHandle>().addr;
        call(&self.http, method, format!("http://{addr}{path}"), token, body)
    }

    pub fn admin(&self, method: Method, path: &str, body: Option<serde_json::Value>) -> (u16, String) {
        self.admin_with(method, path, Some(ADMIN), body)
    }
}

pub fn call(
    http: &Http,
    method: Method,
    url: String,
    bearer: Option<&str>,
    body: Option<serde_json::Value>,
) -> (u16, String) {
    let mut request = HttpRequest::new(method, url);
    if let Some(token) = bearer {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    if let Some(body) = body {
        request = request.json(&body).expect("json");
    }
    let response = http.request(request).block().expect("task").expect("http");
    (response.status, response.text())
}

pub fn ok<T>(task: Task<Result<T, OnlineError>>) -> T {
    task.block().expect("task").expect("call succeeds")
}

pub fn err<T: std::fmt::Debug>(task: Task<Result<T, OnlineError>>) -> OnlineError {
    task.block().expect("task").expect_err("call fails")
}

/// The answer of a store operation.
pub fn stored<T>(task: Task<Result<T, StoreError>>) -> Result<T, StoreError> {
    task.block().expect("task")
}

/// A player's id as the database keeps it.
pub fn row_id(player: PlayerId) -> i64 {
    player.0 as i64
}

/// Wait until `done`, or fail the test.
pub fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < end, "gave up waiting until {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The number that `sql` (a `SELECT COUNT(*)`) answers for `param`.
pub fn count(db: &Db, sql: &str, param: impl Into<space3d_db::Value>) -> i64 {
    db.blocking()
        .query_one::<i64>(sql, [param.into()])
        .expect("query")
        .expect("a count")
}
