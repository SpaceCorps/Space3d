//! A real all-in-one server on this machine, stepped on a thread of its own.

use space3d_db::Db;
use space3d_server::config::{QueueConfig, Role, ServerConfig};
use space3d_server::game::GameDefinition;
use space3d_server::health::HealthState;
use space3d_server::ps::PlayerServiceHandle;
use space3d_server::security::Secrets;
use space3d_server::{BuildOptions, ServerMain};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::{Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// A port that nobody listens on, below those that systems give to connections (from 32768 up on Linux, 49152 on
/// macOS and Windows): none takes it before the server that is to listen there does. Each process starts at a random
/// place among them, so that the tests that run side by side do not walk the same ones.
pub fn free_port() -> u16 {
    use std::hash::{BuildHasher, RandomState};
    use std::sync::LazyLock;
    use std::sync::atomic::{AtomicU16, Ordering};
    static NEXT: LazyLock<AtomicU16> =
        LazyLock::new(|| AtomicU16::new((RandomState::new().hash_one(0) % 12_000) as u16));
    for _ in 0..12_000 {
        let port = 20_000 + NEXT.fetch_add(1, Ordering::Relaxed) % 12_000;
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
    panic!("no free port between 20000 and 32000");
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
        Self::matching(game, port, db, Vec::new())
    }

    /// The same, with the queues of matches that it has.
    pub fn matching(game: impl GameDefinition, port: u16, db: Db, queues: Vec<QueueConfig>) -> Self {
        let (stop, stopped) = channel();
        let (ready, registered) = channel();
        let thread = std::thread::spawn(move || {
            // A server that ran on this port before lets it go a moment after it is dropped.
            let end = Instant::now() + Duration::from_secs(10);
            while TcpListener::bind(("127.0.0.1", port)).is_err() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(5));
            }
            let dir = tempfile::tempdir().unwrap();
            let mut config = config(port, dir.path());
            config.matchmaking.queues = queues;
            let mut app = ServerMain::with_config(game, config)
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
    // Guests may make themselves an account.
    config.player_service.password_auth = true;
    config
}

/// A proxy in front of a server on this machine. While `hold` is set, the answer to a `DELETE` waits: the server has
/// done what was asked, and the client does not know it yet.
#[allow(dead_code, reason = "not every test program of this crate delays an answer")]
pub struct Proxy {
    /// `http://127.0.0.1:port`.
    pub url: String,
    pub hold: Arc<AtomicBool>,
}

#[allow(dead_code, reason = "not every test program of this crate delays an answer")]
impl Proxy {
    /// In front of the server at `upstream`, `http://127.0.0.1:port`.
    pub fn start(upstream: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let upstream = upstream.trim_start_matches("http://").to_owned();
        let hold = Arc::new(AtomicBool::new(false));
        let held = hold.clone();
        // It listens until the tests end.
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (upstream, held) = (upstream.clone(), held.clone());
                std::thread::spawn(move || drop(pass(stream, &upstream, &held)));
            }
        });
        Self { url, hold }
    }
}

/// One request to the server and its answer back; the connections close after.
fn pass(client: TcpStream, upstream: &str, hold: &AtomicBool) -> std::io::Result<()> {
    let mut reader = BufReader::new(client.try_clone()?);
    let mut head = String::new();
    reader.read_line(&mut head)?;
    let delete = head.starts_with("DELETE ");
    // So that the server closes after its answer, which is where the answer ends.
    head.push_str("connection: close\r\n");
    let mut length = 0;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 {
            return Ok(());
        }
        if let Some((name, value)) = header.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0);
        }
        head.push_str(&header);
        if header.trim().is_empty() {
            break;
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    let mut server = TcpStream::connect(upstream)?;
    server.write_all(head.as_bytes())?;
    server.write_all(&body)?;
    let mut answer = Vec::new();
    server.read_to_end(&mut answer)?;
    while delete && hold.load(SeqCst) {
        std::thread::sleep(Duration::from_millis(4));
    }
    (&client).write_all(&answer)
}

/// What a server answers a sign-in with: an account of this name, whose tokens end at `expires` (unix ms).
pub fn tokens(name: &str, expires: i64) -> String {
    format!(
        r#"{{"access_token":"a","access_expires_ms":{expires},"refresh_token":"r","refresh_expires_ms":{expires},"profile":{{"player_id":"0000000000000001","display_name":"{name}","kind":"guest","rating":1000.0,"created_ms":0}}}}"#
    )
}

/// What a [`Fake`] server answers.
pub struct Answer {
    pub status: u16,
    pub location: Option<String>,
    pub body: String,
}

impl Answer {
    pub fn json(status: u16, body: impl Into<String>) -> Self {
        Self {
            status,
            location: None,
            body: body.into(),
        }
    }

    /// The request arrives, and the connection closes without an answer.
    #[allow(dead_code, reason = "not every test program of this crate loses an answer")]
    pub fn lost() -> Self {
        Self::json(0, "")
    }
}

/// A server on this machine that answers each request as the test says, and keeps the paths it was asked for.
pub struct Fake {
    /// `http://127.0.0.1:port`.
    pub url: String,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Fake {
    pub fn start(answer: impl Fn(&str) -> Answer + Send + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let kept = asked.clone();
        // It listens until the tests end.
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let _ = serve(stream, &answer, &kept);
            }
        });
        Self { url, asked }
    }

    /// The paths asked for, in the order they came.
    pub fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

/// One request and its answer; the connection closes after.
fn serve(stream: TcpStream, answer: &impl Fn(&str) -> Answer, asked: &Mutex<Vec<String>>) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let path = line.split(' ').nth(1).unwrap_or_default().to_owned();
    let mut length = 0;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 || header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    reader.read_exact(&mut vec![0; length])?;
    asked.lock().unwrap().push(path.clone());
    let answer = answer(&path);
    if answer.status == 0 {
        return Ok(());
    }
    let location = answer
        .location
        .map_or(String::new(), |to| format!("location: {to}\r\n"));
    let mut stream = stream;
    write!(
        stream,
        "HTTP/1.1 {} Answer\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n{location}\r\n{}",
        answer.status,
        answer.body.len(),
        answer.body
    )
}
