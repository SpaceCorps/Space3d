use super::*;
use crate::client::ClientConfig;
use crate::transport::{ClientTransport, Connector, TransportError};
use std::sync::Arc;

struct NoConnect;

impl Connector for NoConnect {
    fn connect(&self, _url: &str) -> Result<Box<dyn ClientTransport>, TransportError> {
        Err(TransportError::Connect("offline".into()))
    }
}

fn handshaking(auth: HelloAuth, resuming: bool) -> (NetClient, Connection) {
    let mut net = NetClient::new(ClientConfig::default());
    let mut conn = Connection::new(Arc::new(NoConnect), "mem://gs".into(), auth, &net.config);
    conn.resuming = resuming;
    if resuming {
        conn.resume_token = Some(vec![1, 2, 3]);
    }
    net.state = ConnectionState::Handshaking;
    (net, conn)
}

fn busy() -> Reject {
    Reject {
        code: RejectCode::RoomFull,
        message: "room busy".into(),
        retry_after_ms: Some(1_000),
    }
}

/// Regression: a draining server's refusal (`ServerDraining`, with a retry delay) was
/// terminal even for reusable credentials, and a ticket client had no retry hint.
#[test]
fn server_draining_is_a_transient_refusal() {
    let now = Duration::from_secs(10);
    let draining = Reject {
        code: RejectCode::ServerDraining,
        message: "server draining".into(),
        retry_after_ms: Some(1_000),
    };
    let (mut net, mut conn) = handshaking(HelloAuth::Dev { name: "a".into() }, false);
    on_reject(&mut net, &mut conn, now, draining.clone());
    assert!(!matches!(net.state, ConnectionState::Failed(_)), "{:?}", net.state);
    assert!(conn.retry_at.is_some_and(|t| t >= now + Duration::from_secs(1)));
    // A spent ticket fails, but says when to ask the player service again.
    let (mut net, mut conn) = handshaking(HelloAuth::Ticket("t".into()), false);
    on_reject(&mut net, &mut conn, now, draining);
    let ConnectionState::Failed(reason) = &net.state else {
        panic!("{:?}", net.state)
    };
    assert_eq!(reason.retry_after(), Some(Duration::from_secs(1)));
    assert_eq!(
        FailReason::Rejected(Reject::new(RejectCode::BadTicket, "no")).retry_after(),
        None
    );
}

/// A resume refused as busy (with a retry delay) is retried, not treated as terminal.
#[test]
fn transient_reject_of_a_resume_retries_after_the_delay() {
    let now = Duration::from_secs(10);
    let (mut net, mut conn) = handshaking(HelloAuth::Ticket("t".into()), true);
    on_reject(&mut net, &mut conn, now, busy());
    assert!(
        matches!(
            net.state,
            ConnectionState::Connecting { .. } | ConnectionState::Reconnecting { .. }
        ),
        "{:?}",
        net.state
    );
    assert!(conn.retry_at.is_some_and(|t| t >= now + Duration::from_secs(1)));
    // Not transient: fails.
    let (mut net, mut conn) = handshaking(HelloAuth::Ticket("t".into()), true);
    on_reject(&mut net, &mut conn, now, Reject::new(RejectCode::BadTicket, "no"));
    assert!(matches!(net.state, ConnectionState::Failed(_)));
    // A single-use ticket (not a resume) cannot be presented again: fails.
    let (mut net, mut conn) = handshaking(HelloAuth::Ticket("t".into()), false);
    on_reject(&mut net, &mut conn, now, busy());
    assert!(matches!(net.state, ConnectionState::Failed(_)));
    // Dev credentials are reusable.
    let (mut net, mut conn) = handshaking(HelloAuth::Dev { name: "a".into() }, false);
    on_reject(&mut net, &mut conn, now, busy());
    assert!(!matches!(net.state, ConnectionState::Failed(_)));
}

/// A transient refusal of a resume is not retried when the retry would come after the
/// server's resume window (the slot is gone by then): the session fails, and the game asks
/// the player service where the room is.
#[test]
fn a_resume_is_not_retried_past_the_resume_window() {
    let now = Duration::from_secs(10);
    for (window_s, lost_ago, retried) in [
        (20, Duration::from_secs(1), true),
        (1, Duration::from_millis(500), false),
    ] {
        let (mut net, mut conn) = handshaking(HelloAuth::Ticket("t".into()), true);
        conn.welcome = Some(crate::client::connection::tests::welcome(window_s));
        conn.lost_at = Some(now - lost_ago);
        on_reject(&mut net, &mut conn, now, busy());
        assert_eq!(
            !matches!(net.state, ConnectionState::Failed(_)),
            retried,
            "{:?}",
            net.state
        );
    }
}

#[test]
fn kept_references_are_indexed_by_target_and_forgotten_with_their_holder() {
    let (h1, h2) = (NetId(1), NetId(2));
    let (t1, t2) = (NetId(10), NetId(11));
    let mut refs = PendingRefs::default();
    refs.bind(h1, 3, &[1, 2], &[t1]);
    refs.bind(h1, 4, &[9], &[t1, t2]);
    refs.bind(h2, 3, &[7], &[t2]);
    refs.park(h2, 5, &[8], &[t2]);
    assert_eq!(refs.stats(), ReferenceStats { parked: 1, bound: 3 });
    assert_eq!(refs.watching(t1).as_slice(), &[(h1, 3), (h1, 4)]);
    // Parked values are indexed like applied ones.
    assert_eq!(refs.watching(t2).as_slice(), &[(h1, 4), (h2, 3), (h2, 5)]);
    assert_eq!(refs.value(h1, 4).unwrap().0.as_slice(), &[9]);
    assert!(!refs.value(h1, 4).unwrap().1 && refs.value(h2, 5).unwrap().1);
    // A newer value replaces the kept one, including which targets it watches.
    refs.bind(h1, 4, &[6], &[t2]);
    assert_eq!(refs.watching(t1).as_slice(), &[(h1, 3)]);
    assert_eq!(refs.watching(t2).as_slice(), &[(h1, 4), (h2, 3), (h2, 5)]);
    // A value that names no entity is not kept, and drops what was kept.
    refs.bind(h1, 3, &[5], &[]);
    assert!(refs.watching(t1).is_empty() && refs.value(h1, 3).is_none());
    // A parked value is replaced by an applied one (and watches what that one resolved),
    // and the other way round.
    refs.bind(h2, 5, &[8], &[t1]);
    assert_eq!(refs.stats(), ReferenceStats { parked: 0, bound: 3 });
    assert_eq!(refs.watching(t1).as_slice(), &[(h2, 5)]);
    refs.park(h2, 5, &[8], &[t2]);
    assert_eq!(refs.stats(), ReferenceStats { parked: 1, bound: 2 });
    assert!(refs.watching(t1).is_empty());
    // A parked value that asked for nothing is not kept.
    refs.park(h2, 5, &[8], &[]);
    assert_eq!(refs.stats(), ReferenceStats { parked: 0, bound: 2 });
    refs.park(h2, 5, &[8], &[t2]);
    // A spawn record lists the components the entity has now.
    refs.bind(h2, 6, &[1], &[t1]);
    refs.retain_present(h2, 1 << 3);
    assert_eq!(refs.stats(), ReferenceStats { parked: 0, bound: 2 });
    assert_eq!(refs.watching(t2).as_slice(), &[(h1, 4), (h2, 3)]);
    // A despawned holder leaves nothing behind.
    refs.park(h1, 7, &[], &[t1, t2]);
    refs.forget_holder(h1);
    assert_eq!(refs.stats(), ReferenceStats { parked: 0, bound: 1 });
    assert_eq!(refs.watching(t2).as_slice(), &[(h2, 3)]);
    assert!(refs.watching(t1).is_empty());
    refs.clear();
    assert_eq!(refs.stats(), ReferenceStats::default());
    assert!(refs.watchers.is_empty() && refs.kept.is_empty());
}

#[test]
fn ack_window() {
    let mut a = None;
    record_seq(&mut a, 10);
    record_seq(&mut a, 12);
    let f = a.unwrap();
    assert_eq!(f.ack, 12);
    assert!(f.acks(12) && f.acks(10) && !f.acks(11));
    record_seq(&mut a, 11);
    assert!(a.unwrap().acks(11));
    record_seq(&mut a, 60);
    assert_eq!(a.unwrap().bits, 0);
    // Wrap-around.
    let mut b = Some(AckField { ack: u16::MAX, bits: 0 });
    record_seq(&mut b, 1);
    assert!(b.unwrap().acks(u16::MAX) && b.unwrap().acks(1));
}
