//! Packet decoding and snapshot application (internal to the replication builder).
//!
//! * Entities: `SPAWN` → spawn (or reuse the entity already mapped to that `NetId` after a
//!   resume `FULL_RESET`), insert `NetEntity`, `Remote`, `Interpolated`/`Predicted`/`Controlled`
//!   markers per op bits and component modes; `HAS_REMOVED` → remove components; despawns →
//!   `RemoteDespawned` then despawn. `FULL_RESET` → despawn every mapped entity not listed.
//! * Per-entity `last_applied_tick`: a record older than or equal to it is skipped (safe under
//!   reordering thanks to the snapshot invariant).
//! * Component values that hold entity references are kept in [`PendingRefs`]: a value whose
//!   target is not known yet is *parked*, an applied one is *bound* to the `NetId`s it
//!   resolved. Both are decoded again whenever one of the entities they asked for is spawned
//!   (and only then: they are indexed by target), so a target that arrives late, or that left
//!   the client's scope and came back as a new local entity, is picked up without the server
//!   resending anything (design doc §8.2). A newer value, a removal of the component or the
//!   despawn of the holder drops the kept value.

use super::connection::{Connection, lost};
use super::{ConnectionEvent, ConnectionState, FailReason, Mispredicted, NetClient, RemoteDespawned};
use crate::mapping::DecodeCtx;
use crate::protocol::control::{ControlMsg, TimeMsg};
use crate::protocol::handshake::{Disconnect, HelloAuth, Reject, RejectCode, Welcome};
use crate::protocol::snapshot::SnapshotView;
use crate::protocol::{AckField, ChannelId, DataPacket, Packet, WireLimits, decode_packet};
use crate::registry::{ClientMode, ReplicationRegistry};
use crate::wire::{DecodeError, Reader};
use crate::{FastMap, NetId, Predicted, Tick};
use smallvec::SmallVec;
use space3d_core::{Entity, Events, Resources, SystemCtx, TickRate, World};
use std::collections::BTreeSet;
use std::time::Duration;

/// A kept component value that holds entity references (see [`PendingRefs`]).
#[derive(Clone, Debug)]
struct KeptRef {
    kind: u16,
    /// The value as the server sent it.
    bytes: SmallVec<[u8; 16]>,
    /// The `NetId`s decoding asked for: when the value was parked, the ones up to and including
    /// the first that was unknown (a decoder stops there); when it was applied, all of them.
    targets: SmallVec<[NetId; 2]>,
    /// Waiting for a target the client does not have (`true`), or applied (`false`).
    parked: bool,
}

/// What the client keeps of component values that hold entity references, at most one value
/// per `(holder, kind)`: the newest the server sent, so a kept value is never older than what
/// the world shows (a newer value applied, parked or removed replaces it).
///
/// * **Parked**: a target is not known yet; the value is decoded again when a snapshot spawns
///   any entity it asked for, however long that takes (an entity that is out of the client's
///   scope is simply not there yet). A value that asked for no entity at all (its wire form
///   holds no reference the client could ever resolve) is dropped with a warning.
/// * **Bound**: applied; remembers which `NetId`s it resolved. When one of them is spawned
///   again (its entity left the client's scope and returned as a new local entity, so the
///   component still points at the old, despawned one) the value is decoded again and
///   rewritten.
///
/// Both kinds sit in one `(target, holder, kind)` index, so a snapshot that spawns entities
/// looks up exactly the values that asked for them: what it costs does not grow with the
/// number of values kept, and neither does applying a newer value.
///
/// Memory is bounded by the number of holders times reference components; nothing outlives
/// its holder.
#[derive(Default)]
pub struct PendingRefs {
    /// Kept values, per holder.
    kept: FastMap<NetId, SmallVec<[KeptRef; 1]>>,
    /// `(target, holder, kind)` of every kept value: which values to decode again when
    /// `target` is spawned.
    watchers: BTreeSet<(NetId, NetId, u16)>,
}

/// Counts of the reference values a client keeps ([`NetClient::reference_stats`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReferenceStats {
    /// Values waiting for an entity the client does not have.
    pub parked: usize,
    /// Applied values that hold references (decoded again when a target is spawned).
    pub bound: usize,
}

impl PendingRefs {
    /// Drop the parked or bound value of `(holder, kind)`, if any.
    pub fn forget(&mut self, holder: NetId, kind: u16) {
        let Some(values) = self.kept.get_mut(&holder) else {
            return;
        };
        let Some(i) = values.iter().position(|v| v.kind == kind) else {
            return;
        };
        let v = values.swap_remove(i);
        if values.is_empty() {
            self.kept.remove(&holder);
        }
        self.unwatch(holder, &v);
    }

    /// Drop everything kept for `holder` (it despawned).
    pub(crate) fn forget_holder(&mut self, holder: NetId) {
        if let Some(values) = self.kept.remove(&holder) {
            for v in values {
                self.unwatch(holder, &v);
            }
        }
    }

    /// Drop the values of `holder` whose kind is not in `present` (a spawn record lists the
    /// components the entity has now).
    pub(crate) fn retain_present(&mut self, holder: NetId, present: u64) {
        if let Some(values) = self.kept.get(&holder) {
            let gone: SmallVec<[u16; 4]> = values
                .iter()
                .map(|v| v.kind)
                .filter(|k| present & (1u64 << *k) == 0)
                .collect();
            for kind in gone {
                self.forget(holder, kind);
            }
        }
    }

    /// Park a value that waits for any of `targets` (the ids its decoder asked for), replacing
    /// whatever was kept for `(holder, kind)`. A value that asked for nothing is not kept.
    pub(crate) fn park(&mut self, holder: NetId, kind: u16, bytes: &[u8], targets: &[NetId]) {
        self.keep(holder, kind, bytes, targets, true);
    }

    /// Remember an applied value and the entities it resolved (replacing what was kept).
    pub(crate) fn bind(&mut self, holder: NetId, kind: u16, bytes: &[u8], targets: &[NetId]) {
        self.keep(holder, kind, bytes, targets, false);
    }

    fn keep(&mut self, holder: NetId, kind: u16, bytes: &[u8], targets: &[NetId], parked: bool) {
        self.forget(holder, kind);
        if targets.is_empty() {
            return;
        }
        for t in targets {
            self.watchers.insert((*t, holder, kind));
        }
        self.kept.entry(holder).or_default().push(KeptRef {
            kind,
            bytes: SmallVec::from_slice(bytes),
            targets: SmallVec::from_slice(targets),
            parked,
        });
    }

    fn unwatch(&mut self, holder: NetId, v: &KeptRef) {
        for t in &v.targets {
            self.watchers.remove(&(*t, holder, v.kind));
        }
    }

    /// The kept values that asked for `target`: `(holder, kind)`.
    fn watching(&self, target: NetId) -> SmallVec<[(NetId, u16); 4]> {
        self.watchers
            .range((target, NetId(0), 0)..=(target, NetId(u32::MAX), u16::MAX))
            .map(|(_, h, k)| (*h, *k))
            .collect()
    }

    /// The kept value of `(holder, kind)`: its bytes, and whether it is parked.
    fn value(&self, holder: NetId, kind: u16) -> Option<(SmallVec<[u8; 16]>, bool)> {
        self.kept
            .get(&holder)?
            .iter()
            .find(|v| v.kind == kind)
            .map(|v| (v.bytes.clone(), v.parked))
    }

    /// Forget everything (session reset).
    pub(crate) fn clear(&mut self) {
        self.kept.clear();
        self.watchers.clear();
    }

    /// Counts.
    pub fn stats(&self) -> ReferenceStats {
        let (mut parked, mut bound) = (0, 0);
        for v in self.kept.values().flatten() {
            if v.parked {
                parked += 1;
            } else {
                bound += 1;
            }
        }
        ReferenceStats { parked, bound }
    }
}

/// Client-side replication metadata of one entity.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct EntityMeta {
    pub(crate) last_applied: Tick,
    pub(crate) controlled: bool,
    pub(crate) predicted: bool,
    pub(crate) interpolated: bool,
    /// Kinds the entity has (had) that are predicted / interpolated.
    pub(crate) pred_kinds: u64,
    pub(crate) interp_kinds: u64,
}

/// Limits for server → client packets (the server is trusted more, but decoders stay bounded).
pub(crate) fn client_limits() -> WireLimits {
    WireLimits {
        max_packet: 16 << 20,
        max_blocks: 4096,
        ..WireLimits::default()
    }
}

/// The `replication::client_receive` system (PreUpdate).
pub(crate) fn client_receive(ctx: &mut SystemCtx) {
    let now = ctx.resources.init::<crate::time::NetClockHandle>().now();
    let world = &mut *ctx.world;
    let resources = &mut *ctx.resources;
    if !resources.contains::<NetClient>() {
        return;
    }
    resources.init::<ReplicationRegistry>();
    resources.scope::<NetClient, _>(|res, net| {
        res.scope::<ReplicationRegistry, _>(|res, registry| {
            registry.freeze();
            if net.msg_table.is_empty() {
                for kind in 0..registry.message_names().len() {
                    if let Some(m) = registry.message(kind as u16) {
                        net.msg_table.insert(m.type_id, (m.kind, m.config));
                    }
                }
            }
            super::prediction::remove_visual_offsets(world);
            // Packets first: a `Disconnect` (or the last snapshots) may arrive together with the
            // close, and must be seen before the state machine notices the closed link.
            let mut received = |net: &mut NetClient| {
                while let Some(pkt) = net
                    .conn
                    .as_mut()
                    .and_then(|c| c.transport.as_mut())
                    .and_then(|t| t.recv())
                {
                    handle_packet(net, registry, world, res, now, &pkt);
                }
            };
            received(net);
            super::connection::drive(net, now, registry);
            // A link opened by `drive` may already hold a Welcome (zero-latency transports).
            received(net);
            flush_events(net, res);
        });
    });
}

pub(crate) fn flush_events(net: &mut NetClient, res: &mut Resources) {
    if !net.events.is_empty() {
        let ev = res.init::<Events<ConnectionEvent>>();
        for e in net.events.drain(..) {
            ev.send(e);
        }
    }
    if !net.pending_despawn_events.is_empty() {
        let ev = res.init::<Events<RemoteDespawned>>();
        for e in net.pending_despawn_events.drain(..) {
            ev.send(e);
        }
    }
}

/// `Last`: despawn entities whose `RemoteDespawned` was emitted this frame.
pub(crate) fn client_despawn(ctx: &mut SystemCtx) {
    let Some(net) = ctx.resources.get_mut::<NetClient>() else {
        return;
    };
    for e in net.despawn_queue.drain(..) {
        let _ = ctx.world.despawn(e);
    }
}

fn handle_packet(
    net: &mut NetClient,
    registry: &ReplicationRegistry,
    world: &mut World,
    res: &mut Resources,
    now: Duration,
    bytes: &[u8],
) {
    let Some(mut conn) = net.conn.take() else { return };
    conn.last_rx = now;
    net.stats.bytes_in += bytes.len() as u64;
    match decode_packet(bytes, &client_limits()) {
        Ok(Packet::Welcome(w)) => on_welcome(net, &mut conn, world, res, now, w),
        Ok(Packet::Reject(r)) => on_reject(net, &mut conn, now, r),
        Ok(Packet::Disconnect(d)) => on_disconnect(net, &mut conn, now, d),
        Ok(Packet::Data(d)) => {
            if matches!(net.state, ConnectionState::Syncing | ConnectionState::Connected) {
                on_data(net, &mut conn, registry, world, res, now, &d);
            }
        }
        Ok(Packet::Hello(_)) => {}
        Err(e) => tracing::warn!(%e, "undecodable packet from server"),
    }
    net.conn = Some(conn);
}

fn on_welcome(
    net: &mut NetClient,
    conn: &mut Connection,
    _world: &mut World,
    res: &mut Resources,
    now: Duration,
    w: Welcome,
) {
    if net.state != ConnectionState::Handshaking {
        return;
    }
    let same_session = conn
        .welcome
        .as_ref()
        .is_some_and(|old| old.room == w.room && old.room_epoch == w.room_epoch && old.client == w.client);
    if w.resumed && same_session {
        // Keep entities; everything not re-confirmed by the next full sync is dropped.
        net.reset_seen = Some(Default::default());
        net.prediction.stop();
        net.timed_messages.clear();
        net.recv_ack = None;
        // The render clock ran on while the link was silent, and a server that stalled is
        // behind it now: kept, it would stay ahead for seconds, as it never runs backwards.
        net.interp.reset();
    } else {
        net.clear_session_state(true);
        if w.resumed {
            net.reset_seen = Some(Default::default());
        }
    }
    if w.echo_client_time_us > 0 {
        let rtt = now.saturating_sub(Duration::from_micros(w.echo_client_time_us));
        conn.rtt.sample(rtt);
    }
    if !same_session || conn.clock.tick_hz() != f64::from(w.tick_hz) {
        conn.clock = crate::time::ServerClock::new(f64::from(w.tick_hz.max(1)));
    } else {
        conn.clock.reset();
    }
    conn.pacer.reset();
    conn.resume_token = Some(w.resume.clone());
    conn.attempt = 0;
    conn.fell_back = false;
    conn.lost_at = None;
    conn.pings_sent = 0;
    conn.next_ping_at = now;
    conn.last_input_sent = None;
    conn.input_ack = None;
    net.prediction.nominal_hz = f64::from(w.tick_hz.max(1));
    if let Some(rate) = res.get_mut::<TickRate>() {
        rate.hz = net.prediction.nominal_hz;
    }
    net.events.push(ConnectionEvent::Connected {
        client: w.client,
        player: w.player,
        room: w.room,
        resumed: w.resumed,
    });
    net.state = ConnectionState::Syncing;
    conn.welcome = Some(w);
}

fn on_reject(net: &mut NetClient, conn: &mut Connection, now: Duration, r: Reject) {
    if r.code == RejectCode::ResumeExpired
        && conn.resuming
        && matches!(conn.auth, HelloAuth::Dev { .. })
        && !conn.fell_back
    {
        // Dev credentials are reusable: join fresh once.
        conn.fell_back = true;
        conn.resume_token = None;
        if let Some(mut t) = conn.transport.take() {
            t.close(crate::transport::CloseCode::NORMAL, "resume expired");
        }
        conn.hello_sent = false;
        conn.retry_at = Some(now);
        net.state = ConnectionState::Reconnecting { attempt: conn.attempt };
        return;
    }
    // Transient refusals (server busy, rate limited, draining) that name a retry delay are
    // retried with credentials that can be presented again: a resume token within its window,
    // or dev auth. A spent join ticket cannot: the session fails with the refusal, and
    // `FailReason::retry_after` tells the game when to ask the player service again.
    // A resume that could only be retried after the server's resume window is not retried.
    let transient = r.is_transient();
    let policy = net.config.reconnect;
    let wait = Duration::from_millis(u64::from(r.retry_after_ms.unwrap_or(1_000)));
    let retry_at = now + wait.max(policy.backoff.delay(conn.attempt));
    let reusable = (conn.resuming && conn.resume_open(retry_at)) || matches!(conn.auth, HelloAuth::Dev { .. });
    if transient && reusable && policy.max_attempts.is_none_or(|m| conn.attempt < m) {
        if let Some(mut t) = conn.transport.take() {
            t.close(crate::transport::CloseCode::NORMAL, "rejected (retrying)");
        }
        conn.hello_sent = false;
        conn.retry_at = Some(retry_at);
        conn.attempt += 1;
        tracing::debug!(code = ?r.code, attempt = conn.attempt, "transient reject; retrying");
        if conn.welcome.is_some() {
            net.state = ConnectionState::Reconnecting { attempt: conn.attempt };
            net.events.push(ConnectionEvent::Reconnecting { attempt: conn.attempt });
        } else {
            net.state = ConnectionState::Connecting { attempt: conn.attempt };
            net.events.push(ConnectionEvent::Connecting);
        }
        return;
    }
    if let Some(mut t) = conn.transport.take() {
        t.close(crate::transport::CloseCode::NORMAL, "rejected");
    }
    net.events.push(ConnectionEvent::Rejected(r.clone()));
    net.state = ConnectionState::Failed(FailReason::Rejected(r));
    net.prediction.stop();
}

fn on_disconnect(net: &mut NetClient, conn: &mut Connection, now: Duration, d: Disconnect) {
    let resume = d.resume_allowed && net.config.resume && conn.resume_token.is_some() && conn.welcome.is_some();
    if resume {
        // Reconnect path: `lost` emits Disconnected{will_reconnect: true}.
        lost(net, conn, now, &format!("disconnected ({:?}): {}", d.code, d.message));
        if let Some(ConnectionEvent::Disconnected { code, .. }) = net
            .events
            .iter_mut()
            .rev()
            .find(|e| matches!(e, ConnectionEvent::Disconnected { .. }))
        {
            *code = Some(d.code);
        }
        return;
    }
    if let Some(mut t) = conn.transport.take() {
        t.close(crate::transport::CloseCode::NORMAL, "server disconnected");
    }
    net.events.push(ConnectionEvent::Disconnected {
        code: Some(d.code),
        reason: d.message.clone(),
        will_reconnect: false,
    });
    net.state = ConnectionState::Failed(FailReason::Disconnected(d.code, d.message));
    net.prediction.stop();
}

/// Update the datagram ack window with a received `seq`.
fn record_seq(ack: &mut Option<AckField>, seq: u16) {
    match ack {
        None => *ack = Some(AckField { ack: seq, bits: 0 }),
        Some(a) => {
            let d = seq.wrapping_sub(a.ack) as i16;
            if d > 0 {
                let d = d as u32;
                a.bits = if d > 32 {
                    0
                } else {
                    (a.bits.checked_shl(d).unwrap_or(0)) | (1 << (d - 1))
                };
                a.ack = seq;
            } else if d < 0 && (-d as u32) <= 32 {
                a.bits |= 1 << ((-d) as u32 - 1);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn on_data(
    net: &mut NetClient,
    conn: &mut Connection,
    registry: &ReplicationRegistry,
    world: &mut World,
    res: &mut Resources,
    now: Duration,
    data: &DataPacket<'_>,
) {
    let tick = data.header.tick;
    if let Some(seq) = data.header.seq {
        record_seq(&mut net.recv_ack, seq);
        conn.ack_dirty = true;
    }
    for block in &data.blocks {
        match block.channel {
            ChannelId::Time => {
                if let Ok(TimeMsg::Pong(p)) = crate::wire::postcard_exact::<TimeMsg>(block.payload) {
                    let sent = Duration::from_micros(p.client_time_us);
                    let rtt = now
                        .saturating_sub(sent)
                        .saturating_sub(Duration::from_micros(u64::from(p.hold_us)));
                    conn.rtt.sample(rtt);
                    conn.clock.on_pong(&p, now);
                    net.stats.rtt = conn.rtt.srtt();
                    net.stats.jitter = conn.rtt.rttvar();
                }
            }
            ChannelId::Control => match crate::wire::postcard_exact::<ControlMsg>(block.payload) {
                Ok(ControlMsg::Notice(n)) => net.events.push(ConnectionEvent::Notice(n)),
                Ok(_) => {}
                Err(e) => tracing::warn!(%e, "bad control block from server"),
            },
            ChannelId::Snapshot => match SnapshotView::decode(block.payload) {
                Ok(view) => apply_snapshot(net, conn, registry, world, tick, &view),
                Err(e) => tracing::warn!(%e, "bad snapshot from server"),
            },
            ChannelId::MsgReliable | ChannelId::MsgUnreliable => {
                let mut r = Reader::new(block.payload);
                let Ok(kind) = r.varu16() else { continue };
                let body = &block.payload[r.position()..];
                let Some(entry) = registry.message(kind) else {
                    tracing::warn!(kind, "unknown message kind from server");
                    continue;
                };
                if entry.config.timing == crate::EventTiming::Interpolated {
                    net.timed_messages.push((tick, kind, body.to_vec()));
                } else if let Err(e) = entry.ops.deliver_from_server(res, body, tick) {
                    tracing::warn!(%e, message = entry.name, "bad message from server");
                }
            }
            ChannelId::Input => {}
        }
    }
}

mod snapshot;
use snapshot::apply_snapshot;

/// How long a despawned `NetId` is remembered (reordered / duplicated spawn records older than
/// the despawn are ignored meanwhile).
const TOMBSTONE_SECS: f64 = 30.0;

fn despawn_remote(net: &mut NetClient, id: NetId, e: Entity, out_of_scope: bool, tick: Tick) {
    net.tombstones.insert(id, tick);
    net.map.remove(id);
    net.metas.remove(&id);
    net.prediction.forget(id);
    net.pending_refs.forget_holder(id);
    net.despawn_queue.push(e);
    net.pending_despawn_events.push(RemoteDespawned {
        net_id: id,
        entity: e,
        out_of_scope,
    });
}

/// Park a value that could not be decoded for an unresolved reference, or drop it (with a
/// warning) when its decoder asked for no entity at all: nothing that is spawned later can
/// resolve it, only a newer value.
fn park(refs: &mut PendingRefs, holder: NetId, kind: u16, bytes: &[u8], ctx: &DecodeCtx<'_>) {
    if ctx.requested().is_empty() {
        refs.forget(holder, kind);
        warn_unresolvable(holder, kind);
    } else {
        refs.park(holder, kind, bytes, ctx.requested());
    }
}

fn warn_unresolvable(holder: NetId, kind: u16) {
    tracing::warn!(
        ?holder,
        kind,
        "dropping value with an unresolved entity reference (it names no entity the server replicates)"
    );
}

/// After a snapshot: decode again the kept values that asked for an entity it spawned, each
/// once. A parked value gets its target (or the next one it is missing); a bound one, whose
/// component still points at the local entity the target had before it left the client's
/// scope, is rewritten with the new one. Values that asked for no spawned entity are not
/// touched, however many are kept.
fn resolve_refs(net: &mut NetClient, registry: &ReplicationRegistry, world: &mut World, spawned: &[NetId]) {
    if spawned.is_empty() || net.pending_refs.watchers.is_empty() {
        return;
    }
    let due: BTreeSet<(NetId, u16)> = spawned
        .iter()
        .flat_map(|target| net.pending_refs.watching(*target))
        .collect();
    for (holder, kind) in due {
        let Some((bytes, parked)) = net.pending_refs.value(holder, kind) else {
            continue;
        };
        let (Some(e), Some(entry)) = (net.map.entity(holder), registry.component(kind)) else {
            // The holder is not mapped any more, or its component is not registered: gone.
            net.pending_refs.forget(holder, kind);
            continue;
        };
        if !parked {
            // The server confirms a controlled entity's predicted components every snapshot.
            if entry.mode.is_predicted() && world.satisfies::<&Predicted>(e) {
                continue;
            }
            if entry.mode.is_interpolated() || entry.mode == ClientMode::Delayed {
                // Buffered samples hold the stale entity; the value is written directly.
                entry.ops.clear_buffers(world, e);
            }
        }
        let mut ctx = DecodeCtx::tracking(&net.map);
        match entry.ops.apply(world, e, &bytes, &mut ctx) {
            Ok(()) => net.pending_refs.bind(holder, kind, &bytes, ctx.requested()),
            // Another target of the value is missing now: wait for it like a new value.
            Err(DecodeError::Unresolved) => park(&mut net.pending_refs, holder, kind, &bytes, &ctx),
            Err(err) => {
                net.pending_refs.forget(holder, kind);
                tracing::warn!(%err, component = entry.name, "bad kept component");
            }
        }
    }
}

/// Emit a `Mispredicted` event.
pub(crate) fn emit_mispredicted(res: &mut Resources, ev: Mispredicted) {
    res.init::<Events<Mispredicted>>().send(ev);
}

#[cfg(test)]
mod tests;
