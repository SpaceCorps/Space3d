//! `replication::server_send` (Render, send ticks): one Data packet per client.
//!
//! Per client: skip if `backlog_bytes > backlog_skip_bytes` (halve its snapshot rate until it
//! drains; kick `SlowConsumer` after 5 s above `backlog_kick_bytes`) → interest diff →
//! priority/budget selection → `SnapshotWriter` (copying cached component bytes, applying
//! `Audience` per component) → queued reliable/unreliable messages, Control, Pongs →
//! `LinkTx::send`. On datagram transports the snapshot is split at entity granularity into
//! packets ≤ `caps.max_unreliable`, each recorded in the `SentRecord` ring for acks; on
//! streams the entity baselines advance optimistically when the packet is handed to the link.

use super::change::{ChangeCache, EntityRecord};
use super::interest::{Viewer, dist_xz, relevant_set};
use super::priority::{ByteBudget, distance_falloff};
use super::slots::{OutBlock, Slot};
use super::{InterestPolicy, NetServer, ServerNetConfig, SlotState};
use crate::protocol::control::{Pong, TimeMsg};
use crate::protocol::handshake::DisconnectCode;
use crate::protocol::snapshot::{DespawnRecord, SnapshotHeader, SnapshotWriter, flags as sflags, op};
use crate::protocol::{AckField, ChannelId, DataWriter, block_overhead};
use crate::registry::{Audience, ReplicationRegistry};
use crate::stats::RoomNetStats;
use crate::transport::{Lane, LinkTx};
use crate::wire::Writer;
use crate::{FastMap, NetClientId, NetId, PlayerId, Tick};
use smallvec::SmallVec;
use space3d_core::glam::Vec3;
use space3d_core::{SystemCtx, World};
use std::sync::Arc;
use std::time::Duration;

/// Per-client, per-entity replication state.
#[derive(Clone, Debug, Default)]
pub struct ClientEntity {
    /// Spawn delivered (acked / sent on a stream).
    pub spawned: bool,
    /// Client holds every component change up to this tick.
    pub ack_tick: Tick,
    /// Last tick included in a packet (a datagram spawn in flight is not resent before its
    /// ack or loss).
    pub last_sent_tick: Tick,
    /// A record for it was put on the wire at least once. Loss detection resets
    /// `last_sent_tick`, but a datagram presumed lost may only be late: when the entity goes
    /// away, a despawn must follow anything ever sent (the client then drops the late spawn).
    pub on_wire: bool,
    /// Priority accumulator.
    pub acc: f32,
    /// Out of the leave radius since (interest hysteresis).
    pub leaving_since: Option<Tick>,
    /// Component presence the client is known to have (acked / sent on a stream).
    pub known_present: u64,
    /// Tick of the record that set `known_present`.
    pub known_tick: Tick,
    /// Datagram: presence written in records newer than `known_tick` (still in flight, or
    /// presumed lost but maybe only late), as runs in send order. The client may apply any of
    /// them before the next record, so removals cover their union and re-inserts their
    /// intersection (see [`Self::maybe_present`] and [`Self::surely_present`]).
    pub in_flight: SmallVec<[PresenceRun; PRESENCE_RUNS]>,
    /// Consecutive snapshots in which the entity had due changes that the budget deferred.
    pub misses: u16,
    /// Controlled entity: snapshots since its unchanged predicted components were last
    /// re-confirmed (see `priority::CONFIRM_EVERY`).
    pub confirm_skipped: u16,
    /// Which stay in the client's view this state belongs to (`ClientView::next_scope` when
    /// the entity entered the view). Datagram acks and losses of records written during an
    /// earlier stay (the entity left and came back meanwhile) are not applied to it.
    pub scope: u32,
}

/// Presence written in one or more consecutive datagram records of an entity
/// ([`ClientEntity::in_flight`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresenceRun {
    /// Newest record tick in the run (the run is dropped once a record this new is acked).
    pub tick: Tick,
    /// Components present in any of its records.
    pub any: u64,
    /// Components present in all of its records.
    pub all: u64,
}

/// Runs kept per entity (inline, no allocation); older ones are merged beyond this.
const PRESENCE_RUNS: usize = 3;

impl ClientEntity {
    /// Datagram ack of a record written at `tick` against `baseline`. Records are written
    /// against the acked baseline (every change after `ack_tick`), so a record acked while
    /// its baseline is still covered advances `ack_tick` to its tick.
    pub(crate) fn on_record_acked(&mut self, baseline: Tick, tick: Tick) {
        if tick > self.ack_tick && baseline <= self.ack_tick {
            self.ack_tick = tick;
        }
    }

    /// Components the client may hold: the acked presence, plus whatever a record newer than
    /// the ack may have delivered. A record's removal mask must cover all of them: the client
    /// can apply such a record (inserting a component the server removed since) right before
    /// the one being written, and after both acks the server would otherwise believe the
    /// client matches it.
    pub fn maybe_present(&self) -> u64 {
        self.in_flight.iter().fold(self.known_present, |m, r| m | r.any)
    }

    /// Components the client certainly holds, whichever records newer than the ack it applied
    /// first: a component missing from one of them (it left the client's audience for a
    /// while) must be written again even though the ack says the client has it.
    pub fn surely_present(&self) -> u64 {
        self.in_flight.iter().fold(self.known_present, |m, r| m & r.all)
    }

    /// Datagram: a record with presence `present` was put on the wire at `tick`.
    pub(crate) fn on_record_sent(&mut self, tick: Tick, present: u64) {
        if let Some(last) = self.in_flight.last_mut()
            && last.any == present
            && last.all == present
        {
            last.tick = last.tick.max(tick);
            return;
        }
        if self.in_flight.len() >= PRESENCE_RUNS {
            // Merged runs only stay longer (until their newest record is acked): conservative.
            let first = self.in_flight.remove(0);
            let next = &mut self.in_flight[0];
            next.any |= first.any;
            next.all &= first.all;
            next.tick = next.tick.max(first.tick);
        }
        self.in_flight.push(PresenceRun {
            tick,
            any: present,
            all: present,
        });
    }

    /// Datagram: the record written at `tick` with presence `present` was acked. The newest
    /// acked record defines what the client holds; older records it may still receive are
    /// skipped as stale, so only runs newer than it still matter.
    pub(crate) fn on_presence_acked(&mut self, tick: Tick, present: u64) {
        if tick >= self.known_tick {
            self.known_present = present;
            self.known_tick = tick;
            self.in_flight.retain(|r| r.tick > tick);
        }
    }
}

/// Entities in one sent datagram packet (acks advance their `ack_tick`).
#[derive(Clone, Debug, Default)]
pub struct SentRecord {
    /// Packet sequence.
    pub seq: u16,
    /// Snapshot tick.
    pub tick: Tick,
    /// Entities written.
    pub entities: Vec<NetId>,
    /// Despawns written.
    pub despawns: Vec<NetId>,
    /// Presence written per entity (parallel to `entities`).
    pub present: Vec<u64>,
    /// Whether the entity was written as a spawn (parallel to `entities`).
    pub spawns: Vec<bool>,
    /// Baseline each entity was written against (parallel to `entities`).
    pub baselines: Vec<Tick>,
    /// Stay in scope each entity was written in (parallel to `entities`, see
    /// [`ClientEntity::scope`]).
    pub scopes: Vec<u32>,
    /// Stay in scope each despawn ended (parallel to `despawns`).
    pub despawn_scopes: Vec<u32>,
    /// Send time (loss detection, RTT).
    pub sent_at: Duration,
    /// Presumed lost (its entities became due again); a late ack still credits it and samples
    /// the RTT, so a long RTT raises the RTO instead of looking like permanent loss.
    pub lost: bool,
}

/// Per-client view (internal to the replication builder).
#[derive(Default)]
pub struct ClientView {
    /// Visible entities.
    pub entities: crate::FastMap<NetId, ClientEntity>,
    /// Datagram send history (256 entries).
    pub sent: Vec<SentRecord>,
    /// Next datagram sequence.
    pub next_seq: u16,
    /// Budget.
    pub budget: Option<super::priority::ByteBudget>,
    /// Every in-scope entity delivered once.
    pub sync_complete: bool,
    /// Next snapshot must carry `FULL_RESET`.
    pub full_reset: bool,
    /// Relevant set of the last interest evaluation (ascending).
    pub relevant: Vec<NetId>,
    /// Send ticks since the last interest evaluation.
    pub interest_age: u16,
    /// Datagram: despawns sent but not acked yet (`NetId` → (out of scope, the stay it ended)).
    pub despawning: FastMap<NetId, (bool, u32)>,
    /// Links bound so far (a second link means a resume → `FULL_RESET`).
    pub links_bound: u32,
    /// Stays in scope started so far (see [`ClientEntity::scope`]).
    pub next_scope: u32,
}

impl ClientView {
    /// A new link replaces the old one: everything is resent (`FULL_RESET` after a resume).
    pub(crate) fn reset_for_new_link(&mut self) {
        self.entities.clear();
        self.sent.clear();
        self.despawning.clear();
        self.relevant.clear();
        self.interest_age = 0;
        self.budget = None;
        self.sync_complete = false;
        self.full_reset = self.links_bound > 0;
        self.links_bound += 1;
    }
}

/// Maximum `SentRecord`s kept per client.
const SENT_RING: usize = 256;
/// Stream packets (and snapshot parts) are cut at this size; a single entity record larger
/// than this still goes out alone, up to the link's `max_reliable`.
pub const STREAM_PACKET_BYTES: usize = 16 * 1024;
/// A top-priority candidate deferred this many snapshots in a row reserves the budget: lower
/// priorities wait until it fits (or the bucket is full and it goes out anyway), so an entity
/// larger than what the budget refills per snapshot is never starved by smaller ones.
const STARVE_RESERVE: u16 = 3;
/// Priority boost of the client's own (not controlled) entities.
const OWNED_WEIGHT: f32 = 4.0;
/// Datagram packet header allowance (header byte, seq, tick) plus block header.
const DATAGRAM_OVERHEAD: usize = 16;
/// Backlog above `backlog_kick_bytes` for this long → `SlowConsumer`.
const SLOW_CONSUMER_AFTER: Duration = Duration::from_secs(5);
/// Distance at which priority halves (m).
const PRIORITY_REFERENCE_DISTANCE: f32 = 25.0;

/// The `replication::server_send` system.
pub(crate) fn server_send(ctx: &mut SystemCtx) {
    let now = ctx.resources.init::<crate::time::NetClockHandle>().now();
    let world = &*ctx.world;
    ctx.resources.scope::<NetServer, _>(|res, server| {
        let Some(registry) = res.get::<ReplicationRegistry>() else {
            return;
        };
        if !registry.is_frozen() {
            return;
        }
        distribute_messages(server, registry);
        let interval = u32::from(server.config.send_interval.max(1));
        let send_tick = server.tick.0.is_multiple_of(interval);
        let mut kicks = Vec::new();
        let clients = server.slots.ids();
        for c in clients {
            if let Some(kick) = send_client(server, registry, world, c, send_tick, now) {
                kicks.push(kick);
            }
        }
        for (player, code, reason, resume) in kicks {
            server.kick(player, code, reason, resume);
        }
        server.flush_events(res);
    });
}

fn distribute_messages(server: &mut NetServer, registry: &ReplicationRegistry) {
    let queued = std::mem::take(&mut server.messages);
    for m in queued {
        let Some(entry) = registry.message_by_type(m.type_id) else {
            tracing::error!(message = m.type_name, "NetServer::send: message type not registered");
            continue;
        };
        if !entry.server_may_send() {
            tracing::error!(
                message = m.type_name,
                "NetServer::send: message is client-to-server only"
            );
            continue;
        }
        let mut w = Writer::with_capacity(m.bytes.len() + 3);
        w.varu16(entry.kind);
        w.raw(&m.bytes);
        let payload: Arc<[u8]> = w.into_vec().into();
        let reliable = entry.config.lane == Lane::Reliable;
        for c in server.recipients(&m.target) {
            if let Some(slot) = server.slots.get_mut(c) {
                if reliable {
                    slot.queue_reliable(ChannelId::MsgReliable, payload.clone());
                } else {
                    slot.queue_unreliable(ChannelId::MsgUnreliable, payload.clone());
                }
            }
        }
    }
}

type Kick = (PlayerId, DisconnectCode, &'static str, bool);

/// One entity chosen for this snapshot.
struct Pick {
    net_id: NetId,
    op: u8,
    comps: u64,
    removed: u64,
    allowed: u64,
    spawn: bool,
    /// The record holds every due change after this tick.
    baseline: Tick,
    /// Stay in scope it was written in.
    scope: u32,
}

/// One snapshot part: encoded block, its entities, its despawns.
type Part = (Vec<u8>, Vec<Pick>, Vec<DespawnRecord>);

fn send_client(
    server: &mut NetServer,
    registry: &ReplicationRegistry,
    world: &World,
    client: NetClientId,
    send_tick: bool,
    now: Duration,
) -> Option<Kick> {
    let NetServer {
        slots,
        cache,
        config,
        visibility,
        rules,
        stats,
        tick,
        tick_started_at,
        ..
    } = server;
    let tick = *tick;
    let hz = slots.tick_hz.max(1.0);
    let slot = slots.get_mut(client)?;
    let (_, tx) = slot.link.clone()?;
    slot.rates.update(&mut slot.stats, now);
    let caps = tx.caps();
    let backlog = tx.backlog_bytes();
    let mut kick = None;
    let mut snapshot_due = send_tick;
    let interval = u32::from(config.send_interval.max(1));
    if send_tick {
        if backlog > config.backlog_kick_bytes {
            let since = *slot.backlog_high_since.get_or_insert(now);
            if now.saturating_sub(since) >= SLOW_CONSUMER_AFTER {
                kick = Some((
                    slot.identity.player,
                    DisconnectCode::SlowConsumer,
                    "downstream backlog",
                    true,
                ));
            }
        } else {
            slot.backlog_high_since = None;
        }
        if backlog > config.backlog_skip_bytes {
            snapshot_due = false;
            stats.snapshots_skipped += 1;
            slot.stats.snapshots_skipped += 1;
            slot.divider = (slot.divider * 2).min(8);
        } else {
            if backlog < config.backlog_skip_bytes / 2 {
                slot.divider = 1;
            }
            if !(tick.0 / interval).is_multiple_of(slot.divider.max(1)) {
                snapshot_due = false;
            }
        }
    }
    if slot.datagram {
        detect_losses(slot, now);
    }
    // Pongs.
    let step = 1.0 / hz;
    let frac = (now.saturating_sub(*tick_started_at).as_secs_f64() / step).clamp(0.0, 0.999_99);
    let mut unreliable: Vec<OutBlock> = Vec::new();
    for (id, t_us, at) in slot.pongs.drain(..) {
        let pong = TimeMsg::Pong(Pong {
            id,
            client_time_us: t_us,
            server_tick: tick,
            tick_frac: (frac * 65536.0) as u16,
            hold_us: now.saturating_sub(at).as_micros().min(u128::from(u32::MAX)) as u32,
        });
        if let Ok(b) = postcard::to_stdvec(&pong) {
            unreliable.push((ChannelId::Time, b.into()));
        }
    }
    if backlog <= config.backlog_skip_bytes {
        unreliable.append(&mut slot.out_unreliable);
    } else {
        slot.out_unreliable.clear();
    }
    let reliable: Vec<OutBlock> = std::mem::take(&mut slot.out_reliable);
    let mut snapshots: Vec<Part> = Vec::new();
    if snapshot_due {
        let max_block = if slot.datagram {
            caps.max_unreliable.saturating_sub(DATAGRAM_OVERHEAD).max(64)
        } else {
            caps.max_reliable
                .min(STREAM_PACKET_BYTES)
                .saturating_sub(DATAGRAM_OVERHEAD)
                .max(64)
        };
        let other = reliable
            .iter()
            .chain(unreliable.iter())
            .map(|b| b.1.len() + 4)
            .sum::<usize>();
        snapshots = build_snapshot(
            slot,
            cache,
            config,
            registry,
            world,
            visibility,
            rules,
            tick,
            interval * slot.divider.max(1),
            hz,
            max_block,
            other,
        );
        stats.snapshots_sent += 1;
    }
    if reliable.is_empty() && unreliable.is_empty() && snapshots.is_empty() {
        return kick;
    }
    let sent_bytes = if slot.datagram {
        send_datagram(slot, &*tx, tick, reliable, unreliable, snapshots, now, stats)
    } else {
        send_stream(slot, &*tx, tick, reliable, unreliable, snapshots, stats)
    };
    slot.stats.bytes_out += sent_bytes as u64;
    if slot.view.sync_complete && slot.state == SlotState::Syncing {
        slot.state = SlotState::Connected;
    }
    kick
}

mod snapshot;
pub(crate) use snapshot::audience_mask;
use snapshot::build_snapshot;

#[allow(clippy::too_many_arguments)]
fn send_stream(
    slot: &mut Slot,
    tx: &dyn LinkTx,
    tick: Tick,
    reliable: Vec<OutBlock>,
    unreliable: Vec<OutBlock>,
    snapshots: Vec<Part>,
    stats: &mut RoomNetStats,
) -> usize {
    let max = tx.caps().max_reliable;
    // Packets are cut at `STREAM_PACKET_BYTES`; only a single block larger than that (one big
    // entity) makes a bigger packet, up to the link's cap.
    let cut = max.min(STREAM_PACKET_BYTES);
    let mut packets: Vec<Vec<u8>> = Vec::new();
    let mut dw = DataWriter::new(None, None, tick);
    let mut dropped_parts: Vec<usize> = Vec::new();
    let blocks = reliable
        .iter()
        .map(|(c, b)| (*c, &b[..], None))
        .chain(unreliable.iter().map(|(c, b)| (*c, &b[..], None)))
        .chain(
            snapshots
                .iter()
                .enumerate()
                .map(|(i, s)| (ChannelId::Snapshot, &s.0[..], Some(i))),
        );
    for (ch, payload, part) in blocks {
        let need = block_overhead(payload.len()) + payload.len();
        if !dw.is_empty() && dw.len() + need > cut {
            packets.push(std::mem::replace(&mut dw, DataWriter::new(None, None, tick)).finish());
        }
        if dw.len() + need > max {
            tracing::error!(
                room_client = ?slot.client,
                len = payload.len(),
                max,
                "dropping a block larger than the link's packet cap"
            );
            stats.oversize_dropped += 1;
            if let Some(i) = part {
                dropped_parts.push(i);
            }
            continue;
        }
        dw.block_bytes(ch, payload);
    }
    if !dw.is_empty() {
        packets.push(dw.finish());
    }
    let mut total = 0;
    let mut ok = true;
    for p in packets {
        total += p.len();
        stats.packets_out += 1;
        stats.bytes_out += p.len() as u64;
        if tx.send(Lane::Reliable, p).is_err() {
            ok = false;
        }
    }
    // Optimistic acks: the stream delivers everything or the link dies (then resume resends).
    // Entities of a dropped part were never sent: they stay due (and unspawned).
    if ok {
        for (i, (bytes, picks, _)) in snapshots.iter().enumerate() {
            if dropped_parts.contains(&i) {
                if picks.iter().any(|p| p.spawn) {
                    slot.view.sync_complete = false;
                }
                continue;
            }
            stats.snapshot_bytes += bytes.len() as u64;
            for p in picks {
                if let Some(ce) = slot.view.entities.get_mut(&p.net_id) {
                    ce.spawned = true;
                    ce.ack_tick = tick;
                    ce.last_sent_tick = tick;
                    ce.known_present = p.allowed;
                    ce.known_tick = tick;
                }
            }
        }
    }
    total
}

#[allow(clippy::too_many_arguments)]
fn send_datagram(
    slot: &mut Slot,
    tx: &dyn LinkTx,
    tick: Tick,
    reliable: Vec<OutBlock>,
    unreliable: Vec<OutBlock>,
    snapshots: Vec<Part>,
    now: Duration,
    stats: &mut RoomNetStats,
) -> usize {
    let caps = tx.caps();
    let mut total = 0;
    // Reliable blocks: the reliable stream, no sequence number.
    if !reliable.is_empty() {
        let mut dw = DataWriter::new(None, None, tick);
        for (ch, b) in &reliable {
            let need = block_overhead(b.len()) + b.len();
            if !dw.is_empty() && dw.len() + need > caps.max_reliable {
                let p = std::mem::replace(&mut dw, DataWriter::new(None, None, tick)).finish();
                total += p.len();
                stats.packets_out += 1;
                stats.bytes_out += p.len() as u64;
                let _ = tx.send(Lane::Reliable, p);
            }
            dw.block_bytes(*ch, b);
        }
        let p = dw.finish();
        total += p.len();
        stats.packets_out += 1;
        stats.bytes_out += p.len() as u64;
        let _ = tx.send(Lane::Reliable, p);
    }
    // Unreliable: small blocks ride with the first snapshot part.
    let mut extra: Vec<OutBlock> = unreliable;
    let parts: Vec<_> = if snapshots.is_empty() {
        vec![None]
    } else {
        snapshots.into_iter().map(Some).collect()
    };
    for part in parts {
        let seq = slot.view.next_seq;
        slot.view.next_seq = seq.wrapping_add(1);
        let mut dw = DataWriter::new(Some(seq), None, tick);
        for (ch, b) in extra.drain(..) {
            if dw.len() + block_overhead(b.len()) + b.len() <= caps.max_unreliable {
                dw.block_bytes(ch, &b);
            }
        }
        let mut rec = SentRecord {
            seq,
            tick,
            sent_at: now,
            ..Default::default()
        };
        if let Some((bytes, picks, desp)) = &part {
            stats.snapshot_bytes += bytes.len() as u64;
            dw.block_bytes(ChannelId::Snapshot, bytes);
            for p in picks {
                rec.entities.push(p.net_id);
                rec.present.push(p.allowed);
                rec.spawns.push(p.spawn);
                rec.baselines.push(p.baseline);
                rec.scopes.push(p.scope);
                if let Some(ce) = slot.view.entities.get_mut(&p.net_id) {
                    ce.last_sent_tick = tick;
                    ce.on_wire = true;
                    ce.on_record_sent(tick, p.allowed);
                }
            }
            rec.despawns = desp.iter().map(|d| d.net_id).collect();
            rec.despawn_scopes = desp
                .iter()
                .map(|d| slot.view.despawning.get(&d.net_id).map_or(0, |(_, scope)| *scope))
                .collect();
        }
        if dw.is_empty() {
            continue;
        }
        let p = dw.finish();
        total += p.len();
        stats.packets_out += 1;
        stats.bytes_out += p.len() as u64;
        let lane = if p.len() > caps.max_unreliable {
            Lane::Reliable
        } else {
            Lane::Unreliable
        };
        let _ = tx.send(lane, p);
        slot.view.sent.push(rec);
        if slot.view.sent.len() > SENT_RING {
            slot.view.sent.remove(0);
        }
    }
    total
}

/// Datagram: packets unacked for longer than the RTO are presumed lost; their entities become
/// due again (with current values, never stale bytes). Lost records stay in the ring (marked)
/// so a late ack still counts and samples the RTT.
fn detect_losses(slot: &mut Slot, now: Duration) {
    let rto = slot.rtt.rto().max(Duration::from_millis(50)) + Duration::from_millis(20);
    let Slot { view, .. } = slot;
    for r in view.sent.iter_mut().filter(|r| !r.lost) {
        if now.saturating_sub(r.sent_at) <= rto {
            continue;
        }
        r.lost = true;
        for (i, id) in r.entities.iter().enumerate() {
            // The lost changes are not covered by `ack_tick`: the next record carries every
            // change since then (records are written against the ack), and an unacked spawn
            // may be sent again.
            if let Some(ce) = view.entities.get_mut(id)
                && r.scopes.get(i) == Some(&ce.scope)
                && ce.ack_tick < r.tick
            {
                ce.last_sent_tick = ce.ack_tick;
            }
        }
    }
}

/// Datagram acks from a client packet header.
pub(crate) fn on_ack(server: &mut NetServer, client: NetClientId, ack: AckField, now: Duration) {
    let Some(slot) = server.slots.get_mut(client) else {
        return;
    };
    let mut newest: Option<Duration> = None;
    let mut acked = Vec::new();
    slot.view.sent.retain(|r| {
        if ack.acks(r.seq) {
            if r.seq == ack.ack {
                newest = Some(r.sent_at);
            }
            acked.push(r.clone());
            false
        } else {
            true
        }
    });
    if let Some(sent_at) = newest {
        slot.rtt.sample(now.saturating_sub(sent_at));
    }
    for r in acked {
        for (i, id) in r.entities.iter().enumerate() {
            // Only for the stay it was sent in: after the entity left and came back, a late ack
            // of its old spawn says nothing about the new one.
            if let Some(ce) = slot.view.entities.get_mut(id)
                && r.scopes.get(i) == Some(&ce.scope)
            {
                ce.on_record_acked(r.baselines[i], r.tick);
                if r.spawns[i] {
                    ce.spawned = true;
                }
                ce.on_presence_acked(r.tick, r.present[i]);
            }
        }
        for (id, scope) in r.despawns.iter().zip(&r.despawn_scopes) {
            // Likewise, a late ack of an earlier despawn does not confirm a later one.
            if slot.view.despawning.get(id).is_some_and(|(_, s)| s == scope) {
                slot.view.despawning.remove(id);
            }
        }
    }
}

#[cfg(test)]
mod tests;
