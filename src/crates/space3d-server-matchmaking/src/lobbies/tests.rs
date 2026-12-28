use super::*;

fn assignment(p: u64) -> Assignment {
    Assignment {
        server_url: "ws://gs/play".into(),
        server_id: "gs-1".into(),
        room_id: space3d_replication::RoomId(9),
        join_ticket: format!("ticket-{p}"),
        expires_ms: 60_000,
    }
}

#[test]
fn lobby_lifecycle() {
    let mut l = Lobbies::default();
    let (host, guest, other) = (PlayerId(1), PlayerId(2), PlayerId(3));
    let s = l.create(host, "host", "duel", 2, "ABC234".into(), 0);
    assert_eq!(s.code, "ABC234");
    assert_eq!(l.join("abc234", guest, "guest", 1).unwrap().members.len(), 2);
    assert_eq!(l.join("ABC234", other, "o", 1).unwrap_err(), "lobby full");
    assert!(l.join("ZZZZZZ", other, "o", 1).is_err());
    l.ready(&s.lobby_id, guest, true, 2).unwrap();
    assert_eq!(l.start(&s.lobby_id, guest, 3).unwrap_err(), "only the host can start");
    let (v1, _) = l.view(&s.lobby_id, guest).unwrap();
    l.start(&s.lobby_id, host, 3).unwrap();
    let (v2, st) = l.view(&s.lobby_id, guest).unwrap();
    assert!(v2 > v1, "version changes on every mutation");
    assert_eq!(st.phase, LobbyPhase::Starting);
    assert!(l.view(&s.lobby_id, other).is_none(), "non-members see nothing");
    assert_eq!(l.starting().len(), 1);
    l.fail_start(&s.lobby_id, 4);
    l.start(&s.lobby_id, host, 5).unwrap();
    let mut a = BTreeMap::new();
    a.insert(host, assignment(1));
    a.insert(guest, assignment(2));
    l.set_assignments(&s.lobby_id, a, 6);
    let (_, st) = l.view(&s.lobby_id, guest).unwrap();
    assert_eq!(st.phase, LobbyPhase::InGame);
    assert_eq!(st.assignment.unwrap().join_ticket, "ticket-2", "own ticket only");
    l.prune(6 + IN_GAME_TTL_MS + 1);
    assert!(l.is_empty());
}

#[test]
fn host_leaving_closes_and_codes_are_unique() {
    let mut l = Lobbies::default();
    let a = l.create(PlayerId(1), "a", "m", 4, "AAAAAA".into(), 0);
    let b = l.create(PlayerId(2), "b", "m", 4, "AAAAAA".into(), 0);
    assert_ne!(a.code, b.code);
    l.join(&a.code, PlayerId(3), "c", 1).unwrap();
    l.leave(&a.lobby_id, PlayerId(3), 2).unwrap();
    assert_eq!(l.view(&a.lobby_id, PlayerId(1)).unwrap().1.members.len(), 1);
    l.leave(&a.lobby_id, PlayerId(1), 3).unwrap();
    assert_eq!(l.view(&a.lobby_id, PlayerId(1)).unwrap().1.phase, LobbyPhase::Closed);
    assert!(l.join(&a.code, PlayerId(4), "d", 4).is_err());
    assert_eq!(random_code().len(), 6);
}

/// Regression: one guest could hold unbounded lobbies for 6 h, and create / join scanned
/// every lobby under the lock.
#[test]
fn one_open_lobby_per_host_idle_expiry_and_indexed_codes() {
    let mut l = Lobbies::default();
    let host = PlayerId(1);
    let mut last = None;
    for i in 0..300 {
        last = Some(l.create(host, "h", "m", 4, random_code(), i));
    }
    let last = last.unwrap();
    assert_eq!(l.hosted_by(host), 1);
    let open = l.lobbies.values().filter(|x| x.state.phase == LobbyPhase::Open).count();
    assert_eq!(open, 1, "creating a lobby closes the host's previous one");
    assert_eq!(l.codes.len(), 1, "only open lobbies hold a code");
    // Closed ones are forgotten after a minute.
    l.prune(400 + 60_000);
    assert_eq!(l.len(), 1);
    // Codes are indexed: a join resolves through the index.
    assert_eq!(l.join(&last.code, PlayerId(2), "g", 400).unwrap().members.len(), 2);
    // Idle open lobbies close (and free their code) after IDLE_OPEN_TTL_MS.
    l.prune(400 + IDLE_OPEN_TTL_MS);
    assert!(l.join(&last.code, PlayerId(3), "x", 400 + IDLE_OPEN_TTL_MS).is_err());
    assert_eq!(l.hosted_by(host), 0);
    assert!(l.codes.is_empty());
    // Many hosts: create + join stay fast (indexed, no scans).
    let started = std::time::Instant::now();
    let mut codes = Vec::new();
    for i in 0..30_000u64 {
        codes.push(l.create(PlayerId(10 + i), "h", "m", 4, random_code(), 0).code);
    }
    for (i, code) in codes.iter().enumerate().step_by(97) {
        l.join(code, PlayerId(1_000_000 + i as u64), "j", 1).unwrap();
    }
    // Slower machines relax the gate, as the other performance budgets do (CI sets 4).
    let scale: f64 = std::env::var("SPACE3D_PERF_BUDGET_SCALE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1.0);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5).mul_f64(scale),
        "{:?}",
        started.elapsed()
    );
}
