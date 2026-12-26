//! Regression scenarios from the netcode / spec reviews: parked entity references, rate-limit /
//! strike / slow-consumer kicks and schema rejects on a real room `App`, the byte budget
//! (owned entities, entities larger than the burst, budget-deferred interpolation), datagram
//! RTT and reordering, oversized records, visibility-override cleanup, and the debug checks for
//! plugin order and sim discipline.

use crate::common;

use common::*;
use space3d_core::prelude::*;
use space3d_replication::harness::{ClientHandle, ClientSpec, HarnessConfig, NetHarness};
use space3d_replication::mapping::{DecodeCtx, EncodeCtx};
use space3d_replication::prelude::*;
use space3d_replication::protocol::handshake::{ClientCaps, DisconnectCode, Hello, HelloAuth, Reject, RejectCode};
use space3d_replication::protocol::{
    ChannelId, DataWriter, MAGIC, PROTOCOL_VERSION, Packet, WireLimits, decode_packet,
};
use space3d_replication::server::{JoinRequest, RoomInbound, RoomSender, SlotState, Visibility, room_channel};
use space3d_replication::time::{ManualClock, NetClockHandle};
use space3d_replication::transport::conditioner::{LinkConditions, LinkProfile, Semantics};
use space3d_replication::transport::{CloseCode, Lane, LinkTx, PeerInfo, TransportCaps, TransportError};
use space3d_replication::wire::Writer;
use space3d_replication::{LinkId, Owner, ReplicationRegistry};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

// ---- helpers --------------------------------------------------------------------------------

fn with_rules(config: HarnessConfig) -> NetHarness {
    NetHarness::new(config, |app| {
        app.add_plugin(TestProtocol).add_plugin(TestRules);
    })
}

fn observer(h: &mut NetHarness, name: &str) -> ClientHandle {
    h.add_client(ClientSpec::named(name), |app| {
        app.add_plugin(TestProtocol);
    })
}

fn perfect(latency_ms: u64) -> LinkProfile {
    LinkProfile::symmetric(LinkConditions {
        latency: Duration::from_millis(latency_ms),
        ..LinkConditions::perfect()
    })
}

/// A moving NPC (server-only system moves it every tick).
struct Mover;

fn move_movers(ctx: &mut SystemCtx) {
    for (t, _) in ctx.world.query_mut::<(&mut Transform, &Mover)>() {
        t.translation.x += 0.05;
    }
}

/// Keep the unused-helper lint quiet for helpers only some tests use.
#[allow(dead_code)]
fn _unused(p: PlayerId) -> Owner {
    _owner(p)
}

mod acknowledgements;
mod budget;
mod clocks;
mod datagrams;
mod enforcement;
mod prediction;
mod references;
mod validation;
