//! What a client that makes ticks up can get: a violation as before unless the server stalled,
//! then an allowance of the ticks lost and no more, and never an input applied early.

use crate::game::{Move, Protocol, Room, Rules};
use serde::{Deserialize, Serialize};
use space3d_core::prelude::*;
use space3d_replication::prelude::*;
use space3d_replication::protocol::handshake::{ClientCaps, Hello, HelloAuth};
use space3d_replication::protocol::input::InputWindow;
use space3d_replication::protocol::{ChannelId, DataWriter, MAGIC, PROTOCOL_VERSION};
use space3d_replication::server::{JoinRequest, RoomInbound, RoomSender, room_channel};
use space3d_replication::time::{ManualClock, NetClockHandle};
use space3d_replication::transport::{CloseCode, Lane, LinkTx, PeerInfo, TransportCaps, TransportError};
use space3d_replication::wire::Writer;
use space3d_replication::{LinkId, ReplicationRegistry};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const STEP: Duration = Duration::from_nanos(16_666_667);

/// A link that only remembers why it was closed, with whatever backlog a test says it has.
#[derive(Default)]
pub(crate) struct FakeTx {
    closed: Mutex<Option<String>>,
    pub(crate) backlog: AtomicUsize,
}

impl LinkTx for FakeTx {
    fn caps(&self) -> TransportCaps {
        TransportCaps::stream(1 << 20)
    }
    fn send(&self, _lane: Lane, _packet: Vec<u8>) -> Result<(), TransportError> {
        Ok(())
    }
    fn backlog_bytes(&self) -> usize {
        self.backlog.load(Ordering::Relaxed)
    }
    fn close(&self, _code: CloseCode, reason: &str) {
        self.closed.lock().unwrap().get_or_insert_with(|| reason.to_owned());
    }
    fn is_open(&self) -> bool {
        self.closed.lock().unwrap().is_none()
    }
}

/// A command limited to one a second, with a burst of one.
#[derive(Serialize, Deserialize)]
struct Shout;

impl NetMessage for Shout {}

/// A room with one client whose packets are written by hand.
pub(crate) struct Cheat {
    app: App,
    clock: ManualClock,
    inbox: RoomSender,
    pub(crate) link: Arc<FakeTx>,
}

impl Cheat {
    pub(crate) fn join() -> Self {
        let clock = ManualClock::new();
        let mut app = App::new().with_tickrate(60.0);
        app.insert_resource(NetClockHandle(Arc::new(clock.clone())));
        let (inbox, rx) = room_channel(1024);
        app.insert_resource(rx);
        app.add_plugin(ServerReplicationPlugin::default());
        app.add_plugin(Protocol).add_plugin(Rules);
        app.add_message::<Shout>(
            "stall.shout",
            MessageConfig::reliable(Direction::ClientToServer).rate_limit(1, 1),
        );
        app.update(STEP);
        let mut room = Self {
            app,
            clock,
            inbox,
            link: Arc::default(),
        };
        room.link = room.connect(LinkId(1), "cheat");
        room.run(60);
        room
    }

    /// A new link on which the player `name` joins at the room's next tick.
    fn connect(&self, link: LinkId, name: &str) -> Arc<FakeTx> {
        let hello = Hello {
            magic: MAGIC,
            protocol: PROTOCOL_VERSION,
            game_id: "stall".into(),
            game_version: String::new(),
            schema_hash: self.app.resources.expect::<ReplicationRegistry>().schema_hash(),
            auth: HelloAuth::Dev { name: name.into() },
            caps: ClientCaps::default(),
            client_time_us: 0,
        };
        let tx = Arc::new(FakeTx::default());
        let join = JoinRequest {
            link,
            tx: tx.clone(),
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
        assert!(self.inbox.try_send(RoomInbound::Join(Box::new(join))).is_ok());
        tx
    }

    /// `n` [`Shout`]s over `link`, all in one packet.
    fn shout(&self, link: LinkId, n: u32) {
        let registry = self.app.resources.expect::<ReplicationRegistry>();
        let mut message = Writer::new();
        message.varu16(registry.message_kind::<Shout>().unwrap().0);
        message.raw(&postcard::to_stdvec(&Shout).unwrap());
        let message = message.into_vec();
        let mut data = DataWriter::new(None, None, Tick(0));
        for _ in 0..n {
            data.block_bytes(ChannelId::MsgReliable, &message);
        }
        let bytes = data.finish();
        assert!(self.inbox.try_send(RoomInbound::Packet { link, bytes }).is_ok());
    }

    pub(crate) fn tick(&mut self) {
        self.frame(1);
    }

    /// One update of the room that runs `ticks` ticks, as a long frame does.
    pub(crate) fn frame(&mut self, ticks: u32) {
        self.clock.advance(STEP * ticks);
        self.app.update(STEP * ticks);
    }

    /// Run the room, sending an empty packet now and then so that it does not time out.
    fn run(&mut self, ticks: u32) {
        for t in 0..ticks {
            if t % 60 == 0 {
                self.packet(DataWriter::new(None, None, Tick(0)).finish());
            }
            self.tick();
        }
    }

    /// Time passes, the room does not tick.
    fn stall(&mut self, d: Duration) {
        self.clock.advance(d);
    }

    fn packet(&self, bytes: Vec<u8>) {
        let _ = self.inbox.try_send(RoomInbound::Packet { link: LinkId(1), bytes });
    }

    /// One tick in which the client sends an input for `ahead` ticks after the server's.
    fn claim(&mut self, ahead: u32) {
        let tick = self.net().tick().after(ahead);
        let input = postcard::to_stdvec(&Move { x: 1 }).unwrap();
        let mut window = Writer::new();
        InputWindow::encode(&mut window, &[(tick, &input)], 0);
        let mut data = DataWriter::new(None, None, tick);
        data.block_bytes(ChannelId::Input, &window.into_vec());
        self.packet(data.finish());
        self.tick();
    }

    pub(crate) fn net(&self) -> &NetServer {
        self.app.resources.expect::<NetServer>()
    }

    fn strikes(&self) -> u64 {
        self.net().room_stats().strikes
    }
}

#[test]
fn ticks_far_ahead_of_a_server_on_time_are_still_a_violation() {
    let mut c = Cheat::join();
    // Four times the input window is the most an honest lead explains.
    c.claim(128);
    assert_eq!(c.strikes(), 0);
    for n in 1..=4 {
        c.claim(129);
        assert_eq!(c.strikes(), n);
        assert!(c.link.is_open());
    }
    c.claim(1_000);
    assert_eq!(c.link.closed.lock().unwrap().as_deref(), Some("input too far ahead"));
    assert_eq!(c.net().room_stats().kicks, 1);
}

#[test]
fn a_stall_widens_the_bound_by_the_ticks_lost_and_no_more() {
    let mut c = Cheat::join();
    c.stall(Duration::from_secs(3));
    // 180 ticks lost: 128 + 180 is as far as a client that predicted through it can be.
    c.claim(300);
    assert_eq!(c.strikes(), 0);
    c.claim(320);
    assert_eq!(c.strikes(), 1);
    for _ in 0..4 {
        c.claim(100_000);
    }
    assert!(!c.link.is_open(), "still kicked");
}

#[test]
fn the_allowance_for_a_stall_runs_out() {
    let mut c = Cheat::join();
    c.stall(Duration::from_secs(3));
    c.run(540);
    c.claim(200);
    assert_eq!(c.strikes(), 0, "nine seconds later the stall still counts");
    c.run(120);
    c.claim(200);
    assert_eq!(c.strikes(), 1, "eleven seconds later it does not");
}

/// A host that stalled the whole process, not only the room, reads its sockets after the first
/// tick back: what arrives then waited just as long.
#[test]
fn what_is_read_after_the_late_tick_is_let_through_too() {
    let mut c = Cheat::join();
    let queued = |c: &Cheat| {
        for _ in 0..180 {
            c.packet(DataWriter::new(None, None, Tick(0)).finish());
        }
    };
    c.stall(Duration::from_secs(3));
    c.tick();
    c.tick();
    queued(&c);
    c.tick();
    assert_eq!(c.net().room_stats().rate_limited_packets, 0);
    // A second later the limit is the usual one again.
    c.run(60);
    queued(&c);
    c.tick();
    assert!(c.net().room_stats().rate_limited_packets >= 100);
}

/// A room that stays slow after a long stall keeps the allowance of its ticks, not of the
/// stall: otherwise a client could save that much up and send it at once, for as long as the
/// room is slow.
#[test]
fn a_room_that_stays_slow_does_not_keep_the_allowance_of_its_worst_stall() {
    let mut c = Cheat::join();
    c.stall(Duration::from_secs(3));
    c.tick();
    // Every tick from here is 200 ms late.
    for _ in 0..10 {
        c.stall(Duration::from_millis(200));
        c.tick();
    }
    for _ in 0..400 {
        c.packet(DataWriter::new(None, None, Tick(0)).finish());
    }
    c.tick();
    // What 200 ms explain on top of the burst is some 90 packets, not the 400 of the stall.
    let dropped = c.net().room_stats().rate_limited_packets;
    assert!(dropped >= 300, "{dropped} dropped");
    assert!(c.link.is_open());
}

/// A link bound in the half second after a long stall queued nothing for it, so it gets none of
/// the stall's allowance, also for a kind of message whose bucket is made only when the first one
/// arrives. A link that was there through the stall does get it.
#[test]
fn a_link_bound_after_a_stall_gets_none_of_its_allowance() {
    let mut c = Cheat::join();
    c.stall(Duration::from_secs(12));
    // Queued while the room was away: the burst of one and ten seconds' worth, the most kept.
    c.shout(LinkId(1), 11);
    c.tick();
    assert_eq!(c.net().room_stats().rate_limited_messages, 0);
    // A new player, and the first one back on a new link.
    for (link, name) in [(LinkId(2), "late"), (LinkId(3), "cheat")] {
        let before = c.net().room_stats().rate_limited_messages;
        c.connect(link, name);
        c.tick();
        c.shout(link, 11);
        c.tick();
        let dropped = c.net().room_stats().rate_limited_messages - before;
        assert_eq!(dropped, 10, "{name}: more than the burst got through");
    }
    let stats = c.net().room_stats();
    assert_eq!((stats.joins, stats.resumes), (2, 1));
}

#[test]
fn a_tick_far_ahead_gains_nothing() {
    let mut c = Cheat::join();
    c.stall(Duration::from_secs(3));
    c.claim(200);
    // The room reaches the claimed tick: the input for it was never kept.
    c.run(260);
    let (_, pawn) = c.app.resources.expect::<Room>().pawns[0];
    assert_eq!(c.app.world.get::<&Transform>(pawn).unwrap().translation.x, 0.0);
    assert_eq!(c.net().room_stats().inputs_ok, 0);
    assert_eq!(c.strikes(), 0);
}
