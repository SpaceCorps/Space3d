use super::*;
use crate::server::ServerNetConfig;

#[test]
fn datagram_acks_advance_from_the_acked_baseline() {
    let mut ce = ClientEntity::default();
    // Written against the ack (0): an ack advances directly, in any order.
    ce.on_record_acked(Tick(0), Tick(12));
    assert_eq!(ce.ack_tick, Tick(12));
    ce.on_record_acked(Tick(0), Tick(10));
    assert_eq!(ce.ack_tick, Tick(12), "older acks are ignored");
    ce.on_record_acked(Tick(12), Tick(20));
    assert_eq!(ce.ack_tick, Tick(20));
}

#[test]
fn presence_covers_every_record_newer_than_the_ack() {
    let (a, b, c) = (0b001u64, 0b010u64, 0b100u64);
    let mut ce = ClientEntity {
        spawned: true,
        known_present: a | b,
        known_tick: Tick(10),
        ..Default::default()
    };
    // b removed and c inserted at 12, c removed again at 14: both still in flight.
    ce.on_record_sent(Tick(12), a | c);
    ce.on_record_sent(Tick(14), a);
    assert_eq!(ce.maybe_present(), a | b | c, "removals cover all of them");
    assert_eq!(ce.surely_present(), a, "inserts are written until acked");
    // An older record's ack changes nothing; the newest one's settles it.
    ce.on_presence_acked(Tick(8), a | b | c);
    assert_eq!(ce.maybe_present(), a | b | c);
    ce.on_presence_acked(Tick(12), a | c);
    assert_eq!((ce.maybe_present(), ce.surely_present()), (a | c, a));
    ce.on_presence_acked(Tick(14), a);
    assert_eq!((ce.maybe_present(), ce.surely_present()), (a, a));
    assert!(ce.in_flight.is_empty());
    // Equal presence extends a run; beyond the cap the oldest runs merge conservatively.
    for t in 0..20u32 {
        ce.on_record_sent(Tick(20 + t), if t % 2 == 0 { a } else { b });
    }
    assert_eq!(ce.in_flight.len(), PRESENCE_RUNS);
    assert_eq!(ce.maybe_present(), a | b);
    assert_eq!(ce.surely_present(), 0);
    ce.on_presence_acked(Tick(39), b);
    assert!(ce.in_flight.is_empty());
    assert_eq!((ce.maybe_present(), ce.surely_present()), (b, b));
}

#[test]
fn datagram_loss_forces_a_resend_since_the_ack() {
    use crate::server::{PlayerIdentity, ServerNetConfig};
    let config = ServerNetConfig::default();
    let mut slot = Slot::new(
        NetClientId(0),
        PlayerIdentity::dev("a"),
        Tick(0),
        &config,
        Duration::ZERO,
    );
    let id = NetId(1);
    slot.view.entities.insert(
        id,
        ClientEntity {
            spawned: true,
            ack_tick: Tick(4),
            last_sent_tick: Tick(12),
            ..Default::default()
        },
    );
    for (seq, tick) in [(1u16, 10u32), (2, 12)] {
        slot.view.sent.push(SentRecord {
            seq,
            tick: Tick(tick),
            entities: vec![id],
            present: vec![1],
            spawns: vec![false],
            baselines: vec![Tick(4)],
            scopes: vec![0],
            sent_at: Duration::ZERO,
            ..Default::default()
        });
    }
    // Both presumed lost: everything since the ack becomes due again; the records stay
    // (marked) so a late ack still counts.
    detect_losses(&mut slot, Duration::from_secs(5));
    assert!(slot.view.sent.iter().all(|r| r.lost));
    assert_eq!(slot.view.entities[&id].last_sent_tick, Tick(4));
}
