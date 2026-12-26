use super::*;
use crate::security::bans::{Ban, BanTarget};
use crate::security::token::{Secret, sign};
use crate::test_util::FakeLinkTx;
use space3d_replication::PlayerId;
use space3d_replication::protocol::handshake::{ClientCaps, Hello};
use space3d_replication::protocol::{MAGIC, PROTOCOL_VERSION, encode_handshake};
use std::collections::BTreeMap;

const S: fn(u64) -> Duration = Duration::from_secs;

fn keys() -> Arc<KeyRing> {
    let mut k = BTreeMap::new();
    k.insert("k1".to_owned(), Secret::new(vec![9; 32]).unwrap());
    Arc::new(KeyRing::new("k1", k).unwrap())
}

fn gate() -> Gatekeeper {
    let config = GatekeeperConfig {
        server_id: "gs-1".into(),
        game_id: "arena".into(),
        max_connections_per_ip: 2,
        handshakes_per_ip_per_min: 10,
        ..Default::default()
    };
    Gatekeeper::new(config, keys(), BanList::default())
}

fn spec(room: u64) -> RoomSpec {
    RoomSpec {
        room_id: RoomId(room),
        mode: "duel".into(),
        max_players: 2,
        ..Default::default()
    }
}

fn ticket(player: u64, server: &str, room: u64, jti: u8, exp_ms: i64) -> String {
    sign(
        &keys(),
        &JoinClaims {
            player: PlayerId(player),
            display_name: format!("p{player}"),
            team: Some(0),
            server_id: server.into(),
            room: RoomId(room),
            spec: spec(room),
            jti: [jti; 16],
            iat_ms: 0,
            exp_ms,
            extra: serde_json::json!({"rating": 1500}),
        },
    )
}

fn hello(auth: HelloAuth) -> Vec<u8> {
    encode_handshake(
        PacketKind::Hello,
        &Hello {
            magic: MAGIC,
            protocol: PROTOCOL_VERSION,
            game_id: "arena".into(),
            game_version: "1".into(),
            schema_hash: 1,
            auth,
            caps: ClientCaps::default(),
            client_time_us: 0,
        },
    )
}

fn open(g: &mut Gatekeeper, link: u64, ip: &str, now: Duration) -> (Arc<FakeLinkTx>, GateOutcome) {
    let tx = Arc::new(FakeLinkTx::default());
    let out = g.handle(
        LinkEvent::Opened {
            link: LinkId(link),
            peer: PeerInfo {
                addr: Some(format!("{ip}:5000").parse().unwrap()),
                client_ip: Some(ip.parse().unwrap()),
                transport: "test",
                ..Default::default()
            },
            tx: tx.clone(),
        },
        now,
        0,
    );
    (tx, out)
}

fn packet(g: &mut Gatekeeper, link: u64, data: Vec<u8>, now: Duration, now_ms: i64) -> GateOutcome {
    g.handle(
        LinkEvent::Packet {
            link: LinkId(link),
            lane: space3d_replication::transport::Lane::Reliable,
            data,
        },
        now,
        now_ms,
    )
}

fn refused(out: &GateOutcome) -> Option<RejectCode> {
    match out {
        GateOutcome::Refuse { code, .. } => Some(*code),
        _ => None,
    }
}

#[test]
fn valid_ticket_admits_and_forwards() {
    let mut g = gate();
    let (_, out) = open(&mut g, 1, "198.51.100.1", S(0));
    assert!(matches!(out, GateOutcome::None));
    let out = packet(
        &mut g,
        1,
        hello(HelloAuth::Ticket(ticket(7, "gs-1", 5, 1, 60_000))),
        S(1),
        1_000,
    );
    match out {
        GateOutcome::Admit {
            room,
            spec: Some(s),
            inbound: RoomInbound::Join(j),
        } => {
            assert_eq!(room, RoomId(5));
            assert_eq!(s.mode, "duel");
            let id = j.identity.unwrap();
            assert_eq!(id.player, PlayerId(7));
            assert_eq!(id.extra["rating"], 1500);
        }
        other => panic!("expected admit, got {other:?}"),
    }
    assert!(matches!(
        packet(&mut g, 1, vec![4, 0], S(1), 1_000),
        GateOutcome::Forward {
            room: RoomId(5),
            inbound: RoomInbound::Packet { .. }
        }
    ));
    assert!(matches!(
        g.handle(
            LinkEvent::Closed {
                link: LinkId(1),
                reason: "bye".into()
            },
            S(2),
            2_000
        ),
        GateOutcome::Forward {
            inbound: RoomInbound::Closed { .. },
            ..
        }
    ));
    assert_eq!(g.routed_len(), 0);
}

#[test]
fn ticket_rejections() {
    let mut g = gate();
    let mut link = 0;
    let mut attempt = |g: &mut Gatekeeper, t: String, now_ms: i64| {
        link += 1;
        let ip = format!("198.51.100.{link}");
        open(g, link, &ip, S(0));
        refused(&packet(g, link, hello(HelloAuth::Ticket(t)), S(0), now_ms))
    };
    assert_eq!(
        attempt(&mut g, ticket(1, "gs-2", 5, 1, 60_000), 0),
        Some(RejectCode::WrongServer)
    );
    assert_eq!(
        attempt(&mut g, ticket(1, "gs-1", 5, 2, 60_000), 70_000),
        Some(RejectCode::TicketExpired)
    );
    assert_eq!(
        attempt(&mut g, "s3.join.k1.xx.yy".into(), 0),
        Some(RejectCode::BadTicket)
    );
    assert_eq!(
        attempt(&mut g, ticket(1, "gs-1", 5, 3, 60_000), 0),
        None,
        "first use ok"
    );
    assert_eq!(
        attempt(&mut g, ticket(1, "gs-1", 5, 3, 60_000), 0),
        Some(RejectCode::TicketReused)
    );
    g.bans.upsert(Ban {
        id: 1,
        target: BanTarget::Player(PlayerId(66)),
        until_ms: None,
        reason: "cheater".into(),
    });
    assert_eq!(
        attempt(&mut g, ticket(66, "gs-1", 5, 4, 60_000), 0),
        Some(RejectCode::Banned)
    );
    // Draining: tickets are still verified and routed (a rejoin into a room that still
    // runs here must work); the room directory refuses to *create* rooms while draining.
    g.set_draining(true);
    assert_eq!(
        attempt(&mut g, ticket(2, "gs-1", 5, 5, 60_000), 0),
        None,
        "routed; creation is refused by RoomManager"
    );
    assert_eq!(
        attempt(&mut g, ticket(3, "gs-2", 5, 6, 60_000), 0),
        Some(RejectCode::WrongServer),
        "still verified while draining"
    );
}

#[test]
fn structure_version_game_and_dev_checks() {
    let mut g = gate();
    open(&mut g, 1, "198.51.100.1", S(0));
    assert_eq!(
        refused(&packet(&mut g, 1, vec![4, 0, 0], S(0), 0)),
        Some(RejectCode::Malformed)
    );
    open(&mut g, 2, "198.51.100.2", S(0));
    let mut bad = hello(HelloAuth::Dev { name: "x".into() });
    bad.truncate(3);
    assert!(refused(&packet(&mut g, 2, bad, S(0), 0)).is_some());
    open(&mut g, 3, "198.51.100.3", S(0));
    assert_eq!(
        refused(&packet(&mut g, 3, hello(HelloAuth::Dev { name: "x".into() }), S(0), 0)),
        Some(RejectCode::DevAuthDisabled)
    );
    open(&mut g, 4, "198.51.100.4", S(0));
    let wrong_game = encode_handshake(
        PacketKind::Hello,
        &Hello {
            magic: MAGIC,
            protocol: PROTOCOL_VERSION,
            game_id: "other".into(),
            game_version: "1".into(),
            schema_hash: 1,
            auth: HelloAuth::Ticket(ticket(1, "gs-1", 5, 9, 60_000)),
            caps: ClientCaps::default(),
            client_time_us: 0,
        },
    );
    assert_eq!(
        refused(&packet(&mut g, 4, wrong_game, S(0), 0)),
        Some(RejectCode::WrongGame)
    );
    open(&mut g, 5, "198.51.100.5", S(0));
    let old = encode_handshake(
        PacketKind::Hello,
        &Hello {
            magic: MAGIC,
            protocol: PROTOCOL_VERSION + 1,
            game_id: "arena".into(),
            game_version: "1".into(),
            schema_hash: 1,
            auth: HelloAuth::Ticket(ticket(1, "gs-1", 5, 10, 60_000)),
            caps: ClientCaps::default(),
            client_time_us: 0,
        },
    );
    assert_eq!(
        refused(&packet(&mut g, 5, old, S(0), 0)),
        Some(RejectCode::VersionMismatch)
    );
}

#[test]
fn resume_routes_by_token_room() {
    use space3d_replication::NetClientId;
    use space3d_replication::protocol::handshake::ResumeToken;
    let mut g = gate();
    g.set_draining(true);
    open(&mut g, 1, "198.51.100.1", S(0));
    let token = ResumeToken {
        room: RoomId(77),
        client: NetClientId(3),
        epoch: 2,
        secret: [1; 16],
    }
    .encode();
    match packet(&mut g, 1, hello(HelloAuth::Resume(token)), S(0), 0) {
        GateOutcome::Admit {
            room,
            spec: None,
            inbound: RoomInbound::Join(j),
        } => {
            assert_eq!(room, RoomId(77));
            assert!(j.identity.is_none(), "the room verifies resumes");
        }
        other => panic!("resume must pass while draining: {other:?}"),
    }
    // A token of the wrong size fails `Hello` validation (the fixed 30-byte encoding).
    open(&mut g, 2, "198.51.100.2", S(0));
    assert_eq!(
        refused(&packet(&mut g, 2, hello(HelloAuth::Resume(vec![1, 2, 3])), S(0), 0)),
        Some(RejectCode::Malformed)
    );
}

#[test]
fn per_ip_limits_timeouts_and_strike_lockout() {
    let mut g = gate();
    let ip = "203.0.113.7";
    assert!(matches!(open(&mut g, 1, ip, S(0)).1, GateOutcome::None));
    assert!(matches!(open(&mut g, 2, ip, S(0)).1, GateOutcome::None));
    assert_eq!(
        refused(&open(&mut g, 3, ip, S(0)).1),
        Some(RejectCode::RateLimited),
        "3rd concurrent"
    );
    // Handshake timeout closes pending links and strikes the IP.
    let (tx, _) = open(&mut g, 4, "203.0.113.8", S(0));
    assert_eq!(g.sweep(S(4)), 0);
    assert_eq!(g.sweep(S(6)), 3);
    assert!(tx.closed().is_some());
    for l in [1, 2, 4] {
        g.handle(
            LinkEvent::Closed {
                link: LinkId(l),
                reason: "timeout".into(),
            },
            S(6),
            0,
        );
    }
    // Five violations → the IP is locked out for the rest of the minute.
    for i in 0..5 {
        open(&mut g, 100 + i, "203.0.113.9", S(10));
        assert!(refused(&packet(&mut g, 100 + i, vec![0xff], S(10), 0)).is_some());
        g.handle(
            LinkEvent::Closed {
                link: LinkId(100 + i),
                reason: String::new(),
            },
            S(10),
            0,
        );
    }
    assert_eq!(
        refused(&open(&mut g, 200, "203.0.113.9", S(11)).1),
        Some(RejectCode::RateLimited)
    );
    assert!(matches!(open(&mut g, 201, "203.0.113.9", S(75)).1, GateOutcome::None));
}

fn admit_dev(g: &mut Gatekeeper, link: u64, ip: &str) -> Arc<FakeLinkTx> {
    let (tx, _) = open(g, link, ip, S(0));
    let out = packet(
        g,
        link,
        hello(HelloAuth::Dev {
            name: format!("p{link}"),
        }),
        S(0),
        0,
    );
    assert!(matches!(out, GateOutcome::Admit { .. }), "{out:?}");
    tx
}

fn disconnect_code(tx: &FakeLinkTx) -> Option<DisconnectCode> {
    tx.sent().iter().find_map(
        |(_, p)| match space3d_replication::protocol::decode_packet(p, &Default::default()) {
            Ok(space3d_replication::protocol::Packet::Disconnect(d)) => Some(d.code),
            _ => None,
        },
    )
}

/// An IP/CIDR ban added later also ends links already open from the banned range.
#[test]
fn ip_bans_close_connected_links() {
    let mut g = gate();
    g.config.allow_dev_auth = true;
    let a = admit_dev(&mut g, 1, "192.0.2.4");
    let b = admit_dev(&mut g, 2, "198.51.100.9");
    let (pending, _) = open(&mut g, 3, "192.0.2.77", S(0));
    assert_eq!(g.enforce_ip_bans(0), 0, "no bans");
    g.bans.upsert(Ban {
        id: 9,
        target: BanTarget::Ip(Cidr::parse("192.0.2.0/24").unwrap()),
        until_ms: None,
        reason: "abuse".into(),
    });
    assert_eq!(g.enforce_ip_bans(1_000), 2, "the admitted and the pending link");
    assert_eq!(disconnect_code(&a), Some(DisconnectCode::Banned));
    assert!(a.closed().is_some() && pending.closed().is_some());
    assert!(b.closed().is_none(), "other ranges untouched");
    assert_eq!(g.enforce_ip_bans(2_000), 0, "only on ban changes");
}

/// One admitted link cannot push more than its budget into the shared room inbox: excess
/// is dropped at the gateway and a sustained flood closes the link (with an IP strike).
#[test]
fn per_link_budget_drops_then_cuts_a_flood() {
    let mut g = gate();
    g.config.allow_dev_auth = true;
    g.config.link_packets_per_sec = 120;
    let tx = admit_dev(&mut g, 1, "203.0.113.5");
    let mut forwarded = 0;
    let mut t = Duration::ZERO;
    // 5 s at 600 packets/s (5× the budget).
    for _ in 0..300 {
        t += Duration::from_millis(16);
        for _ in 0..10 {
            if matches!(packet(&mut g, 1, vec![4, 0], t, 0), GateOutcome::Forward { .. }) {
                forwarded += 1;
            }
        }
        if tx.closed().is_some() {
            break;
        }
    }
    assert!(tx.closed().is_some(), "sustained flood cut");
    assert_eq!(disconnect_code(&tx), Some(DisconnectCode::RateLimited));
    assert!(g.dropped_packets() > 0);
    assert!(t <= Duration::from_secs(5), "cut after {t:?}");
    let secs = t.as_secs_f64();
    assert!(
        f64::from(forwarded) <= 120.0 * secs + 60.0,
        "{forwarded} forwarded in {secs:.1} s"
    );
    // Nothing more is forwarded from the cut link.
    assert!(matches!(packet(&mut g, 1, vec![4, 0], t, 0), GateOutcome::None));
    // An honest link at 70 packets/s is never touched.
    let honest = admit_dev(&mut g, 2, "203.0.113.6");
    for i in 0..600u64 {
        let at = t + Duration::from_millis(i * 1000 / 70);
        assert!(matches!(
            packet(&mut g, 2, vec![4, 0], at, 0),
            GateOutcome::Forward { .. }
        ));
    }
    assert!(honest.closed().is_none());
}

#[test]
fn banned_ip_and_origin() {
    let mut g = gate();
    g.config.allowed_origins = vec!["https://ok.example".into()];
    g.bans.upsert(Ban {
        id: 2,
        target: BanTarget::Ip(Cidr::parse("192.0.2.0/24").unwrap()),
        until_ms: Some(1_000),
        reason: "abuse".into(),
    });
    assert_eq!(refused(&open(&mut g, 1, "192.0.2.4", S(0)).1), Some(RejectCode::Banned));
    let tx = Arc::new(FakeLinkTx::default());
    let out = g.handle(
        LinkEvent::Opened {
            link: LinkId(2),
            peer: PeerInfo {
                client_ip: Some("198.51.100.1".parse().unwrap()),
                origin: Some("https://evil.example".into()),
                ..Default::default()
            },
            tx,
        },
        S(0),
        0,
    );
    assert_eq!(refused(&out), Some(RejectCode::Malformed));
}
