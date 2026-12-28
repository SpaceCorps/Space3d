//! The game server serving the game's web page (`game.web_dir`): the page and the player API are on one address, and
//! the page may join though the list of origins names only others.
#![cfg(not(target_arch = "wasm32"))]

use space3d_core::App;
use space3d_server::config::{Role, ServerConfig};
use space3d_server::game::{GameDefinition, RoomSpec};
use space3d_server::gs::GameServerHandle;
use space3d_server::security::Secrets;
use space3d_server::{BuildOptions, ConfigError, ServerError, ServerMain};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::time::Duration;

const PAGE: &[u8] = b"<h1>the page</h1>";

/// A game with nothing in it: no room is opened here.
struct Bare;

impl GameDefinition for Bare {
    fn game_id(&self) -> &str {
        "page-test"
    }

    fn protocol(&self, _app: &mut App) {}

    fn build_room(&self, _app: &mut App, _spec: &RoomSpec) {}
}

/// A port that nobody listens on, below those that systems give to connections (from 32768 up on Linux, 49152 on
/// macOS and Windows): none takes it before the server that is to listen there does. Each process starts at a random
/// place among them, so that the tests that run side by side do not walk the same ones.
fn free_port() -> u16 {
    use std::hash::{BuildHasher, RandomState};
    use std::sync::LazyLock;
    use std::sync::atomic::{AtomicU16, Ordering};
    static NEXT: LazyLock<AtomicU16> =
        LazyLock::new(|| AtomicU16::new((RandomState::new().hash_one(0) % 12_000) as u16));
    for _ in 0..12_000 {
        let port = 20_000 + NEXT.fetch_add(1, Ordering::Relaxed) % 12_000;
        if TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
    panic!("no free port between 20000 and 32000");
}

/// Game server and player service in one process on one port, as the server of a C# game runs, with the page of
/// `dir/page`.
fn config(dir: &Path) -> ServerConfig {
    let port = free_port();
    let addr: SocketAddr = ([127, 0, 0, 1], port).into();
    let mut config = ServerConfig {
        role: Role::AllInOne,
        server_id: "page-test".into(),
        ..Default::default()
    };
    config.game.bind = addr;
    config.player_service.bind = addr;
    config.admin.bind = ([127, 0, 0, 1], 0).into();
    config.game.public_url = format!("ws://{addr}/play");
    config.game.shards = 1;
    config.game.web_dir = dir.join("page");
    config.persistence.data_dir = dir.to_path_buf();
    config
}

fn page(dir: &Path) {
    std::fs::create_dir_all(dir.join("page/game")).unwrap();
    std::fs::write(dir.join("page/index.html"), PAGE).unwrap();
    std::fs::write(dir.join("page/game/game.json"), "{}").unwrap();
}

fn start(config: ServerConfig) -> Result<App, ServerError> {
    ServerMain::with_config(Bare, config)
        .options(BuildOptions {
            secrets: Some(Secrets::for_tests("fleet", &["admin"])),
            db: Some(space3d_db::Db::open_in_memory()),
            ..Default::default()
        })
        .build()
}

/// The head and the body of the answer to `GET path`.
fn reply(addr: SocketAddr, path: &str) -> (String, Vec<u8>) {
    let request = format!("GET {path} HTTP/1.1\r\nhost: {addr}\r\nconnection: close\r\n\r\n");
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes).unwrap();
    let end = bytes.windows(4).position(|w| w == b"\r\n\r\n").expect("a whole reply");
    let head = String::from_utf8_lossy(&bytes[..end]).to_ascii_lowercase();
    (head, bytes[end + 4..].to_vec())
}

/// The status and the body of `GET path`.
fn ask(addr: SocketAddr, path: &str) -> (u16, Vec<u8>) {
    let (head, body) = reply(addr, path);
    (head.split(' ').nth(1).unwrap().parse().unwrap(), body)
}

/// Whether the answer to `GET path` says that the player API is where the page is.
fn marked(addr: SocketAddr, path: &str) -> bool {
    reply(addr, path).0.contains("\r\nx-space3d-player-api: 1")
}

/// The status line of the answer to a WebSocket upgrade of `/play`, asked by a page at `origin` (none: no browser).
fn upgrade(addr: SocketAddr, origin: Option<&str>) -> String {
    let origin = origin.map(|origin| format!("origin: {origin}\r\n")).unwrap_or_default();
    let request = format!(
        "GET /play HTTP/1.1\r\nhost: {addr}\r\nupgrade: websocket\r\nconnection: upgrade\r\n\
         sec-websocket-version: 13\r\nsec-websocket-key: dGhlIHNhbXBsZSBub25jZQ==\r\n{origin}\r\n"
    );
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).unwrap();
    line.trim_end().to_owned()
}

#[test]
fn the_page_and_what_the_server_did_before_are_on_one_address() {
    let dir = tempfile::tempdir().unwrap();
    page(dir.path());
    let config = config(dir.path());
    let addr = config.game.bind;
    let _server = start(config).expect("server starts");

    assert_eq!(ask(addr, "/"), (200, PAGE.to_vec()));
    assert_eq!(ask(addr, "/game/game.json"), (200, b"{}".to_vec()));
    assert_eq!(ask(addr, "/ping"), (200, b"pong".to_vec()));
    assert_eq!(ask(addr, "/v1/status").0, 200);
    // Unhealthy while nothing steps the server, but it is the health check that answers.
    let health = ask(addr, "/healthz").1;
    assert!(health == b"ok" || health == b"unhealthy");
    assert_eq!(ask(addr, "/internal/v1/checkpoints").0, 401);
    assert_eq!(ask(addr, "/.env").0, 404);
    // By this the page knows its server, at whatever name and port it was opened.
    assert!(marked(addr, "/game/game.json"));
}

#[test]
fn the_server_page_may_join_though_only_other_pages_are_listed() {
    let dir = tempfile::tempdir().unwrap();
    page(dir.path());
    let mut config = config(dir.path());
    config.game.allowed_origins = vec!["https://listed.example".into()];
    let addr = config.game.bind;
    let server = start(config).expect("server starts");

    let own = format!("http://{addr}");
    // The upgrade is not all: the gatekeeper asks again about each link that the listener lets through.
    let gate = server.resources.expect::<GameServerHandle>().gate.clone();
    let listed = gate.lock().config().allowed_origins.clone();
    assert!(listed.contains(&own), "{listed:?}");
    for origin in [Some(own.as_str()), Some("https://listed.example"), None] {
        let answer = upgrade(addr, origin);
        assert!(answer.starts_with("HTTP/1.1 101"), "{origin:?}: {answer}");
    }
    let answer = upgrade(addr, Some("https://other.example"));
    assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
}

#[test]
fn without_a_page_the_list_of_origins_is_as_given() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = config(dir.path());
    config.game.web_dir = Default::default();
    config.game.allowed_origins = vec!["https://listed.example".into()];
    let addr = config.game.bind;
    let _server = start(config).expect("server starts");

    let answer = upgrade(addr, Some(&format!("http://{addr}")));
    assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
    assert_eq!(ask(addr, "/").0, 404);
    assert!(!marked(addr, "/ping"));
}

#[test]
fn a_folder_without_a_page_stops_the_server() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("page")).unwrap();
    let Err(error) = start(config(dir.path())) else {
        panic!("a server started without its page");
    };
    assert!(
        matches!(&error, ServerError::Config(ConfigError::Invalid { key, .. }) if key == "game.web_dir"),
        "{error}"
    );
}

#[test]
fn the_own_origin_is_that_of_the_public_url() {
    let mut config = ServerConfig::default();
    config.game.web_dir = "page".into();
    config.game.allowed_origins = vec!["https://listed.example".into()];
    for (public_url, own) in [
        ("wss://Play.Example.com:443/play", "https://play.example.com"),
        ("wss://play.example.com:8443/play", "https://play.example.com:8443"),
        ("ws://127.0.0.1:7777/play", "http://127.0.0.1:7777"),
        ("ws://[::1]:80/play", "http://[::1]"),
    ] {
        config.game.public_url = public_url.into();
        assert_eq!(
            config.allowed_origins(),
            ["https://listed.example", own],
            "{public_url}"
        );
    }
    config.game.allowed_origins.clear();
    assert!(config.allowed_origins().is_empty(), "an empty list lets any page join");
}
