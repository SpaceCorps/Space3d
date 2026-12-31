//! Player-service supervisor work for fleet messages, match allocation and metrics.

use super::{Conn, FleetHub, PlayerService, fleet, store};
use crate::gs::fleet::{FleetDown, FleetUp};
use space3d_replication::{MatchId, PlayerId};
use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::sync::Arc;

/// The most deleted accounts that one `Registered` tells of, those refused longest first: a flood of deletions is not to
/// make a message that the fleet link cannot carry ([`MAX_FLEET_MESSAGE`](crate::gs::fleet::MAX_FLEET_MESSAGE)). The
/// seat of one that is left out is still found by the server's heartbeat.
const MAX_DELETED_TOLD: usize = 100_000;

pub(super) fn fleet_io(svc: &Arc<PlayerService>, hub: &mut FleetHub, now: i64) {
    hub.expire_unregistered(now);
    for (conn, msg) in hub.poll(now) {
        let registered = hub.conns.get(&conn).cloned().flatten();
        let server = match (&registered, &msg) {
            (_, FleetUp::Register(reg)) => {
                if !crate::security::ct_eq(reg.token.as_bytes(), svc.fleet_token.as_bytes()) {
                    tracing::warn!(event = "bad_fleet_token", server = %reg.server_id, "fleet registration refused");
                    hub.reject(conn, "bad fleet token");
                    continue;
                }
                hub.conns.insert(conn, Some(reg.server_id.clone()));
                if let Conn::Ws(client) = conn {
                    hub.unregistered_since.remove(&client);
                }
                tracing::info!(server = %reg.server_id, region = %reg.region, url = %reg.public_url, "game server registered");
                reg.server_id.clone()
            }
            (Some(id), _) => id.clone(),
            (None, _) => {
                hub.reject(conn, "register first");
                continue;
            }
        };
        // A server that still seats a deleted account is told to remove them.
        let kicks = svc.kicks_for_deleted(&msg);
        let effects = svc.fleet.lock().on_message(&server, msg, now);
        apply_effects(svc, hub, effects);
        for kick in &kicks {
            hub.send(&server, kick);
        }
    }
    for (client, reason) in std::mem::take(&mut hub.closed) {
        let Some(Some(server)) = hub.conns.remove(&Conn::Ws(client)) else {
            continue;
        };
        // A server that deregistered (drain finished) closing its link is the normal end.
        let left = svc.fleet.lock().server(&server).is_none_or(|s| s.left);
        if left {
            tracing::info!(%server, %reason, "fleet link closed (server left the fleet)");
        } else {
            tracing::warn!(%server, %reason, "fleet link closed");
        }
    }
    let effects = svc
        .fleet
        .lock()
        .sweep(now, svc.config.fleet.lease_ttl.as_millis() as i64);
    apply_effects(svc, hub, effects);
}

fn apply_effects(svc: &Arc<PlayerService>, hub: &FleetHub, effects: Vec<fleet::FleetEffect>) {
    for e in effects {
        match e {
            fleet::FleetEffect::Send { server, mut msg } => {
                if let FleetDown::Registered { bans, deleted, .. } = &mut msg {
                    *bans = svc.bans.snapshot();
                    // A server that was not connected when an account was deleted did not hear of it.
                    *deleted = svc.deleted.snapshot(svc.now_ms());
                    deleted.sort_unstable_by_key(|account| Reverse(account.until_ms));
                    deleted.truncate(MAX_DELETED_TOLD);
                }
                hub.send(&server, &msg);
            }
            fleet::FleetEffect::Apply { server, op } => apply_op(svc.clone(), server, op),
            fleet::FleetEffect::Orphaned { rooms } => {
                tracing::warn!(rooms = rooms.len(), "rooms orphaned; waiting for rejoin");
            }
        }
    }
}

/// Apply one outbox op / fetch asynchronously; the answer is queued in `fleet_out`.
fn apply_op(svc: Arc<PlayerService>, server: String, op: FleetUp) {
    let now = svc.now_ms();
    // A write of player data is asked of the store here and only waited for in a task, so that a server's writes are
    // stored in the order it sent them: of two saves of one key, the later one stays. Tasks could overtake each other.
    if let FleetUp::PlayerDataWrite {
        op_id, player, writes, ..
    } = op
    {
        let write = svc.store.apply_writes(op_id.clone(), player, writes, now);
        space3d_tasks::runtime().spawn(async move {
            let r = write.wait().await;
            if let Some(msg) = ack(r.map(|r| r.map(|_| ())), op_id, "data") {
                svc.send_fleet(&server, msg);
            }
        });
        return;
    }
    space3d_tasks::runtime().spawn(async move {
        let answer = match op {
            FleetUp::MatchResult { op_id, result, .. } => {
                let queue_hint = result.mode.clone();
                let r = svc.store.apply_match(op_id.clone(), result, now).wait().await;
                ack(r.map(|r| r.map(|_| ())), op_id, &queue_hint)
            }
            FleetUp::SubmitScore {
                op_id,
                board,
                player,
                score,
                ..
            } => {
                let r = svc
                    .store
                    .submit_score(op_id.clone(), board, player, score, now)
                    .wait()
                    .await;
                ack(r, op_id, "score")
            }
            FleetUp::FetchPlayerData {
                request_id,
                player,
                keys,
            } => {
                let read = match svc.store.get_data(player, keys).wait().await {
                    Some(Ok(entries)) => Some(entries),
                    Some(Err(e)) => {
                        tracing::warn!(%player, error = %e, "reading player data failed");
                        None
                    }
                    None => None,
                };
                let failed = read.is_none();
                Some(FleetDown::PlayerData {
                    request_id,
                    player,
                    entries: read.unwrap_or_default(),
                    failed,
                })
            }
            _ => None,
        };
        if let Some(msg) = answer {
            svc.send_fleet(&server, msg);
        }
    });
}

fn ack(result: Option<Result<(), store::StoreError>>, op_id: String, what: &str) -> Option<FleetDown> {
    match result {
        Some(Ok(())) => Some(FleetDown::Ack { op_id }),
        // Permanent errors (bad version, unknown player) are acked so the op does not loop
        // forever; transient DB failures are retried by the game server.
        Some(Err(store::StoreError::Db(e))) => {
            tracing::error!(%op_id, error = %e, kind = what, "applying game-server op failed; will retry");
            None
        }
        Some(Err(e)) => {
            tracing::warn!(%op_id, error = %e, kind = what, "game-server op rejected");
            Some(FleetDown::Ack { op_id })
        }
        None => None,
    }
}

pub(super) fn run_matchmaking(svc: &Arc<PlayerService>, now: i64) {
    let queues = svc.matchmaker.lock().queue_names();
    // Backfill queues fill open rooms first.
    for q in &queues {
        let Some(cfg) = svc.matchmaker.lock().queue_config(q).cloned() else {
            continue;
        };
        if !cfg.backfill {
            continue;
        }
        // Not in the head of the loop: the lock would be held for all of it, and the loop takes it again.
        let waiting = {
            let matchmaker = svc.matchmaker.lock();
            let mut waiting = matchmaker.searching(q);
            waiting.retain(|e| matchmaker.awaited(&e.ticket, now));
            waiting
        };
        // The builds that no open room takes. Another build, as during a rolling update, may have rooms with a seat for
        // a search behind theirs.
        let mut without_room = Vec::new();
        for entry in waiting {
            if without_room.contains(&entry.build) {
                continue;
            }
            let room = svc
                .fleet
                .lock()
                .open_room_for(&cfg.mode, &entry.build, 1, now, svc.ticket_reserve_ms());
            let Some((server, spec)) = room else {
                without_room.push(entry.build);
                continue;
            };
            let a = svc.issue_ticket(
                entry.player,
                &entry.display_name,
                &server,
                &spec,
                None,
                serde_json::json!({ "rating": entry.rating }),
            );
            svc.matchmaker.lock().assign_direct(&entry.ticket, a, now);
            svc.metrics
                .mm_wait(q, now.saturating_sub(entry.enqueued_ms) as f64 / 1000.0);
        }
    }
    let formed = svc.matchmaker.lock().tick(now);
    for m in formed {
        let seats = m.players().count() as u32;
        let cfg = svc
            .matchmaker
            .lock()
            .queue_config(&m.queue)
            .cloned()
            .unwrap_or_default();
        let capacity = cfg.teams.saturating_mul(cfg.team_size).max(seats as u16);
        let teams: Vec<Vec<PlayerId>> = m.teams.iter().map(|t| t.iter().map(|e| e.player).collect()).collect();
        let match_id = MatchId(u64::from_le_bytes(crate::security::random_bytes::<8>()));
        // Matched players share one build (the matchmaker groups by it).
        let build = m.players().next().map(|(_, e)| e.build.clone()).unwrap_or_default();
        let Some((server, spec)) = svc.allocate_room_for(
            &m.region,
            &m.mode,
            capacity,
            seats,
            teams,
            Some(match_id),
            cfg.params.clone(),
            &build,
        ) else {
            tracing::warn!(queue = %m.queue, "no game server capacity; requeueing");
            svc.matchmaker.lock().requeue(m, now);
            continue;
        };
        svc.metrics.match_formed(&m.queue);
        for (team, e) in m.players() {
            let a = svc.issue_ticket(
                e.player,
                &e.display_name,
                &server,
                &spec,
                Some(team),
                serde_json::json!({ "rating": e.rating }),
            );
            svc.metrics
                .mm_wait(&m.queue, now.saturating_sub(e.enqueued_ms) as f64 / 1000.0);
            svc.matchmaker.lock().resolve(&e.ticket, a);
        }
    }
}

pub(super) fn run_lobbies(svc: &Arc<PlayerService>, now: i64) {
    let starting = svc.lobbies.lock().starting();
    for l in starting {
        let seats = l.members.len() as u32;
        let members: Vec<PlayerId> = l.members.iter().map(|m| m.player_id).collect();
        match svc.allocate_room_for(
            "",
            &l.mode,
            l.max_players,
            seats,
            vec![members],
            None,
            BTreeMap::new(),
            &l.build,
        ) {
            Some((server, spec)) => {
                let assignments = l
                    .members
                    .iter()
                    .map(|m| (m.player_id, svc.lobby_ticket(&l.lobby_id, m, &server, &spec)))
                    .collect();
                svc.lobbies.lock().set_assignments(&l.lobby_id, assignments, now);
            }
            None => {
                // No room for it: the start did not count.
                let (host, address) = {
                    let lobbies = svc.lobbies.lock();
                    (lobbies.host_of(&l.lobby_id), lobbies.started_from(&l.lobby_id))
                };
                let mut limits = svc.limits.lock();
                if let Some(host) = host {
                    limits.room_create.refund(&host);
                }
                if let Some(address) = address {
                    limits.lobby_rooms_ip.refund(&address);
                }
                drop(limits);
                svc.lobbies.lock().fail_start(&l.lobby_id, now);
            }
        }
    }
    svc.lobbies.lock().prune(now);
}

pub(super) fn publish_metrics(svc: &Arc<PlayerService>) {
    svc.metrics.set_db_queue_depth(svc.db.queue_depth());
    for ((queue, region), n) in svc.matchmaker.lock().queue_sizes() {
        svc.metrics.queue_size(&queue, &region, n);
    }
    let (states, free) = svc.fleet.lock().census();
    for ((region, state), n) in states {
        svc.metrics.fleet_servers(&region, state, n);
    }
    for (region, seats) in free {
        svc.metrics.free_seats(&region, seats);
    }
}
