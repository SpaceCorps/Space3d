//! Snapshot selection, baseline comparison and serialization within the per-client budget.

use super::{ClientEntity, OWNED_WEIGHT, PRIORITY_REFERENCE_DISTANCE, Part, Pick, STARVE_RESERVE};
use crate::protocol::snapshot::{DespawnRecord, SnapshotHeader, SnapshotWriter, flags as sflags, op};
use crate::registry::{Audience, ReplicationRegistry};
use crate::server::change::{ChangeCache, EntityRecord};
use crate::server::interest::{Viewer, dist_xz, relevant_set};
use crate::server::priority::{ByteBudget, distance_falloff};
use crate::server::slots::Slot;
use crate::server::{InterestPolicy, ServerNetConfig};
use crate::wire::Writer;
use crate::{NetId, PlayerId, Tick};
use space3d_core::World;
use space3d_core::glam::Vec3;
use std::time::Duration;

#[allow(clippy::too_many_arguments)]
pub(super) fn build_snapshot(
    slot: &mut Slot,
    cache: &ChangeCache,
    config: &ServerNetConfig,
    registry: &ReplicationRegistry,
    world: &World,
    visibility: &crate::server::interest::VisibilityOverrides,
    rules: &[Box<dyn crate::server::interest::VisibilityRule>],
    tick: Tick,
    dticks: u32,
    hz: f64,
    max_block: usize,
    other_bytes: usize,
) -> Vec<Part> {
    let player = slot.identity.player;
    let team = slot.identity.team;
    let datagram = slot.datagram;
    // Interest sources.
    let default_radius = match config.interest {
        InterestPolicy::Spatial { radius, .. } => radius,
        InterestPolicy::RoomWide => 0.0,
    };
    let mut sources: Vec<(Vec3, f32)> = cache
        .records
        .iter()
        .filter(|r| r.is_owned_by(player))
        .filter_map(|r| {
            let radius = r.interest_radius?;
            Some((r.pos?, if radius > 0.0 { radius } else { default_radius }))
        })
        .collect();
    if let Some((c, r)) = slot.interest_hint {
        sources.push((Vec3::from_array(c), r));
    }
    // Relevance (spatial policies re-evaluate every `interest_every` send ticks).
    let recompute = matches!(config.interest, InterestPolicy::RoomWide)
        || slot.view.interest_age == 0
        || slot.view.relevant.is_empty();
    if recompute {
        let view = &slot.view;
        let current = |id: NetId| {
            view.entities
                .get(&id)
                .is_some_and(|e| e.spawned || e.last_sent_tick > Tick::ZERO)
        };
        let viewer = Viewer {
            player,
            sources: &sources,
            current: &current,
        };
        slot.view.relevant = relevant_set(cache, config.interest, &viewer, visibility, rules, world);
    } else {
        let mut rel: Vec<NetId> = slot
            .view
            .relevant
            .iter()
            .copied()
            .filter(|id| cache.get(*id).is_some())
            .collect();
        for r in &cache.records {
            if r.is_owned_by(player) {
                rel.push(r.net_id);
            }
        }
        rel.sort_unstable();
        rel.dedup();
        slot.view.relevant = rel;
    }
    slot.view.interest_age = (slot.view.interest_age + 1) % config.interest_every.max(1);
    let relevant = slot.view.relevant.clone();
    // Despawns: in the view but no longer relevant / gone.
    let mut despawns: Vec<DespawnRecord> = Vec::new();
    let mut gone: Vec<NetId> = slot
        .view
        .entities
        .keys()
        .copied()
        .filter(|id| relevant.binary_search(id).is_err())
        .collect();
    gone.sort_unstable();
    for id in gone {
        let ce = slot.view.entities.remove(&id).expect("key");
        let ever_sent = ce.spawned || ce.on_wire || ce.last_sent_tick > Tick::ZERO;
        if ever_sent {
            let out_of_scope = cache.get(id).is_some();
            if datagram {
                slot.view.despawning.insert(id, (out_of_scope, ce.scope));
            } else {
                despawns.push(DespawnRecord {
                    net_id: id,
                    out_of_scope,
                });
            }
        }
    }
    if datagram {
        let mut pending: Vec<(NetId, bool)> = slot.view.despawning.iter().map(|(k, (oos, _))| (*k, *oos)).collect();
        pending.sort_unstable();
        for (id, oos) in pending {
            if relevant.binary_search(&id).is_ok() {
                // Back in scope before the despawn was acked: it will be respawned.
                slot.view.despawning.remove(&id);
                continue;
            }
            despawns.push(DespawnRecord {
                net_id: id,
                out_of_scope: oos,
            });
        }
    }
    // Due components per relevant entity.
    let predicted_mask = registry.predicted_mask();
    // Overspent last time (e.g. many controlled entities): thin out re-confirmations.
    let in_debt = slot
        .view
        .budget
        .as_ref()
        .is_some_and(crate::server::priority::ByteBudget::in_debt);
    let mut always: Vec<Pick> = Vec::new();
    let mut candidates: Vec<(f32, Pick, usize)> = Vec::new();
    let mut all_spawned = true;
    for &id in &relevant {
        let Some(rec) = cache.get(id) else { continue };
        let view = &mut slot.view;
        let ce = view.entities.entry(id).or_insert_with(|| {
            // A new stay in the view: acks of what was sent during an earlier one never apply.
            view.next_scope = view.next_scope.wrapping_add(1);
            ClientEntity {
                scope: view.next_scope,
                ..Default::default()
            }
        });
        let allowed = audience_mask(rec, registry, player, team, world);
        let own = rec.is_owned_by(player);
        let controlled = rec.controller == Some(player);
        // Always against the acked state: a datagram record then holds every change after
        // the ack, so it supersedes any older record still in flight (the client may skip a
        // reordered older record without losing anything).
        let baseline = ce.ack_tick;
        let (comps, removed, spawn) = if !ce.spawned {
            all_spawned = false;
            if datagram && ce.last_sent_tick > ce.ack_tick {
                continue; // spawn in flight
            }
            (allowed, 0, true)
        } else {
            let mut due = 0u64;
            for slot_c in &rec.comps {
                let bit = 1u64 << slot_c.kind;
                if allowed & bit != 0 && slot_c.changed_tick > baseline {
                    due |= bit;
                }
            }
            due |= allowed & !ce.surely_present();
            if controlled {
                // Predicted components are confirmed every snapshot (the client compares them
                // with its prediction), changed or not — except while the budget is in debt,
                // when unchanged ones are re-confirmed every CONFIRM_EVERY snapshots.
                let predicted = allowed & predicted_mask;
                if !in_debt || due & predicted != 0 || ce.confirm_skipped + 1 >= crate::server::priority::CONFIRM_EVERY
                {
                    due |= predicted;
                    ce.confirm_skipped = 0;
                } else {
                    ce.confirm_skipped += 1;
                }
            }
            (due, ce.maybe_present() & !allowed, false)
        };
        if comps == 0 && removed == 0 && !spawn {
            continue;
        }
        let mut op_bits = if spawn { op::SPAWN } else { 0 };
        if controlled {
            op_bits |= op::CONTROLLED;
        }
        if own {
            op_bits |= op::OWNED;
        }
        let pick = Pick {
            net_id: id,
            op: op_bits,
            comps,
            removed,
            allowed,
            spawn,
            baseline: if spawn { Tick::ZERO } else { baseline },
            scope: ce.scope,
        };
        let size = entity_size(rec, comps, removed);
        // Outside the budget: the controlled (predicted) entities, which need a confirmation
        // every snapshot, and bare removals. Everything else, the client's other own entities
        // included (boosted), competes for the budget.
        if controlled || (removed != 0 && comps == 0) {
            always.push(pick);
        } else {
            let weight = rec
                .comps
                .iter()
                .filter(|c| comps & (1u64 << c.kind) != 0)
                .filter_map(|c| registry.component(c.kind))
                .map(|e| e.priority)
                .fold(if spawn { 1.0f32 } else { 0.0 }, f32::max)
                * if own { OWNED_WEIGHT } else { 1.0 };
            let falloff = match (rec.pos, sources.is_empty()) {
                (Some(p), false) => sources
                    .iter()
                    .map(|(s, _)| distance_falloff(dist_xz(*s, p), PRIORITY_REFERENCE_DISTANCE))
                    .fold(0.0f32, f32::max),
                _ => 1.0,
            };
            ce.acc += weight.max(0.01) * rec.priority.max(0.01) * falloff * dticks as f32;
            candidates.push((ce.acc, pick, size));
        }
    }
    // Budget.
    let per_snapshot = f64::from(slot.down_rate) * f64::from(dticks) / hz;
    let mult = if slot.view.sync_complete { 2.0 } else { 4.0 };
    let budget = slot
        .view
        .budget
        .get_or_insert_with(|| ByteBudget::new(slot.down_rate, (per_snapshot * mult) as u32));
    budget.set_rate(slot.down_rate, (per_snapshot * mult).max(256.0) as u32);
    budget.refill(Duration::from_secs_f64(f64::from(dticks) / hz));
    let available = budget.available();
    // A full bucket lets the top candidate through even if it does not fit (the budget goes
    // into debt and the next refills pay it back): nothing is too large to ever be sent.
    let full = budget.is_full();
    let mut used = other_bytes + 8 + despawns.len() * 3;
    let mut picks: Vec<Pick> = Vec::new();
    for p in always {
        let rec = cache.get(p.net_id).expect("relevant");
        used += entity_size(rec, p.comps, p.removed);
        picks.push(p);
    }
    candidates.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.net_id.cmp(&b.1.net_id)));
    let mut misses = 0;
    let mut written_candidates = 0usize;
    let total_candidates = candidates.len();
    let mut rest = candidates.into_iter();
    for (_, mut pick, size) in rest.by_ref() {
        let top = written_candidates == 0 && misses == 0;
        let fits = used + size <= available;
        let Some(ce) = slot.view.entities.get_mut(&pick.net_id) else {
            continue;
        };
        // Guaranteed progress: however much the always-sent set takes, a top candidate that
        // waited STARVE_FORCE snapshots goes out.
        let forced =
            top && (full || (picks.is_empty() && available > 0) || ce.misses >= crate::server::priority::STARVE_FORCE);
        if fits || forced {
            used += size;
            written_candidates += 1;
            ce.acc = 0.0;
            if ce.misses > 0 && !pick.spawn {
                // Changes were held back by the budget: the client must not treat the gap as
                // the entity having been at rest.
                pick.op |= op::DEFERRED;
            }
            ce.misses = 0;
            picks.push(pick);
        } else {
            ce.misses = ce.misses.saturating_add(1);
            let reserve = top && ce.misses > STARVE_RESERVE;
            misses += 1;
            if misses > 8 || reserve {
                break;
            }
        }
    }
    for (_, pick, _) in rest {
        if let Some(ce) = slot.view.entities.get_mut(&pick.net_id) {
            ce.misses = ce.misses.saturating_add(1);
        }
    }
    budget.consume(used);
    slot.stats.starved_entities = (total_candidates - written_candidates) as u32;
    slot.stats.budget_utilization = if available > 0 {
        (used as f32 / available as f32).min(4.0)
    } else {
        1.0
    };
    picks.sort_by_key(|p| p.net_id);
    // Sync completes when everything relevant is spawned (after this snapshot on streams).
    if !slot.view.sync_complete {
        let done = if datagram {
            all_spawned
        } else {
            relevant.iter().all(|id| {
                slot.view.entities.get(id).is_some_and(|e| e.spawned)
                    || picks
                        .binary_search_by_key(id, |p| p.net_id)
                        .is_ok_and(|i| picks[i].spawn)
            })
        };
        if done {
            slot.view.sync_complete = true;
        }
    }
    // Header.
    let mut hflags = 0u8;
    if slot.view.full_reset {
        hflags |= sflags::FULL_RESET;
    }
    if slot.view.sync_complete {
        hflags |= sflags::SYNC_COMPLETE;
        slot.view.full_reset = false;
    }
    let input_ack_delta = slot
        .inputs
        .consumed_real()
        .map_or(u32::MAX, |t| tick.0.saturating_sub(t.0));
    let header = SnapshotHeader {
        flags: hflags,
        input_ack_delta,
        input_slack: slot.inputs.take_slack_q2(),
    };
    // Encode (split at entity granularity).
    let mut out = Vec::new();
    let mut sw = SnapshotWriter::new();
    let mut part: Vec<Pick> = Vec::new();
    let mut first_limit = max_block.saturating_sub(if datagram { other_bytes } else { 0 }).max(64);
    let mut desp = std::mem::take(&mut despawns);
    for d in &desp {
        sw.despawn(*d);
    }
    for p in picks {
        let rec = cache.get(p.net_id).expect("picked");
        let cp = sw.begin_entity(p.net_id, p.op, p.comps, p.removed);
        for c in &rec.comps {
            if p.comps & (1u64 << c.kind) != 0 {
                sw.component(&c.bytes);
            }
        }
        if sw.len() > first_limit && sw.entity_count() > 1 {
            sw.rollback(cp);
            let mut w = Writer::new();
            // Only the last part completes the sync (a resumed client drops every entity not
            // re-confirmed by then).
            let part_header = SnapshotHeader {
                flags: header.flags & !sflags::SYNC_COMPLETE,
                ..header
            };
            std::mem::take(&mut sw).finish(part_header, &mut w);
            out.push((w.into_vec(), std::mem::take(&mut part), std::mem::take(&mut desp)));
            first_limit = max_block;
            sw.begin_entity(p.net_id, p.op, p.comps, p.removed);
            for c in &rec.comps {
                if p.comps & (1u64 << c.kind) != 0 {
                    sw.component(&c.bytes);
                }
            }
        }
        part.push(p);
    }
    let mut w = Writer::new();
    sw.finish(header, &mut w);
    out.push((w.into_vec(), part, desp));
    out
}

/// Exact-ish encoded size of an entity record (id varint upper bound).
fn entity_size(rec: &EntityRecord, comps: u64, removed: u64) -> usize {
    let mut n = crate::protocol::varint_len(u64::from(rec.net_id.0)) + 1 + crate::protocol::varint_len(comps);
    if removed != 0 {
        n += crate::protocol::varint_len(removed);
    }
    for c in &rec.comps {
        if comps & (1u64 << c.kind) != 0 {
            n += crate::protocol::varint_len(c.bytes.len() as u64) + c.bytes.len();
        }
    }
    n
}

/// Components of `rec` that `player` may receive.
pub(crate) fn audience_mask(
    rec: &EntityRecord,
    registry: &ReplicationRegistry,
    player: PlayerId,
    team: Option<u16>,
    world: &World,
) -> u64 {
    let mut mask = 0u64;
    for c in &rec.comps {
        let Some(entry) = registry.component(c.kind) else {
            continue;
        };
        let ok = match entry.audience {
            Audience::All => true,
            Audience::Owner => rec.owner == Some(player),
            Audience::ExceptOwner => rec.owner != Some(player),
            Audience::Team => rec.team.is_some() && rec.team == team,
            Audience::Custom(f) => f(world, rec.entity, player),
        };
        if ok {
            mask |= 1u64 << c.kind;
        }
    }
    mask
}
