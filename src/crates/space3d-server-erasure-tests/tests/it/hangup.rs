//! A player who hangs up while the database deletes their account: what follows the deletion happens all the same.

use crate::harness::Ps;
use space3d_db::Db;
use space3d_net::Method;
use space3d_replication::services::DeviceCredentials;
use space3d_server::gs::fleet::FleetDown;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[test]
fn hanging_up_during_a_deletion_does_not_leave_it_half_done() {
    let db = Db::open_in_memory();
    let ps = Ps::start(&db);
    let tokens = ps.guest(&DeviceCredentials::generate(), "alice").session().unwrap();
    let alice = tokens.profile.player_id;

    // The database is busy, so the deletion waits its turn.
    let (release, held) = mpsc::channel::<()>();
    let busy = db.with_connection(move |_| {
        let _ = held.recv();
        Ok(())
    });
    let waiting = db.queue_depth();
    let address = ps.url.strip_prefix("http://").unwrap();
    let mut connection = TcpStream::connect(address).unwrap();
    connection.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    write!(
        connection,
        "DELETE /v1/me HTTP/1.1\r\nhost: {address}\r\nauthorization: Bearer {}\r\n\r\n",
        tokens.access_token
    )
    .unwrap();
    until("the deletion is asked of the database", || db.queue_depth() > waiting);

    // The player hangs up, and the server drops the request: it closes without an answer.
    connection.shutdown(Shutdown::Write).unwrap();
    let mut answer = Vec::new();
    connection.read_to_end(&mut answer).unwrap();
    assert!(answer.is_empty(), "{}", String::from_utf8_lossy(&answer));
    release.send(()).unwrap();
    busy.block().expect("task").expect("the database");

    let service = ps.service();
    until("the player is put out of the rooms", || {
        let told = service.fleet_out.lock();
        told.iter()
            .any(|(_, message)| matches!(message, FleetDown::Kick { player, .. } if *player == alice))
    });
    assert!(service.is_deleted(alice));
    let read = ps.public(Method::GET, "/v1/me/data/settings", Some(&tokens.access_token));
    assert_eq!(read.0, 401, "{}", read.1);
}

/// Wait until `done`, or fail the test.
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < end, "gave up waiting until {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}
