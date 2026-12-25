//! Who the player is: addresses, names, this device's secrets and profiles, and the guest account at a real server.
#![cfg(not(target_arch = "wasm32"))]

mod common;

use common::{Answer, Fake, Server, free_port};
use space3d_core::App;
use space3d_db::Db;
use space3d_dotnet_online::{Account, Address, Device, Trouble, clean_name, sign_in};
use space3d_replication::services::{DeviceCredentials, OnlineError};
use space3d_server::game::{GameDefinition, RoomSpec};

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

/// What a server answers a sign-in with: an account of this name, whose tokens end at `expires` (unix ms).
fn tokens(name: &str, expires: i64) -> String {
    format!(
        r#"{{"access_token":"a","access_expires_ms":{expires},"refresh_token":"r","refresh_expires_ms":{expires},"profile":{{"player_id":"0000000000000001","display_name":"{name}","kind":"guest","rating":1000.0,"created_ms":0}}}}"#
    )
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
