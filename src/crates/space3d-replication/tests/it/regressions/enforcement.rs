use super::*;

// ---- 2. room-level enforcement (fake link) ---------------------------------------------------

#[derive(Default)]
struct FakeTx {
    sent: Mutex<Vec<Vec<u8>>>,
    closed: Mutex<Option<(u16, String)>>,
    backlog: AtomicUsize,
}

impl LinkTx for FakeTx {
    fn caps(&self) -> TransportCaps {
        TransportCaps::stream(1 << 20)
    }
    fn send(&self, _lane: Lane, packet: Vec<u8>) -> Result<(), TransportError> {
        self.sent.lock().unwrap().push(packet);
        Ok(())
    }
    fn backlog_bytes(&self) -> usize {
        self.backlog.load(Ordering::Relaxed)
    }
    fn close(&self, code: CloseCode, reason: &str) {
        let mut c = self.closed.lock().unwrap();
        if c.is_none() {
            *c = Some((code.0, reason.to_owned()));
        }
    }
    fn is_open(&self) -> bool {
        self.closed.lock().unwrap().is_none()
    }
}

impl FakeTx {
    fn packets(&self) -> Vec<Packet<'static>> {
        let limits = WireLimits {
            max_packet: 1 << 20,
            ..WireLimits::default()
        };
        self.sent
            .lock()
            .unwrap()
            .iter()
            .filter_map(|p| {
                let p: &'static [u8] = Box::leak(p.clone().into_boxed_slice());
                decode_packet(p, &limits).ok()
            })
            .collect()
    }

    fn disconnect(&self) -> Option<(DisconnectCode, bool)> {
        self.packets().into_iter().find_map(|p| match p {
            Packet::Disconnect(d) => Some((d.code, d.resume_allowed)),
            _ => None,
        })
    }

    fn reject(&self) -> Option<RejectCode> {
        self.refusal().map(|r| r.code)
    }

    fn refusal(&self) -> Option<Reject> {
        self.packets().into_iter().find_map(|p| match p {
            Packet::Reject(r) => Some(r),
            _ => None,
        })
    }

    fn is_closed(&self) -> bool {
        self.closed.lock().unwrap().is_some()
    }
}

struct Room {
    app: App,
    clock: ManualClock,
    tx: RoomSender,
    step: Duration,
}

impl Room {
    fn new() -> Self {
        let clock = ManualClock::new();
        let mut app = App::new().with_tickrate(60.0);
        app.insert_resource(NetClockHandle(Arc::new(clock.clone())));
        let (tx, inbox) = room_channel(1 << 16);
        app.insert_resource(inbox);
        app.add_plugin(ServerReplicationPlugin::default());
        app.add_plugin(TestProtocol).add_plugin(TestRules);
        let mut r = Room {
            app,
            clock,
            tx,
            step: Duration::from_secs_f64(1.0 / 60.0),
        };
        r.tick();
        r
    }

    fn tick(&mut self) {
        self.clock.advance(self.step);
        self.app.update(self.step);
    }

    fn net(&self) -> &NetServer {
        self.app.resources.expect::<NetServer>()
    }

    fn join_with(&mut self, link: u64, name: &str, schema_hash: Option<u64>) -> Arc<FakeTx> {
        let schema = schema_hash.unwrap_or_else(|| self.app.resources.expect::<ReplicationRegistry>().schema_hash());
        let fake = Arc::new(FakeTx::default());
        let hello = Hello {
            magic: MAGIC,
            protocol: PROTOCOL_VERSION,
            game_id: "test".into(),
            game_version: "0".into(),
            schema_hash: schema,
            auth: HelloAuth::Dev { name: name.into() },
            caps: ClientCaps::default(),
            client_time_us: 0,
        };
        let req = JoinRequest {
            link: LinkId(link),
            tx: fake.clone(),
            peer: PeerInfo {
                addr: None,
                client_ip: None,
                origin: None,
                user_agent: None,
                transport: "memory",
            },
            hello,
            identity: Some(PlayerIdentity::dev(name)),
        };
        assert!(self.tx.try_send(RoomInbound::Join(Box::new(req))).is_ok());
        self.tick();
        fake
    }

    fn join(&mut self, link: u64, name: &str) -> Arc<FakeTx> {
        self.join_with(link, name, None)
    }

    fn send(&self, link: u64, bytes: Vec<u8>) {
        let _ = self.tx.try_send(RoomInbound::Packet {
            link: LinkId(link),
            bytes,
        });
    }
}

fn disconnect_packet() -> Vec<u8> {
    use space3d_replication::protocol::{PacketKind, encode_handshake, handshake::Disconnect};
    encode_handshake(
        PacketKind::Disconnect,
        &Disconnect::new(DisconnectCode::Leave, "leaving", false),
    )
}

#[test]
fn orderly_leave_can_follow_the_socket_liveness_poll() {
    use space3d_replication::protocol::control::ControlMsg;
    let mut leave = DataWriter::new(None, None, Tick::ZERO);
    leave.block_bytes(ChannelId::Control, &postcard::to_stdvec(&ControlMsg::Leave).unwrap());
    for packet in [leave.finish(), disconnect_packet()] {
        let mut r = Room::new();
        let tx = r.join(1, "alice");
        tx.close(CloseCode::NORMAL, "socket closed");
        r.tick();
        assert_eq!(r.net().connected_count(), 0);
        assert_eq!(r.net().clients().len(), 1);
        r.send(1, packet);
        r.tick();
        assert!(r.net().clients().is_empty());
        assert_eq!(r.net().room_stats().disconnects_with(DisconnectCode::Leave), 1);
        {
            let mut reader = EventReader::default();
            let mut departures = reader.read(r.app.resources.expect::<Events<PlayerLeft>>());
            assert_eq!(departures.next().unwrap().reason, LeaveReason::Left);
            assert!(departures.next().is_none());
        }

        // Reusing the freed slot must not route a duplicate leave to the new player.
        r.join(2, "bob");
        r.send(1, disconnect_packet());
        r.tick();
        assert_eq!(r.net().connected_count(), 1);
    }
}

#[test]
fn late_packets_cannot_release_a_replacement_or_pass_the_close_event() {
    let mut r = Room::new();
    let tx = r.join(1, "alice");
    tx.close(CloseCode::NORMAL, "lost");
    r.tick();
    r.send(1, empty_data());
    r.send(1, vec![0xff]);
    r.tick();
    assert!(matches!(r.net().clients()[0].state, SlotState::Disconnected { .. }));
    let replacement = r.join(2, "alice");
    r.send(1, disconnect_packet());
    r.tick();
    assert_eq!(r.net().connected_count(), 1);
    replacement.close(CloseCode::NORMAL, "lost");
    r.tick();
    assert!(
        r.tx.try_send(RoomInbound::Closed {
            link: LinkId(2),
            reason: "lost".into()
        })
        .is_ok()
    );
    r.send(2, disconnect_packet());
    r.tick();
    assert_eq!(r.net().room_stats().links_lost, 2);
    assert!(matches!(r.net().clients()[0].state, SlotState::Disconnected { .. }));
}

/// An empty (valid) Data packet.
fn empty_data() -> Vec<u8> {
    DataWriter::new(None, None, Tick(0)).finish()
}

/// A token bucket refills continuously, so under a flood some packets always pass; overflow is
/// judged per 1 s window, and 3 s of it kicks with `RateLimited` (no resume).
#[test]
fn sustained_packet_flood_is_kicked_as_rate_limited() {
    let mut r = Room::new();
    let fake = r.join(1, "flooder");
    let mut kicked_at = None;
    for t in 0..360 {
        // 300 packets/s: over the 90/s allowance, under the one-window hard limit.
        for _ in 0..5 {
            r.send(1, empty_data());
        }
        r.tick();
        if kicked_at.is_none() && fake.is_closed() {
            kicked_at = Some(t);
        }
    }
    let t = kicked_at.expect("a sustained flood must be kicked");
    assert!((170..=260).contains(&t), "kicked after {t} ticks (expected ≈ 3 s)");
    assert_eq!(fake.disconnect(), Some((DisconnectCode::RateLimited, false)));
    let stats = r.net().room_stats();
    assert!(stats.rate_limited_packets > 0);
    assert_eq!(stats.disconnects_with(DisconnectCode::RateLimited), 1);
    assert!(r.net().clients().is_empty(), "slot freed");
}

/// Ten seconds' worth of the allowance dropped within one window kicks at once.
#[test]
fn extreme_flood_is_kicked_within_a_second() {
    let mut r = Room::new();
    let fake = r.join(1, "flooder");
    for _ in 0..3 {
        for _ in 0..2_000 {
            r.send(1, empty_data());
        }
        r.tick();
    }
    assert!(fake.is_closed());
    assert_eq!(fake.disconnect(), Some((DisconnectCode::RateLimited, false)));
}

/// Control: a client sending a packet every tick (plus a periodic burst) is never kicked.
#[test]
fn honest_traffic_is_never_rate_limited() {
    let mut r = Room::new();
    let fake = r.join(1, "honest");
    for t in 0..900 {
        r.send(1, empty_data());
        if t % 120 == 0 {
            // A queued burst after a hiccup.
            for _ in 0..20 {
                r.send(1, empty_data());
            }
        }
        r.tick();
    }
    assert!(!fake.is_closed(), "{:?}", fake.closed.lock().unwrap());
    assert_eq!(r.net().room_stats().rate_limited_packets, 0);
}

/// Message-rate drops count toward the kick like packet overflow.
#[test]
fn sustained_message_flood_is_kicked_as_rate_limited() {
    let mut r = Room::new();
    let fake = r.join(1, "spammer");
    let (kind, _) = r
        .app
        .resources
        .expect::<ReplicationRegistry>()
        .message_kind::<Say>()
        .expect("registered");
    let body = postcard::to_stdvec(&Say("hi".into())).unwrap();
    let mut payload = Writer::new();
    payload.varu16(kind);
    payload.raw(&body);
    let payload = payload.into_vec();
    for _ in 0..360 {
        // One packet per tick (within the packet limit), 10 messages each (over 5/s).
        let mut dw = DataWriter::new(None, None, Tick(0));
        for _ in 0..10 {
            dw.block_bytes(ChannelId::MsgReliable, &payload);
        }
        r.send(1, dw.finish());
        r.tick();
        if fake.is_closed() {
            break;
        }
    }
    assert!(fake.is_closed(), "message flood not kicked");
    assert_eq!(fake.disconnect(), Some((DisconnectCode::RateLimited, false)));
    assert!(r.net().room_stats().rate_limited_messages > 0);
}

/// `strikes.max` violations within the window → `Disconnect(ProtocolViolation)`.
#[test]
fn protocol_strikes_kick_with_protocol_violation() {
    let mut r = Room::new();
    let fake = r.join(1, "garbler");
    for _ in 0..10 {
        // A Data packet with an unknown channel byte.
        r.send(1, vec![0x04, 0x00, 0x09, 0xFF]);
        r.tick();
    }
    assert!(fake.is_closed());
    assert_eq!(fake.disconnect(), Some((DisconnectCode::ProtocolViolation, false)));
    let stats = r.net().room_stats();
    assert!(stats.strikes >= 5);
    assert_eq!(stats.disconnects_with(DisconnectCode::ProtocolViolation), 1);
}

/// A Hello with another schema hash is refused with `Reject(SchemaMismatch)`.
#[test]
fn wrong_schema_hash_is_rejected() {
    let mut r = Room::new();
    let fake = r.join_with(1, "old-build", Some(0xdead_beef));
    assert_eq!(fake.reject(), Some(RejectCode::SchemaMismatch));
    assert!(fake.is_closed());
    assert!(r.net().clients().is_empty());
    assert_eq!(r.net().room_stats().rejects, 1);
}

/// Regression: a room that stopped taking players refused every newcomer with
/// `Reject(RoomClosed)` and no retry delay — for a persistent room about to move to another
/// server, that told a player whose ticket was issued a moment before the move that the room was
/// gone for good, and they opened a second copy of it elsewhere. A room now refuses with the
/// refusal it was closed with (a transient `ServerDraining` with a retry delay for a room on the
/// move); `set_joinable(false)` still means `RoomClosed`, and a player already in the room
/// keeps their slot either way.
#[test]
fn a_room_closed_to_new_players_refuses_them_with_its_refusal() {
    let mut r = Room::new();
    let _alice = r.join(1, "alice");
    let moving = Reject {
        code: RejectCode::ServerDraining,
        message: "room is moving to another server".into(),
        retry_after_ms: Some(1_000),
    };
    r.app.resources.expect_mut::<NetServer>().refuse_joins(moving.clone());
    assert!(!r.net().is_joinable());
    let late = r.join(2, "late");
    assert_eq!(late.refusal(), Some(moving.clone()));
    assert!(late.refusal().unwrap().is_transient(), "asks the player to come back");
    assert!(late.is_closed());
    // Alice again (a new link of a player who holds a slot) is not a newcomer.
    let again = r.join(3, "alice");
    assert_eq!(again.refusal(), None);
    assert_eq!(r.net().clients().len(), 1);
    // Closed for good: `RoomClosed`, nothing to retry.
    r.app.resources.expect_mut::<NetServer>().set_joinable(false);
    let closed = r.join(4, "later").refusal().expect("refused");
    assert_eq!(closed.code, RejectCode::RoomClosed);
    assert!(!closed.is_transient());
    r.app.resources.expect_mut::<NetServer>().set_joinable(true);
    assert_eq!(r.net().join_refusal(), None);
    assert_eq!(r.join(5, "bob").refusal(), None);
    assert_eq!(r.net().clients().len(), 2);
    assert_eq!(r.net().room_stats().rejects, 2);
}

/// A downstream backlog above `backlog_kick_bytes` for 5 s → `Disconnect(SlowConsumer)`
/// (resumable); below it nothing happens.
#[test]
fn sustained_backlog_kicks_a_slow_consumer() {
    let mut r = Room::new();
    let fake = r.join(1, "slow");
    let kick = r.net().config().backlog_kick_bytes;
    // Keep the link alive (idle timeout) while the backlog is high.
    let run = |r: &mut Room, ticks: u32| {
        for _ in 0..ticks {
            r.send(1, empty_data());
            r.tick();
        }
    };
    fake.backlog.store(kick - 1, Ordering::Relaxed);
    run(&mut r, 400);
    assert!(!fake.is_closed(), "below the kick threshold");
    fake.backlog.store(kick + 1, Ordering::Relaxed);
    run(&mut r, 280);
    assert!(!fake.is_closed(), "not yet 5 s");
    run(&mut r, 60);
    assert!(fake.is_closed(), "5 s above the threshold");
    assert_eq!(fake.disconnect(), Some((DisconnectCode::SlowConsumer, true)));
    let net = r.net();
    assert!(
        matches!(net.clients()[0].state, SlotState::Disconnected { .. }),
        "resumable"
    );
    assert_eq!(net.room_stats().disconnects_with(DisconnectCode::SlowConsumer), 1);
}
