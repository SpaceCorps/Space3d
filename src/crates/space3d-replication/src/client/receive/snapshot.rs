//! Applying snapshot records and resolving references to newly visible entities.

use super::{EntityMeta, TOMBSTONE_SECS, despawn_remote, park, resolve_refs};
use crate::client::connection::Connection;
use crate::client::{ConnectionEvent, ConnectionState, NetClient};
use crate::mapping::DecodeCtx;
use crate::protocol::snapshot::{SnapshotView, flags as sflags, op};
use crate::registry::{ClientMode, ReplicationRegistry};
use crate::wire::DecodeError;
use crate::{Controlled, Interpolated, NetEntity, NetId, Predicted, Remote, Simulated, Tick};
use smallvec::SmallVec;
use space3d_core::{Entity, World};

fn set_marker<T: space3d_core::hecs::Component + Default>(world: &mut World, e: Entity, on: bool, was: bool) {
    if on && !was {
        let _ = world.insert_one(e, T::default());
    } else if !on && was {
        let _ = world.remove_one::<T>(e);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn apply_snapshot(
    net: &mut NetClient,
    conn: &mut Connection,
    registry: &ReplicationRegistry,
    world: &mut World,
    tick: Tick,
    view: &SnapshotView<'_>,
) {
    let header = view.header;
    if header.input_ack_delta != u32::MAX {
        let acked = Tick(tick.0.saturating_sub(header.input_ack_delta));
        if conn.input_ack.is_none_or(|a| acked > a) {
            conn.input_ack = Some(acked);
        }
    }
    if tick >= net.last_snapshot_tick {
        net.pending_slack = Some(header.input_slack);
    }
    if header.flags & sflags::FULL_RESET != 0 && net.reset_seen.is_none() && tick > net.last_snapshot_tick {
        net.reset_seen = Some(Default::default());
    }
    let predicted_mask = registry.predicted_mask();
    let interpolated_mask = registry.interpolated_mask();
    let prediction_on = net.config.prediction.enabled;
    let prediction_running = net.prediction.next_tick.is_some();
    let send_interval = conn.welcome.as_ref().map_or(1, |w| w.send_interval);
    // The newest other snapshot that arrived before this one (another part of the same tick
    // counts as this one; an older, reordered snapshot knows nothing about the gap).
    let received_before = match tick.cmp(&net.last_snapshot_tick) {
        std::cmp::Ordering::Greater => net.last_snapshot_tick,
        std::cmp::Ordering::Equal => net.prev_snapshot_tick,
        std::cmp::Ordering::Less => Tick::ZERO,
    };
    // Entities this snapshot mapped anew: the values that hold references to them are decoded
    // again after it.
    let mut spawned: SmallVec<[NetId; 8]> = SmallVec::new();
    for rec in &view.entities {
        let existing = net.map.entity(rec.net_id);
        let entity = match existing {
            Some(e) => {
                if net.metas.get(&rec.net_id).is_some_and(|m| m.last_applied >= tick) {
                    continue; // stale
                }
                e
            }
            None => {
                if rec.op & op::SPAWN == 0 {
                    continue; // delta for an entity we never saw (reordered datagram)
                }
                if net.tombstones.get(&rec.net_id).is_some_and(|t| *t >= tick) {
                    continue; // spawn older than a despawn we already applied (reordered datagram)
                }
                net.tombstones.remove(&rec.net_id);
                let e = world.spawn((NetEntity(rec.net_id), Remote));
                net.map.insert(rec.net_id, e);
                net.metas.insert(rec.net_id, EntityMeta::default());
                spawned.push(rec.net_id);
                e
            }
        };
        if let Some(seen) = net.reset_seen.as_mut() {
            seen.insert(rec.net_id, ());
        }
        let mut meta = net.metas.get(&rec.net_id).copied().unwrap_or_default();
        meta.last_applied = tick;
        // A spawn carries the full state: drop registered components it does not list.
        if rec.op & op::SPAWN != 0 && existing.is_some() {
            for entry in registry.components() {
                if rec.present & entry.bit() == 0 && entry.ops.contains(world, entity) {
                    entry.ops.remove(world, entity);
                }
            }
            // Kept reference values of components this full state does not list are gone too.
            net.pending_refs.retain_present(rec.net_id, rec.present);
        }
        let mut removed = rec.removed;
        while removed != 0 {
            let kind = removed.trailing_zeros() as u16;
            removed &= removed - 1;
            if let Some(entry) = registry.component(kind) {
                entry.ops.remove(world, entity);
            }
            net.prediction.forget_kind(rec.net_id, kind);
            // A kept (older) value must not re-insert a removed component.
            net.pending_refs.forget(rec.net_id, kind);
        }
        // Markers.
        let controlled = rec.op & op::CONTROLLED != 0;
        meta.pred_kinds = (meta.pred_kinds | rec.present) & predicted_mask & !rec.removed;
        meta.interp_kinds = (meta.interp_kinds | rec.present) & interpolated_mask & !rec.removed;
        let predicted = prediction_on && controlled && meta.pred_kinds != 0;
        let interpolated = !predicted && meta.interp_kinds != 0;
        set_marker::<Controlled>(world, entity, controlled, meta.controlled);
        if predicted != meta.predicted {
            set_marker::<Predicted>(world, entity, predicted, meta.predicted);
            set_marker::<Simulated>(world, entity, predicted, meta.predicted);
            if predicted {
                for entry in registry.components().iter().filter(|c| c.mode.is_interpolated()) {
                    entry.ops.clear_buffers(world, entity);
                }
            }
        }
        set_marker::<Interpolated>(world, entity, interpolated, meta.interpolated);
        meta.controlled = controlled;
        meta.predicted = predicted;
        meta.interpolated = interpolated;
        net.metas.insert(rec.net_id, meta);
        // Components.
        for (kind, bytes) in &rec.components {
            let Some(entry) = registry.component(*kind) else {
                tracing::warn!(kind, "unknown component kind from server");
                continue;
            };
            let mut ctx = DecodeCtx::tracking(&net.map);
            // Whether the value was written to the world (a predicted component's confirmed
            // value is only compared with the prediction).
            let mut written = true;
            let result = if predicted && entry.mode.is_predicted() {
                net.prediction.confirm(rec.net_id, tick, *kind, bytes);
                let has = entry.ops.contains(world, entity);
                if !prediction_running || !has {
                    let r = entry.ops.apply(world, entity, bytes, &mut ctx);
                    if has || prediction_running {
                        net.prediction.request_rollback(tick);
                    }
                    r
                } else if !net.prediction.compares(tick) {
                    // History before a snap is stale; the confirmed value is stored above.
                    written = false;
                    entry.ops.check(bytes, &mut ctx)
                } else {
                    written = false;
                    // Compare with what we predicted for that tick.
                    let differs = match crate::client::prediction::history_bytes(world, entity, tick, *kind) {
                        Some(h) => entry.ops.differs(&h, bytes, &mut DecodeCtx::new(&net.map)),
                        None => true,
                    };
                    if differs {
                        net.prediction.request_rollback(tick);
                    }
                    entry.ops.check(bytes, &mut ctx)
                }
            } else {
                match entry.mode {
                    ClientMode::Apply | ClientMode::Predict => entry.ops.apply(world, entity, bytes, &mut ctx),
                    // A predicted entity is drawn ahead of the render clock, which never samples
                    // its buffers: what is not predicted on it is written as it comes.
                    ClientMode::Interpolate if predicted => entry.ops.apply(world, entity, bytes, &mut ctx),
                    ClientMode::Interpolate | ClientMode::PredictAndInterpolate => entry.ops.push_sample(
                        world,
                        entity,
                        tick,
                        bytes,
                        &mut ctx,
                        send_interval,
                        rec.op & op::DEFERRED != 0,
                        received_before,
                    ),
                    ClientMode::Delayed => entry.ops.push_delayed(world, entity, tick, bytes, &mut ctx),
                }
            };
            match result {
                // A newer value supersedes any kept one (it must never be re-applied later).
                Ok(()) if written => net.pending_refs.bind(rec.net_id, *kind, bytes, ctx.requested()),
                Ok(()) => net.pending_refs.forget(rec.net_id, *kind),
                Err(DecodeError::Unresolved) => park(&mut net.pending_refs, rec.net_id, *kind, bytes, &ctx),
                Err(e) => tracing::warn!(%e, component = entry.name, "bad component from server"),
            }
        }
    }
    for d in &view.despawns {
        let Some(e) = net.map.entity(d.net_id) else {
            // Despawn overtook the spawn (reordered datagrams): remember it, so the late spawn
            // does not create an entity nobody will ever despawn.
            let t = net.tombstones.entry(d.net_id).or_insert(tick);
            *t = (*t).max(tick);
            continue;
        };
        if net.metas.get(&d.net_id).is_some_and(|m| m.last_applied > tick) {
            continue; // respawned after this (reordered) packet
        }
        despawn_remote(net, d.net_id, e, d.out_of_scope, tick);
    }
    if tick > net.last_snapshot_tick {
        net.prev_snapshot_tick = net.last_snapshot_tick;
        net.last_snapshot_tick = tick;
        // Reordering spans well under a second; keep tombstones for TOMBSTONE_SECS.
        let keep = (net.prediction.nominal_hz.max(1.0) * TOMBSTONE_SECS) as u32;
        if !net.tombstones.is_empty() {
            net.tombstones.retain(|_, t| tick.0.saturating_sub(t.0) <= keep);
        }
    }
    if header.flags & sflags::SYNC_COMPLETE != 0 {
        if let Some(seen) = net.reset_seen.take() {
            for id in net.map.net_ids() {
                if !seen.contains_key(&id)
                    && let Some(e) = net.map.entity(id)
                {
                    despawn_remote(net, id, e, false, tick);
                }
            }
        }
        if net.state == ConnectionState::Syncing {
            net.state = ConnectionState::Connected;
            net.events.push(ConnectionEvent::Synced);
        }
    }
    resolve_refs(net, registry, world, &spawned);
}
