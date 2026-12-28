use super::common::Proxy;
use super::matches::searching;
use super::*;
use space3d_net::Http;
use space3d_replication::services::{DeviceCredentials, PlayerServiceClient};
use std::sync::atomic::Ordering::SeqCst;

impl Player {
    /// [`Self::data`] of a copy that runs with `--name kim`, which is its profile: copies with one name have one
    /// account, as the tabs of a browser have.
    fn data_of_kim(&self, op: u32, url: &str, folder: &Path, id: u32, texts: &[&str]) {
        let mut words = Writer::default();
        for text in [url, "kim", "kim", folder.to_str().unwrap()] {
            words.text(text);
        }
        words.u32(id);
        for text in texts {
            words.text(text);
        }
        self.game().commands.push((op, words.0));
    }
}

/// How many accounts the server has.
fn accounts(db: &Db) -> i64 {
    let count = db.blocking().query_one("SELECT COUNT(*) FROM accounts", ());
    count.unwrap().unwrap()
}

/// How many secrets the device of `folder` keeps.
fn secrets(folder: &Path) -> i64 {
    let device = Db::open(folder.join("online.db"));
    let count = device.blocking().query_one("SELECT COUNT(*) FROM space3d_kv", ());
    count.unwrap().unwrap()
}

#[test]
fn a_deleted_account_leaves_the_room_and_the_device_forgets_it() {
    let db = Db::open_in_memory();
    let server = server(free_port(), db.clone());
    let (url, folder) = (&server.url, tempfile::tempdir().unwrap());
    let mut player = Player::new(protocol(false));
    player.sign_in(url, "", folder.path(), "play");
    let online = |g: &[&Game]| g[0].status == wire::NET_ONLINE;
    run_until(&mut [&mut player], "in a room", SOON, online);
    let first = player.game().player;
    player.data(wire::NET_SAVE, url, "", folder.path(), 1, &["settings", "loud"]);
    assert_eq!(player.answers(1), [done(1)]);
    assert_eq!((accounts(&db), secrets(folder.path())), (1, 1));

    // A save asked for while the account is being deleted would bring the data back: it fails.
    player.data(wire::NET_DELETE_ACCOUNT, url, "", folder.path(), 2, &[]);
    player.data(wire::NET_SAVE, url, "", folder.path(), 3, &["settings", "quiet"]);
    assert_eq!(player.answers(2), [failed(3, "the account is being deleted"), done(2)]);
    assert_eq!((accounts(&db), secrets(folder.path())), (0, 0));
    run_until(&mut [&mut player], "out of the room", SOON, |g| {
        !g[0].owns && g[0].status == wire::NET_OFFLINE
    });
    run_for(&mut [&mut player], Duration::from_millis(500));
    assert_eq!(accounts(&db), 0, "nothing signs in again by itself");
    assert_eq!(*player.client().state(), ConnectionState::Idle);

    // The next sign-in is a new account.
    player.sign_in(url, "", folder.path(), "play");
    run_until(&mut [&mut player], "in a room again", SOON, online);
    let second = player.game().player;
    assert!(second != first && second != 0, "{first} {second}");

    // Deleted and connected again in one tick: the old account goes first, and the room is a new account's.
    player.data(wire::NET_DELETE_ACCOUNT, url, "", folder.path(), 4, &[]);
    player.sign_in(url, "", folder.path(), "play");
    assert_eq!(player.answers(1), [done(4)]);
    run_until(&mut [&mut player], "in a room as another", SOON, |g| {
        g[0].status == wire::NET_ONLINE && g[0].player != second
    });
    assert_eq!((accounts(&db), secrets(folder.path())), (1, 1));
}

#[test]
fn a_deletion_that_does_not_reach_the_server_leaves_the_account() {
    let (port, db) = (free_port(), Db::open_in_memory());
    let first = server(port, db.clone());
    let (url, folder) = (first.url.clone(), tempfile::tempdir().unwrap());
    let mut player = Player::new(protocol(false));
    player.data(wire::NET_LOAD, &url, "", folder.path(), 1, &["settings"]);
    assert_eq!(player.answers(1), [done(1)]);
    drop(first);

    // Asked twice before there is an answer: both are told the same.
    player.data(wire::NET_DELETE_ACCOUNT, &url, "", folder.path(), 2, &[]);
    player.data(wire::NET_DELETE_ACCOUNT, &url, "", folder.path(), 3, &[]);
    let why = format!("cannot reach {url}");
    assert_eq!(player.answers(2), [failed(2, &why), failed(3, &why)]);
    assert_eq!((accounts(&db), secrets(folder.path())), (1, 1));

    let _second = server(port, db.clone());
    player.data(wire::NET_DELETE_ACCOUNT, &url, "", folder.path(), 4, &[]);
    let ws = "ws://127.0.0.1:1/play";
    player.data(wire::NET_DELETE_ACCOUNT, ws, "", folder.path(), 5, &[]);
    let needs = "deleting an account needs a server with accounts: connect with https://host";
    assert_eq!(player.answers(2), [done(4), failed(5, needs)]);
    assert_eq!((accounts(&db), secrets(folder.path())), (0, 0));
}

/// Two running copies with one account, as two browser tabs have: the one that did not delete it does not make it anew.
#[test]
fn another_running_copy_does_not_bring_a_deleted_account_back() {
    let db = Db::open_in_memory();
    let server = server(free_port(), db.clone());
    let (url, folder) = (&server.url, tempfile::tempdir().unwrap());
    let (mut one, mut two) = (Player::new(protocol(false)), Player::new(protocol(false)));
    one.data_of_kim(wire::NET_SAVE, url, folder.path(), 1, &["settings", "loud"]);
    assert_eq!(one.answers(1), [done(1)]);
    two.data_of_kim(wire::NET_LOAD, url, folder.path(), 2, &["settings"]);
    assert_eq!(two.answers(1), [value(2, "loud")]);
    assert_eq!((accounts(&db), secrets(folder.path())), (1, 1));

    one.data_of_kim(wire::NET_DELETE_ACCOUNT, url, folder.path(), 3, &[]);
    assert_eq!(one.answers(1), [done(3)]);
    // The other one saves by itself, as a game does: it does not sign in again, nor for a deletion of its own.
    two.data_of_kim(wire::NET_SAVE, url, folder.path(), 4, &["settings", "quiet"]);
    two.data_of_kim(wire::NET_DELETE_ACCOUNT, url, folder.path(), 5, &[]);
    let gone = "the account was deleted on this device";
    assert_eq!(two.answers(2), [failed(4, gone), failed(5, gone)]);
    assert_eq!((accounts(&db), secrets(folder.path())), (0, 0));

    // Connecting anew is a sign-in of its own, with a new account.
    two.sign_in(url, "kim", folder.path(), "play");
    run_until(&mut [&mut two], "in a room", SOON, |g| g[0].status == wire::NET_ONLINE);
    two.data_of_kim(wire::NET_LOAD, url, folder.path(), 6, &["settings"]);
    assert_eq!(two.answers(1), [done(6)]);
    assert_eq!((accounts(&db), secrets(folder.path())), (1, 1));
}

/// Two copies with one account, and the one that does not delete it saves while the deletion is under way: the server
/// gives its device no new account, which nothing could delete once the first copy has forgotten the secret.
#[test]
fn a_copy_that_saves_while_the_account_is_deleted_does_not_make_it_anew() {
    let db = Db::open_in_memory();
    let server = server(free_port(), db.clone());
    let proxy = Proxy::start(&server.url);
    let (url, folder) = (&proxy.url, tempfile::tempdir().unwrap());
    let (mut one, mut two) = (Player::new(protocol(false)), Player::new(protocol(false)));
    one.data_of_kim(wire::NET_SAVE, url, folder.path(), 1, &["settings", "loud"]);
    assert_eq!(one.answers(1), [done(1)]);
    two.data_of_kim(wire::NET_LOAD, url, folder.path(), 2, &["settings"]);
    assert_eq!(two.answers(1), [value(2, "loud")]);

    // The server has deleted the account, and the first copy does not know it yet: it keeps the secret.
    proxy.hold.store(true, SeqCst);
    one.data_of_kim(wire::NET_DELETE_ACCOUNT, url, folder.path(), 3, &[]);
    run_until(&mut [&mut one], "deleted at the server", SOON, |_| accounts(&db) == 0);
    two.data_of_kim(wire::NET_SAVE, url, folder.path(), 4, &["settings", "quiet"]);
    assert_eq!(two.answers(1), [failed(4, "the account of this device was deleted")]);
    assert_eq!((accounts(&db), secrets(folder.path())), (0, 1));

    proxy.hold.store(false, SeqCst);
    assert_eq!(one.answers(1), [done(3)]);
    assert_eq!((accounts(&db), secrets(folder.path())), (0, 0));
}

/// Deleted by somebody else (the operator, or a deletion whose answers were all lost) while the device keeps the
/// secret: a load says so, and the player's own deletion is done, with no account made to be deleted.
#[test]
fn a_device_whose_account_is_deleted_elsewhere_is_told_so_and_can_delete_it() {
    let db = Db::open_in_memory();
    let server = server(free_port(), db.clone());
    let (url, folder) = (&server.url, tempfile::tempdir().unwrap());
    let mut player = Player::new(protocol(false));
    player.data_of_kim(wire::NET_SAVE, url, folder.path(), 1, &["settings", "loud"]);
    assert_eq!(player.answers(1), [done(1)]);
    drop(player);
    delete_elsewhere(url, folder.path());
    assert_eq!((accounts(&db), secrets(folder.path())), (0, 1));

    // The next run.
    let mut player = Player::new(protocol(false));
    player.data_of_kim(wire::NET_LOAD, url, folder.path(), 2, &["settings"]);
    assert_eq!(player.answers(1), [failed(2, "the account of this device was deleted")]);
    player.data_of_kim(wire::NET_DELETE_ACCOUNT, url, folder.path(), 3, &[]);
    assert_eq!(player.answers(1), [done(3)]);
    assert_eq!((accounts(&db), secrets(folder.path())), (0, 0));
}

/// Delete the account whose secret the device of `folder` keeps, as another client of the server does: the device
/// hears nothing of it.
fn delete_elsewhere(url: &str, folder: &Path) {
    let device = Db::open(folder.join("online.db"));
    let secret = device
        .blocking()
        .query_one::<String>("SELECT value FROM space3d_kv", ());
    let secret: DeviceCredentials = serde_json::from_str(&secret.unwrap().unwrap()).unwrap();
    let client = PlayerServiceClient::new(&Http::new(), url);
    client.login_guest(&secret, None).block().unwrap().unwrap();
    client.delete_account(None).block().unwrap().unwrap();
}

/// A deletion asked for before the first sign-in makes no account to delete: at the wrong server, it would say "done".
#[test]
fn a_device_without_an_account_is_told_so() {
    let db = Db::open_in_memory();
    let server = server(free_port(), db.clone());
    let (url, folder) = (&server.url, tempfile::tempdir().unwrap());
    let mut player = Player::new(protocol(false));
    player.data(wire::NET_DELETE_ACCOUNT, url, "", folder.path(), 1, &[]);
    let none = format!("this device has no account at {url}: nothing was deleted");
    assert_eq!(player.answers(1), [failed(1, &none)]);
    assert_eq!((accounts(&db), secrets(folder.path())), (0, 0));
}

#[test]
fn a_deletion_during_a_search_ends_it() {
    let db = Db::open_in_memory();
    let wait = Duration::from_secs(60);
    let server = matching(free_port(), db.clone(), 2, 1, wait, Seats::default());
    let folder = tempfile::tempdir().unwrap();
    let mut player = Player::new(protocol(false));
    player.look_for(&server.url, "", folder.path(), "versus");
    run_until(&mut [&mut player], "searching", SOON, |g| searching(g[0]));
    player.data(wire::NET_DELETE_ACCOUNT, &server.url, "", folder.path(), 1, &[]);
    assert_eq!(player.answers(1), [done(1)]);
    run_until(&mut [&mut player], "not searching", SOON, |g| {
        !g[0].owns && g[0].status == wire::NET_OFFLINE
    });
    run_for(&mut [&mut player], Duration::from_millis(1500));
    assert_eq!((accounts(&db), secrets(folder.path())), (0, 0));
}
