use super::*;
use std::time::Duration;

fn q(name: &str, teams: u16, team_size: u16) -> QueueConfig {
    QueueConfig {
        name: name.into(),
        mode: name.into(),
        teams,
        team_size,
        min_players: 2,
        max_wait: Duration::from_secs(60),
        rating_window: 100.0,
        rating_window_growth: 10.0,
        region_ping_ms: 80,
        region_ping_max_ms: 150,
        backfill: false,
        params: Default::default(),
    }
}

fn e(id: u64, rating: f64, at: i64, pings: &[(&str, u32)]) -> QueueEntry {
    QueueEntry {
        build: Default::default(),
        ticket: TicketId(format!("t{id}")),
        player: PlayerId(id),
        display_name: format!("p{id}"),
        rating,
        region_pings: pings.iter().map(|(r, p)| ((*r).to_owned(), *p)).collect(),
        enqueued_ms: at,
    }
}

fn assignment() -> Assignment {
    Assignment {
        server_url: "ws://gs".into(),
        server_id: "gs-1".into(),
        room_id: space3d_replication::RoomId(1),
        join_ticket: "t".into(),
        expires_ms: 61_000,
    }
}

/// Players of different builds are never matched together.
#[test]
fn matches_only_within_one_build() {
    let cfg = QueueConfig {
        name: "duel".into(),
        mode: "duel".into(),
        ..Default::default()
    };
    let mut m = Matchmaker::new(&[cfg]);
    let mut a = e(1, 1500.0, 0, &[]);
    a.build = crate::Build::new("arena", 1);
    let mut b = e(2, 1500.0, 0, &[]);
    b.build = crate::Build::new("arena", 2);
    m.enqueue("duel", a).unwrap();
    m.enqueue("duel", b).unwrap();
    assert!(m.tick(1_000).is_empty(), "different schemas");
    let mut c = e(3, 1500.0, 0, &[]);
    c.build = crate::Build::new("arena", 2);
    m.enqueue("duel", c).unwrap();
    let formed = m.tick(2_000);
    assert_eq!(formed.len(), 1);
    let ids: Vec<u64> = formed[0].players().map(|(_, e)| e.player.0).collect();
    assert!(ids.contains(&2) && ids.contains(&3), "{ids:?}");
}

#[test]
fn forms_duel_within_rating_window() {
    let mut m = Matchmaker::new(&[q("duel", 2, 1)]);
    m.enqueue("duel", e(1, 1500.0, 0, &[])).unwrap();
    m.enqueue("duel", e(2, 1900.0, 10, &[])).unwrap();
    assert!(m.tick(1_000).is_empty(), "400 apart: outside the window");
    m.enqueue("duel", e(3, 1550.0, 20, &[])).unwrap();
    let formed = m.tick(1_000);
    assert_eq!(formed.len(), 1);
    let ids: Vec<u64> = formed[0].players().map(|(_, e)| e.player.0).collect();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&1) && ids.contains(&3));
    assert_eq!(m.state(&TicketId("t1".into()), 1_000), Some(TicketState::Matched(None)));
    assert!(matches!(
        m.state(&TicketId("t2".into()), 1_000),
        Some(TicketState::Searching { waited_ms: 990 })
    ));
    // The window grows 10/s: after 31 s player 2 (400 away) matches a newcomer at 1900.
    m.enqueue("duel", e(4, 1900.0, 30_000, &[])).unwrap();
    assert_eq!(m.tick(31_000).len(), 1);
}

#[test]
fn duplicate_unknown_cancel() {
    let mut m = Matchmaker::new(&[q("duel", 2, 1)]);
    assert_eq!(
        m.enqueue("nope", e(1, 1500.0, 0, &[])),
        Err(MatchmakingError::UnknownQueue("nope".into()))
    );
    m.enqueue("duel", e(1, 1500.0, 0, &[])).unwrap();
    let mut again = e(1, 1500.0, 0, &[]);
    again.ticket = TicketId("other".into());
    assert_eq!(m.enqueue("duel", again), Err(MatchmakingError::AlreadyQueued));
    assert!(m.cancel(&TicketId("t1".into())));
    assert!(!m.cancel(&TicketId("t1".into())));
    assert_eq!(m.state(&TicketId("t1".into()), 5), Some(TicketState::Cancelled));
    assert!(m.searching("duel").is_empty());
}

#[test]
fn regions_must_overlap_and_widen_after_30s() {
    let mut m = Matchmaker::new(&[q("duel", 2, 1)]);
    m.enqueue("duel", e(1, 1500.0, 0, &[("eu", 30), ("us", 120)])).unwrap();
    m.enqueue("duel", e(2, 1500.0, 0, &[("us", 20)])).unwrap();
    assert!(m.tick(1_000).is_empty(), "eu vs us under 80 ms");
    let formed = m.tick(31_000);
    assert_eq!(
        formed.len(),
        1,
        "after 30 s the 150 ms threshold allows us for player 1"
    );
    assert_eq!(formed[0].region, "us");
}

#[test]
fn max_wait_starts_short_or_expires() {
    let mut cfg = q("squad", 2, 2);
    cfg.min_players = 3;
    let mut m = Matchmaker::new(&[cfg]);
    m.enqueue("squad", e(1, 1000.0, 0, &[])).unwrap();
    m.enqueue("squad", e(2, 2000.0, 0, &[])).unwrap();
    m.enqueue("squad", e(3, 3000.0, 0, &[])).unwrap();
    assert!(m.tick(59_000).is_empty());
    let formed = m.tick(60_000);
    assert_eq!(formed.len(), 1, "short match with 3 ≥ min_players, any rating");
    assert_eq!(formed[0].players().count(), 3);
    assert_eq!(formed[0].teams.len(), 2);
    m.enqueue("squad", e(4, 1000.0, 60_000, &[])).unwrap();
    assert!(m.tick(120_000).is_empty());
    assert_eq!(m.state(&TicketId("t4".into()), 120_000), Some(TicketState::Expired));
    // Finished tickets are pruned after two minutes.
    m.tick(250_000);
    assert_eq!(m.state(&TicketId("t4".into()), 250_000), None);
}

#[test]
fn teams_are_balanced_and_requeue_goes_first() {
    let mut m = Matchmaker::new(&[q("2v2", 2, 2)]);
    for (id, r) in [(1, 1600.0), (2, 1500.0), (3, 1550.0), (4, 1450.0)] {
        m.enqueue("2v2", e(id, r, id as i64, &[])).unwrap();
    }
    let formed = m.tick(100);
    assert_eq!(formed.len(), 1);
    let sum = |t: &Vec<QueueEntry>| t.iter().map(|e| e.rating).sum::<f64>();
    assert_eq!(sum(&formed[0].teams[0]), 1600.0 + 1450.0);
    assert_eq!(sum(&formed[0].teams[1]), 1550.0 + 1500.0);
    m.enqueue("2v2", e(9, 1500.0, 50, &[])).unwrap();
    m.requeue(formed[0].clone(), 100);
    let order: Vec<u64> = m.searching("2v2").iter().map(|e| e.player.0).collect();
    assert_eq!(order.len(), 5);
    assert_eq!(*order.last().unwrap(), 9, "requeued players go back to the front");
    let formed = m.tick(200);
    assert_eq!(formed.len(), 1);
    m.resolve(&TicketId("t1".into()), assignment());
    assert!(matches!(
        m.state(&TicketId("t1".into()), 200),
        Some(TicketState::Matched(Some(_)))
    ));
}

#[test]
fn backfill_assign_direct() {
    let mut m = Matchmaker::new(&[q("zone", 1, 16)]);
    m.enqueue("zone", e(1, 1500.0, 0, &[])).unwrap();
    assert!(m.assign_direct(&TicketId("t1".into()), assignment(), 10));
    assert!(m.searching("zone").is_empty());
    assert!(!m.assign_direct(&TicketId("t1".into()), assignment(), 10));
    assert_eq!(m.queue_sizes()[&("zone".to_owned(), "any".to_owned())], 0);
}
