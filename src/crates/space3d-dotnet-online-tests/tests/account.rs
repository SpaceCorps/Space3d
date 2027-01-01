//! Who the player is: addresses, names, this device's secrets and profiles, the guest account at a real server, and
//! the session's tokens.
#![cfg(not(target_arch = "wasm32"))]

mod common;

use common::{Answer, Fake, Server, free_port, tokens};
use space3d_core::App;
use space3d_db::{Db, DbConfig, DbError, rusqlite};
use space3d_dotnet_online::{Account, Address, Device, Trouble, clean_name, sign_in};
use space3d_net::{Http, HttpConfig, RetryPolicy};
use space3d_replication::PlayerId;
use space3d_replication::api::{AccountKind, RegisterRequest, SessionTokens};
use space3d_replication::services::{DeviceCredentials, OnlineError, PlayerServiceClient};
use space3d_server::game::{GameDefinition, RoomSpec};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A game without anything to play: only accounts are asked for.
struct NothingToPlay;

impl GameDefinition for NothingToPlay {
    fn game_id(&self) -> &str {
        "Demo"
    }

    fn protocol(&self, _app: &mut App) {}

    fn build_room(&self, _app: &mut App, _spec: &RoomSpec) {}
}

fn server() -> Server {
    Server::start(NothingToPlay, free_port(), Db::open_in_memory())
}

fn sign_in_at(url: &str, device: &mut Device, profile: &str, name: &str) -> Result<Account, Trouble> {
    let server = Address::parse(url).unwrap();
    let profile = device.profile("Demo", &server, profile)?;
    let secret = device.secret("Demo", &server, &profile);
    let http = space3d_net::Http::new();
    sign_in(&http, &server, secret, name, "Demo", 0)
        .block()
        .expect("an answer")
}

fn path(folder: &tempfile::TempDir) -> &str {
    folder.path().to_str().unwrap()
}

#[test]
fn the_next_run_has_the_same_account() {
    let server = server();
    let folder = tempfile::tempdir().unwrap();
    let sign = |name: &str| sign_in_at(&server.url, &mut Device::open(path(&folder)), "", name).unwrap();
    let first = sign("");
    assert!(first.name().starts_with("Guest-"), "{}", first.name());
    let second = sign("");
    assert_eq!((second.player(), second.name()), (first.player(), first.name()));
    // A given name becomes the account's, and stays.
    let renamed = sign("alice");
    assert_eq!((renamed.player(), renamed.name()), (first.player(), "alice"));
    assert_eq!(sign("").name(), "alice");
}

#[test]
fn copies_that_run_at_once_have_accounts_of_their_own() {
    let server = server();
    let folder = tempfile::tempdir().unwrap();
    let mut one = Device::open(path(&folder));
    let mut two = Device::open(path(&folder));
    let sign = |device: &mut Device, profile: &str| sign_in_at(&server.url, device, profile, "").unwrap().player();
    let first = sign(&mut one, "");
    let second = sign(&mut two, "");
    assert_ne!(first, second);
    // The same copy again is who it was.
    assert_eq!(sign(&mut two, ""), second);
    // Once a copy is gone, the next one takes its place.
    drop(one);
    assert_eq!(sign(&mut Device::open(path(&folder)), ""), first);
    // A named profile is its own account, whichever copy asks for it.
    let carol = sign(&mut two, "carol");
    assert!(carol != first && carol != second);
    assert_eq!(sign(&mut Device::open(path(&folder)), "carol"), carol);
}

#[test]
fn no_name_takes_over_the_account_of_a_copy_without_one() {
    let server = server();
    let folder = tempfile::tempdir().unwrap();
    let sign = |device: &mut Device, profile: &str| sign_in_at(&server.url, device, profile, "").unwrap().player();
    let first = sign(&mut Device::open(path(&folder)), "");
    assert_ne!(sign(&mut Device::open(path(&folder)), "#1"), first);
    assert_eq!(sign(&mut Device::open(path(&folder)), ""), first);
}

#[test]
fn a_name_that_a_server_answers_is_kept_to_what_a_name_can_be() {
    let long = tokens(&format!("a\\u0007\\n{}", "b".repeat(100_000)), 0);
    let server = Fake::start(move |_| Answer::json(200, long.clone()));
    let folder = tempfile::tempdir().unwrap();
    let account = sign_in_at(&server.url, &mut Device::open(path(&folder)), "", "").unwrap();
    assert_eq!(account.name(), format!("a{}", "b".repeat(31)));
}

#[test]
fn an_expiry_that_makes_no_sense_is_no_crash() {
    let server = Fake::start(|path| match path {
        "/v1/play/quick" => Answer::json(429, r#"{"code":"no_capacity","message":"full"}"#),
        _ => Answer::json(200, tokens("bob", i64::MIN)),
    });
    let folder = tempfile::tempdir().unwrap();
    let account = sign_in_at(&server.url, &mut Device::open(path(&folder)), "", "bob").unwrap();
    let answer = account.quick_play("play").block().expect("an answer");
    assert!(matches!(answer, Err(Trouble::Later { after: None, .. })), "{answer:?}");
    assert!(
        server.asked().iter().any(|path| path == "/v1/play/quick"),
        "{:?}",
        server.asked()
    );
}

#[test]
fn a_server_that_is_no_player_service_is_said() {
    let server = Fake::start(|_| Answer::json(404, "nothing here"));
    let folder = tempfile::tempdir().unwrap();
    let trouble = sign_in_at(&server.url, &mut Device::open(path(&folder)), "", "")
        .err()
        .expect("no account");
    assert_eq!(
        trouble,
        Trouble::Network(format!(
            "{} answered HTTP 404: is it the address of a Space3d server with accounts?",
            server.url
        ))
    );
}

#[test]
fn a_long_name_logs_in_cut_to_32_characters() {
    let server = server();
    let folder = tempfile::tempdir().unwrap();
    let sign = |name: &str| sign_in_at(&server.url, &mut Device::open(path(&folder)), "", name).unwrap();
    let new = sign(&format!("  a\u{7}b\n{}", "c".repeat(40)));
    assert_eq!(new.name(), format!("ab{}", "c".repeat(30)));
    assert_eq!(sign(&"é".repeat(40)).name(), "é".repeat(32));
}

#[test]
fn a_database_that_cannot_be_opened_is_an_error() {
    let server = server();
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir(folder.path().join("online.db")).unwrap();
    let trouble = sign_in_at(&server.url, &mut Device::open(path(&folder)), "", "")
        .err()
        .expect("no account");
    assert!(
        matches!(&trouble, Trouble::Final(why) if why.starts_with("cannot keep an account on this device: ")),
        "{trouble:?}"
    );
}

/// Holds the database at `path` for writing, as another copy of the game does while it sets it up or writes to it,
/// until it commits or is dropped. SQLite refuses to set a connection up then at once, without its busy handler, so
/// that only the clock of `space3d-db` says how long that is tried. A write of a connection that is set up waits in
/// the busy handler first.
fn hold(path: &Path) -> rusqlite::Connection {
    let holder = rusqlite::Connection::open(path).unwrap();
    // A table first, so that the COMMIT has nothing to write.
    holder.execute_batch("CREATE TABLE holder(x); BEGIN IMMEDIATE").unwrap();
    holder
}

/// The store at `path` with a busy timeout of `millis`.
fn store_at(path: &Path, millis: u64, reopen_when_busy: bool) -> Db {
    Db::open_with(DbConfig {
        busy_timeout: Duration::from_millis(millis),
        reopen_when_busy,
        ..DbConfig::new(path)
    })
}

/// Closes the file of `db`, so that its folder can be removed: dropping a `Db` does not wait for its worker.
fn close(db: Db) {
    let closed = db.with_connection(|connection| {
        *connection = rusqlite::Connection::open_in_memory()?;
        Ok(())
    });
    closed.block().expect("an answer").unwrap();
}

#[test]
fn a_store_that_is_held_longer_than_the_busy_timeout_is_waited_for() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("online.db");
    let holder = hold(&path);
    let db = store_at(&path, 1_000, false);
    let kept = db.kv("test").set("kept", &1);
    // Two busy timeouts, as when the disk is slow for the one that holds it.
    std::thread::sleep(Duration::from_secs(2));
    holder.execute_batch("COMMIT").unwrap();
    kept.block().expect("an answer").unwrap();
    close(db);
}

#[test]
fn a_store_that_was_busy_is_opened_by_a_later_call() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("online.db");
    let holder = hold(&path);
    let db = store_at(&path, 1_000, true);
    let store = db.kv("test");
    // Held for as long as the first try to open takes.
    let mut waiting = [1, 2, 3].map(|number| store.set("kept", &number)).into_iter();
    let mut answer = || waiting.next().unwrap().block().expect("an answer");
    let first = answer();
    assert!(matches!(first, Err(DbError::Open(_))), "{first:?}");
    // The calls that waited for the same try get what it brought, and so does one that is asked right after: they
    // do not each try, and wait, for themselves.
    for next in [answer(), answer()] {
        assert!(matches!(next, Err(DbError::Open(_))), "{next:?}");
    }
    let asked = Instant::now();
    let soon = store.set("kept", &4).block().expect("an answer");
    assert!(matches!(soon, Err(DbError::Open(_))), "{soon:?}");
    assert!(asked.elapsed() < Duration::from_secs(3), "{:?}", asked.elapsed());
    // A busy timeout after that try, a call tries anew, and the file is held still: the calls right after this try
    // get what it brought too.
    std::thread::sleep(Duration::from_millis(1_500));
    let again = store.set("kept", &5).block().expect("an answer");
    assert!(matches!(again, Err(DbError::Open(_))), "{again:?}");
    let asked = Instant::now();
    let soon = store.set("kept", &6).block().expect("an answer");
    assert!(matches!(soon, Err(DbError::Open(_))), "{soon:?}");
    assert!(asked.elapsed() < Duration::from_secs(3), "{:?}", asked.elapsed());
    drop(holder);
    std::thread::sleep(Duration::from_millis(1_500));
    store.set("kept", &7).block().expect("an answer").unwrap();
    close(db);
}

#[test]
fn a_store_that_was_busy_stays_closed_unless_it_is_to_be_opened_again() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("online.db");
    let holder = hold(&path);
    let db = store_at(&path, 10, false);
    let set = || db.kv("test").set("kept", &1).block().expect("an answer");
    let refused = set();
    assert!(matches!(refused, Err(DbError::Open(_))), "{refused:?}");
    drop(holder);
    // Long enough that one which is to be opened again would be.
    std::thread::sleep(Duration::from_millis(100));
    let still = set();
    assert!(matches!(still, Err(DbError::Open(_))), "{still:?}");
}

#[test]
fn a_store_that_failed_for_another_reason_is_not_opened_again() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("online.db");
    std::fs::create_dir(&path).unwrap();
    let db = store_at(&path, 10, true);
    let set = || db.kv("test").set("kept", &1).block().expect("an answer");
    let refused = set();
    assert!(matches!(refused, Err(DbError::Open(_))), "{refused:?}");
    std::fs::remove_dir(&path).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    let still = set();
    assert!(matches!(still, Err(DbError::Open(_))), "{still:?}");
}

#[test]
fn a_secret_is_written_although_the_store_is_held_for_longer_than_the_busy_timeout() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("online.db");
    let db = store_at(&path, 250, false);
    let store = db.kv("test");
    // Open, and with no secret yet, before the other one holds it.
    let kept = store.get::<DeviceCredentials>(DeviceCredentials::KEY).block();
    assert_eq!(kept.expect("an answer").unwrap(), None);
    let holder = hold(&path);
    let secret = DeviceCredentials::load_or_create(&store);
    // More than two busy timeouts.
    std::thread::sleep(Duration::from_millis(600));
    holder.execute_batch("COMMIT").unwrap();
    secret.block().expect("an answer").unwrap();
    close(db);
}

#[test]
fn a_secret_is_read_although_the_store_is_held_for_longer_than_the_busy_timeout() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("online.db");
    // Without a write-ahead log, a reader waits for one that holds the file.
    let db = Db::open_with(DbConfig {
        busy_timeout: Duration::from_millis(250),
        wal: false,
        ..DbConfig::new(&path)
    });
    let store = db.kv("test");
    let first = DeviceCredentials::load_or_create(&store)
        .block()
        .expect("an answer")
        .unwrap();
    let holder = rusqlite::Connection::open(&path).unwrap();
    holder.execute_batch("BEGIN EXCLUSIVE").unwrap();
    let again = DeviceCredentials::load_or_create(&store);
    // More than two busy timeouts.
    std::thread::sleep(Duration::from_millis(600));
    holder.execute_batch("COMMIT").unwrap();
    assert_eq!(again.block().expect("an answer").unwrap(), first);
    close(db);
}

#[test]
fn a_secret_that_another_copy_keeps_meanwhile_is_used_and_not_replaced() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("online.db");
    let db = store_at(&path, 500, false);
    let store = db.kv("test");
    // Open, and with no secret yet, before the other copy writes its own.
    let kept = store.get::<DeviceCredentials>(DeviceCredentials::KEY).block();
    assert_eq!(kept.expect("an answer").unwrap(), None);
    let theirs = DeviceCredentials::generate();
    let other = rusqlite::Connection::open(&path).unwrap();
    // Its COMMIT is to take no time: the other one waits only so long.
    other
        .execute_batch("PRAGMA synchronous = OFF; BEGIN IMMEDIATE")
        .unwrap();
    other
        .execute(
            "INSERT INTO space3d_kv (namespace, key, value, updated_at) VALUES ('test', ?1, ?2, 0)",
            [DeviceCredentials::KEY, &serde_json::to_string(&theirs).unwrap()],
        )
        .unwrap();
    // It finds none, since that one is not committed, and makes its own.
    let secret = DeviceCredentials::load_or_create(&store);
    std::thread::sleep(Duration::from_millis(600));
    other.execute_batch("COMMIT").unwrap();
    assert_eq!(secret.block().expect("an answer").unwrap(), theirs);
    close(db);
}

#[test]
fn a_store_that_stays_held_is_given_up_on() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("online.db");
    let db = store_at(&path, 50, false);
    let store = db.kv("test");
    let kept = store.get::<DeviceCredentials>(DeviceCredentials::KEY).block();
    assert_eq!(kept.expect("an answer").unwrap(), None);
    let holder = hold(&path);
    let secret = DeviceCredentials::load_or_create(&store).block().expect("an answer");
    assert!(
        matches!(&secret, Err(OnlineError::Storage(why)) if why.contains("locked")),
        "{secret:?}"
    );
    drop(holder);
    close(db);
}

#[test]
fn a_damaged_secret_is_replaced() {
    let folder = tempfile::tempdir().unwrap();
    let db = store_at(&folder.path().join("online.db"), 1_000, false);
    let store = db.kv("test");
    let damaged = DeviceCredentials {
        device_id: "x".into(),
        device_secret: "y".into(),
    };
    let set = store.set(DeviceCredentials::KEY, &damaged).block();
    set.expect("an answer").unwrap();
    let fresh = DeviceCredentials::load_or_create(&store)
        .block()
        .expect("an answer")
        .unwrap();
    assert!(fresh.is_well_formed());
    let kept = store.get::<DeviceCredentials>(DeviceCredentials::KEY).block();
    assert_eq!(kept.expect("an answer").unwrap(), Some(fresh));
    close(db);
}

#[test]
fn a_secret_that_cannot_be_read_is_not_replaced() {
    let folder = tempfile::tempdir().unwrap();
    let db = Db::open(folder.path().join("online.db"));
    let store = db.kv("space3d.online/Demo/https://game.example.com/#1");
    DeviceCredentials::load_or_create(&store).block().unwrap().unwrap();
    // A blob where the text was: there is a secret, and it cannot be read.
    db.execute("UPDATE space3d_kv SET value = x'00ff'", ())
        .block()
        .unwrap()
        .unwrap();
    let error = DeviceCredentials::load_or_create(&store).block().unwrap().unwrap_err();
    assert!(matches!(error, OnlineError::Storage(_)), "{error}");
    let kept: Vec<(String,)> = db
        .query("SELECT typeof(value) FROM space3d_kv", ())
        .block()
        .unwrap()
        .unwrap();
    assert_eq!(kept, [("blob".to_owned(),)]);
}

#[test]
fn a_server_that_is_not_there_cannot_be_reached() {
    let url = format!("http://127.0.0.1:{}", free_port());
    let folder = tempfile::tempdir().unwrap();
    let trouble = sign_in_at(&url, &mut Device::open(path(&folder)), "", "")
        .err()
        .expect("no account");
    assert_eq!(trouble, Trouble::Network(format!("cannot reach {url}")));
}

#[test]
fn only_https_and_this_machine_are_addresses() {
    for good in [
        "https://game.example.com",
        "https://game.example.com/",
        "https://game.example.com:8443",
        "http://localhost:7777",
        "http://127.0.0.1:7777",
        "http://[::1]:7777/",
    ] {
        assert!(Address::parse(good).is_ok(), "{good}");
    }
    let address = Address::parse("HTTPS://Game.Example.com:443/").unwrap();
    assert_eq!(address.origin(), "https://game.example.com");
    for bad in [
        "http://192.168.0.2",
        "http://192.168.0.2:7777",
        "http://game.example.com",
        "https://game.example.com/play",
        "https://game.example.com/?a=1",
        "https://game.example.com#x",
        "https://someone@game.example.com",
        "ws://127.0.0.1:7777/play",
        "game.example.com",
        "https://",
    ] {
        let why = Address::parse(bad).expect_err(bad);
        assert!(why.ends_with("Write https://host or https://host:port"), "{why}");
        assert!(why.starts_with(bad), "{why}");
    }
}

#[test]
fn an_https_server_gives_only_wss_rooms() {
    let public = Address::parse("https://game.example.com").unwrap();
    assert_eq!(public.room("wss://game.example.com/play"), Ok(()));
    assert_eq!(
        public.room("ws://127.0.0.1:7777/play"),
        Err("the server's public address is not set (`SPACE3D__GAME__PUBLIC_URL`)".into())
    );
    assert!(public.room("https://game.example.com").is_err());
    let local = Address::parse("http://127.0.0.1:7777").unwrap();
    assert_eq!(local.room("ws://127.0.0.1:7777/play"), Ok(()));
    assert_eq!(local.room("wss://game.example.com/play"), Ok(()));
}

#[test]
fn a_name_keeps_only_what_a_server_takes() {
    assert_eq!(clean_name("  bob\u{0} "), "bob");
    assert_eq!(clean_name("\t\n "), "");
    assert_eq!(clean_name(&format!("{} x", "a".repeat(31))), "a".repeat(31));
}

/// Logged in as a new guest at `url`.
fn guest(url: &str) -> PlayerServiceClient {
    guest_with(&Http::new(), url)
}

/// The same, over `http`.
fn guest_with(http: &Http, url: &str) -> PlayerServiceClient {
    let api = PlayerServiceClient::new(http, url);
    let tokens = api.login_guest(&DeviceCredentials::generate(), None);
    tokens.block().unwrap().unwrap();
    api
}

/// Change the tokens that the client holds.
fn tamper(api: &PlayerServiceClient, change: impl FnOnce(&mut SessionTokens)) {
    let mut tokens = api.session().unwrap();
    change(&mut tokens);
    api.set_session(Some(tokens));
}

/// Several calls at once, and all of them answered.
fn at_once(api: &PlayerServiceClient) {
    let calls: Vec<_> = (0..4).map(|_| api.me()).collect();
    for call in calls {
        call.block().unwrap().unwrap();
    }
}

#[test]
fn calls_at_once_on_a_token_that_runs_out_refresh_it_once() {
    let server = server();
    let api = guest(&server.url);
    tamper(&api, |tokens| tokens.access_expires_ms = 0);
    let before = api.session().unwrap().refresh_token;
    // Two refreshes with one token would end the session.
    at_once(&api);
    assert_ne!(api.session().unwrap().refresh_token, before);
    api.refresh().block().unwrap().unwrap();
}

#[test]
fn a_token_that_is_refused_is_refreshed_and_the_call_sent_again() {
    let server = server();
    let api = guest(&server.url);
    // As after a server that made new keys, or with a clock that is far behind: the token looks good here.
    tamper(&api, |tokens| tokens.access_token = "no token".into());
    at_once(&api);
    api.refresh().block().unwrap().unwrap();
}

/// What a server answers for the player's profile.
const PROFILE: &str =
    r#"{"player_id":"0000000000000001","display_name":"x","kind":"guest","rating":1000.0,"created_ms":0}"#;
const REFUSED: &str = r#"{"code":"unauthorized","message":"no"}"#;
const LATER: &str = r#"{"code":"internal","message":"later"}"#;

/// How often `server` was asked for new tokens.
fn refreshes(server: &Fake) -> usize {
    server.asked().iter().filter(|path| *path == "/v1/auth/refresh").count()
}

/// Answers a refresh late, so that the calls made at once all find the old token still there.
#[test]
fn calls_at_once_ask_once_for_a_token_that_runs_out() {
    let server = Fake::start(|path| match path {
        "/v1/me" => Answer::json(200, PROFILE),
        "/v1/auth/refresh" => {
            std::thread::sleep(Duration::from_millis(300));
            Answer::json(200, tokens("hal", i64::MAX))
        }
        _ => Answer::json(200, tokens("hal", 0)),
    });
    let api = guest(&server.url);
    at_once(&api);
    assert_eq!(refreshes(&server), 1, "{:?}", server.asked());
}

/// All four calls are refused before the first new token is there.
#[test]
fn calls_at_once_ask_once_for_a_token_that_is_refused() {
    let asked = AtomicUsize::new(0);
    let server = Fake::start(move |path| match path {
        "/v1/me" if asked.fetch_add(1, Ordering::SeqCst) < 4 => Answer::json(401, REFUSED),
        "/v1/me" => Answer::json(200, PROFILE),
        "/v1/auth/refresh" => {
            std::thread::sleep(Duration::from_millis(300));
            // Another token than the refused one, as a server gives.
            Answer::json(200, tokens("ida", i64::MAX).replace(r#""a","access"#, r#""b","access"#))
        }
        _ => Answer::json(200, tokens("ida", i64::MAX)),
    });
    let api = guest(&server.url);
    at_once(&api);
    assert_eq!(refreshes(&server), 1, "{:?}", server.asked());
}

#[test]
fn a_clock_that_is_wrong_does_not_refresh_before_every_call() {
    // Every token that this server gives has run out by the clock here.
    let server = Fake::start(|path| match path {
        "/v1/me" => Answer::json(200, PROFILE),
        _ => Answer::json(200, tokens("carol", 0)),
    });
    let api = guest(&server.url);
    for _ in 0..3 {
        api.me().block().unwrap().unwrap();
    }
    let asked = ["/v1/auth/guest", "/v1/auth/refresh", "/v1/me", "/v1/me", "/v1/me"];
    assert_eq!(server.asked(), asked);
}

#[test]
fn a_refresh_ahead_that_does_not_come_through_costs_nothing() {
    let server = Fake::start(|path| match path {
        "/v1/me" => Answer::json(200, PROFILE),
        "/v1/auth/refresh" => Answer::json(429, r#"{"code":"rate_limited","message":"wait"}"#),
        _ => Answer::json(200, tokens("dave", 0)),
    });
    let api = guest(&server.url);
    api.me().block().unwrap().unwrap();
    assert!(api.is_logged_in());
    assert_eq!(server.asked(), ["/v1/auth/guest", "/v1/auth/refresh", "/v1/me"]);
}

#[test]
fn a_deletion_whose_answer_is_lost_is_asked_again() {
    let deletions = AtomicUsize::new(0);
    let server = Fake::start(move |path| match path {
        // The first one reaches the server, and its answer does not come back.
        "/v1/me" if deletions.fetch_add(1, Ordering::SeqCst) == 0 => Answer::lost(),
        "/v1/me" => Answer::json(204, ""),
        _ => Answer::json(200, tokens("kim", i64::MAX)),
    });
    let api = guest(&server.url);
    api.delete_account(None).block().unwrap().unwrap();
    assert!(!api.is_logged_in());
    assert_eq!(server.asked(), ["/v1/auth/guest", "/v1/me", "/v1/me"]);
}

/// While the first answer is on its way, another call of the player finds its token refused and ends the session. The
/// deletion is asked again all the same, with the token that it went with.
#[test]
fn a_deletion_is_asked_again_although_the_session_is_gone_meanwhile() {
    let shared: Arc<Mutex<Option<PlayerServiceClient>>> = Arc::default();
    let (client, deletions) = (shared.clone(), AtomicUsize::new(0));
    let server = Fake::start(move |path| match path {
        "/v1/me" if deletions.fetch_add(1, Ordering::SeqCst) == 0 => {
            // As a refresh that the service refuses does.
            client.lock().unwrap().as_ref().unwrap().set_session(None);
            Answer::lost()
        }
        "/v1/me" => Answer::json(204, ""),
        _ => Answer::json(200, tokens("kim", i64::MAX)),
    });
    let api = guest(&server.url);
    *shared.lock().unwrap() = Some(api.clone());
    api.delete_account(None).block().unwrap().unwrap();
    assert_eq!(server.asked(), ["/v1/auth/guest", "/v1/me", "/v1/me"]);
}

/// A token that has run out by the second try tells nothing about the account: the answer is that of the first try, and
/// the session stays for the next one.
#[test]
fn a_deletion_that_is_refused_when_asked_again_keeps_the_first_answer() {
    let deletions = AtomicUsize::new(0);
    let server = Fake::start(move |path| match path {
        "/v1/me" if deletions.fetch_add(1, Ordering::SeqCst) == 0 => Answer::lost(),
        "/v1/me" => Answer::json(401, REFUSED),
        _ => Answer::json(200, tokens("kim", i64::MAX)),
    });
    let api = guest(&server.url);
    let error = api.delete_account(None).block().unwrap().unwrap_err();
    assert!(matches!(error, OnlineError::Net(_)), "{error:?}");
    assert!(api.is_logged_in());
    assert_eq!(server.asked(), ["/v1/auth/guest", "/v1/me", "/v1/me"]);
}

#[test]
fn a_session_that_the_server_has_ended_is_gone() {
    let server = Fake::start(|path| match path {
        "/v1/auth/guest" => Answer::json(200, tokens("erin", i64::MAX)),
        _ => Answer::json(401, REFUSED),
    });
    let api = guest(&server.url);
    assert_eq!(api.me().block().unwrap().unwrap_err().status(), Some(401));
    assert!(!api.is_logged_in());
    assert_eq!(api.me().block(), Some(Err(OnlineError::NotLoggedIn)));
    assert_eq!(server.asked(), ["/v1/auth/guest", "/v1/me", "/v1/auth/refresh"]);
}

#[test]
fn a_call_that_is_refused_twice_is_not_sent_a_third_time() {
    let server = Fake::start(|path| match path {
        "/v1/me" => Answer::json(401, REFUSED),
        _ => Answer::json(200, tokens("finn", i64::MAX)),
    });
    let api = guest(&server.url);
    assert_eq!(api.me().block().unwrap().unwrap_err().status(), Some(401));
    let asked = ["/v1/auth/guest", "/v1/me", "/v1/auth/refresh", "/v1/me"];
    assert_eq!(server.asked(), asked);
}

/// All four calls are under way when the one refresh fails.
#[test]
fn calls_that_wait_for_a_refresh_that_fails_fail_with_it() {
    let server = Fake::start(|path| match path {
        "/v1/me" => Answer::json(401, REFUSED),
        "/v1/auth/refresh" => {
            std::thread::sleep(Duration::from_millis(300));
            Answer::json(503, LATER)
        }
        _ => Answer::json(200, tokens("jan", i64::MAX)),
    });
    let api = guest(&server.url);
    let calls: Vec<_> = (0..4).map(|_| api.me()).collect();
    for call in calls {
        assert_eq!(call.block().unwrap().unwrap_err().status(), Some(503));
    }
    assert_eq!(refreshes(&server), 1, "{:?}", server.asked());
    // The session is not lost, and a call that is made after asks again.
    assert!(api.is_logged_in());
    assert_eq!(api.me().block().unwrap().unwrap_err().status(), Some(503));
    assert_eq!(refreshes(&server), 2, "{:?}", server.asked());
}

#[test]
fn a_refresh_is_not_sent_again_by_the_retries_of_the_http_client() {
    let server = Fake::start(|path| match path {
        "/v1/me" => Answer::json(200, PROFILE),
        "/v1/auth/refresh" => Answer::json(503, LATER),
        _ => Answer::json(200, tokens("kim", 0)),
    });
    let http = Http::with_config(HttpConfig {
        retry: RetryPolicy::exponential(2),
        ..Default::default()
    });
    let api = guest_with(&http, &server.url);
    api.me().block().unwrap().unwrap();
    assert_eq!(refreshes(&server), 1, "{:?}", server.asked());
}

#[test]
fn a_guest_whose_token_is_refused_is_refreshed_before_the_upgrade() {
    let server = server();
    let api = guest(&server.url);
    let player = api.session().unwrap().profile.player_id;
    // As when a guest makes an account after the hour that its token lasts.
    tamper(&api, |tokens| tokens.access_token = "no token".into());
    let account = RegisterRequest {
        username: "lea".into(),
        password: "correct horse battery".into(),
        display_name: "Lea".into(),
    };
    let profile = api.register(&account).block().unwrap().unwrap().profile;
    assert_eq!((profile.player_id, profile.kind), (player, AccountKind::Password));
    // The answer is the session from now on.
    assert_eq!(api.session().unwrap().profile.kind, AccountKind::Password);
    api.me().block().unwrap().unwrap();
}

/// Wait until `server` has been asked for `path`: its answer can then be held back while the client changes.
fn wait_until_asked(server: &Fake, path: &str) {
    let since = Instant::now();
    while !server.asked().iter().any(|asked| asked == path) {
        assert!(since.elapsed() < Duration::from_secs(10), "{:?}", server.asked());
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The session that `api` holds, made into one of another player.
fn another_player(api: &PlayerServiceClient) -> SessionTokens {
    let mut tokens = api.session().unwrap();
    tokens.profile.player_id = PlayerId(2);
    tokens.access_token = "b".into();
    tokens
}

#[test]
fn a_refused_call_is_not_sent_again_as_another_player() {
    let (hold, held) = channel::<()>();
    let server = Fake::start(move |path| match path {
        "/v1/me" => {
            // Until `hold` is dropped.
            let _ = held.recv();
            Answer::json(401, REFUSED)
        }
        _ => Answer::json(200, tokens("mia", i64::MAX)),
    });
    let api = guest(&server.url);
    let call = api.me();
    wait_until_asked(&server, "/v1/me");
    api.set_session(Some(another_player(&api)));
    drop(hold);
    assert_eq!(call.block(), Some(Err(OnlineError::NotLoggedIn)));
    assert_eq!(server.asked(), ["/v1/auth/guest", "/v1/me"]);
}

/// What `logout` leaves behind, and a login of another player, both stay.
#[test]
fn a_late_answer_to_an_upgrade_does_not_replace_what_came_meanwhile() {
    for login in [false, true] {
        let (hold, held) = channel::<()>();
        let server = Fake::start(move |path| {
            if path == "/v1/auth/register" {
                let _ = held.recv();
            }
            Answer::json(200, tokens("ola", i64::MAX))
        });
        let api = guest(&server.url);
        let account = RegisterRequest {
            username: "ola".into(),
            password: "correct horse battery".into(),
            display_name: "Ola".into(),
        };
        let upgrade = api.register(&account);
        wait_until_asked(&server, "/v1/auth/register");
        let meanwhile = login.then(|| another_player(&api));
        api.set_session(meanwhile.clone());
        drop(hold);
        upgrade.block().unwrap().unwrap();
        assert_eq!(api.session(), meanwhile);
    }
}

#[test]
fn a_sign_in_whose_session_is_gone_signs_in_again() {
    let asked = AtomicUsize::new(0);
    let server = Fake::start(move |path| match path {
        "/v1/play/quick" if asked.fetch_add(1, Ordering::SeqCst) == 0 => Answer::json(401, REFUSED),
        "/v1/play/quick" => Answer::json(429, r#"{"code":"no_capacity","message":"full"}"#),
        "/v1/auth/refresh" => Answer::json(401, REFUSED),
        _ => Answer::json(200, tokens("gina", i64::MAX)),
    });
    let folder = tempfile::tempdir().unwrap();
    let account = sign_in_at(&server.url, &mut Device::open(path(&folder)), "", "gina").unwrap();
    let answer = account.quick_play("play").block().expect("an answer");
    assert!(matches!(answer, Err(Trouble::Later { .. })), "{answer:?}");
    let twice = [
        "/v1/auth/guest",
        "/v1/play/quick",
        "/v1/auth/refresh",
        "/v1/auth/guest",
        "/v1/play/quick",
    ];
    assert_eq!(server.asked(), twice);
}
