//! Room commands and the removal of deleted accounts before simulation, then checkpoint, presence
//! and shutdown work after each tick.

use super::{
    Closing, Handoff, MoveNotice, PlayerDataLoaded, RoomContext, RoomControl, RoomRequest, RoomRuntime,
    delete_checkpoint_after, moving_refusal,
};
use crate::gs::fleet::{DataWrite, FleetUp, OpOrigin};
use crate::gs::rooms::{RoomCommand, RoomDetail, RoomPhase, RoomStatus, RoomTick};
use space3d_core::{Events, SystemCtx};
use space3d_replication::protocol::control::Notice;
use space3d_replication::protocol::handshake::DisconnectCode;
use space3d_replication::server::{NetServer, PlayerJoined, PlayerLeft, PlayerResumed, SlotState};
use space3d_replication::{PlayerId, Replicated, Target};

pub(super) fn room_commands(ctx: &mut SystemCtx) {
    if !ctx.resources.contains::<RoomRuntime>() || !ctx.resources.contains::<NetServer>() {
        return;
    }
    let world = &*ctx.world;
    ctx.resources.scope::<RoomRuntime, _>(|res, rt| {
        while let Ok(cmd) = rt.commands.try_recv() {
            apply_command(world, res, rt, cmd);
        }
        enforce_deletions(res, rt);
    });
}

/// Deleted accounts inside the room, before the game runs this tick: players who (re)joined just
/// now (the gatekeeper may have let one in just before it heard of the deletion, and resumes are
/// verified by the room alone) and, whenever the list changed, everyone holding a slot. A kick
/// command of the deletion may be lost (the command queue is bounded), and a server that was cut
/// off hears of the account only when it registers again.
fn enforce_deletions(res: &mut space3d_core::Resources, rt: &mut RoomRuntime) {
    let mut arrived = Vec::new();
    if let Some(events) = res.get::<Events<PlayerJoined>>() {
        arrived.extend(rt.checked_joined.read(events).map(|e| e.identity.player));
    }
    if let Some(events) = res.get::<Events<PlayerResumed>>() {
        arrived.extend(rt.checked_resumed.read(events).map(|e| e.player));
    }
    let generation = rt.env.deleted.generation();
    let net = res.expect_mut::<NetServer>();
    let check: Vec<PlayerId> = if generation != rt.deleted_seen {
        rt.deleted_seen = generation;
        net.clients().iter().map(|c| c.identity.player).collect()
    } else {
        arrived
    };
    if check.is_empty() {
        return;
    }
    let now = rt.env.unix.now_ms();
    for player in check {
        if rt.env.deleted.refuses(player, now) {
            net.kick(player, DisconnectCode::Kicked, "account deleted", false);
            tracing::info!(event = "deletion_enforced", room = %rt.spec.room_id, %player, "deleted account removed from room");
        }
    }
}

fn apply_command(
    world: &space3d_core::World,
    res: &mut space3d_core::Resources,
    rt: &mut RoomRuntime,
    cmd: RoomCommand,
) {
    match cmd {
        RoomCommand::Kick { player, reason } => {
            // Sent to every room of the server (a player may hold slots in several rooms).
            // Counted in `space3d_disconnects_total{reason="kicked"}` from the room stats.
            let net = res.expect_mut::<NetServer>();
            if net.clients().iter().any(|c| c.identity.player == player) {
                net.kick(player, DisconnectCode::Kicked, &reason, false);
                tracing::info!(event = "kick", room = %rt.spec.room_id, %player, %reason, "player kicked");
            }
        }
        RoomCommand::Broadcast { text, level } => {
            res.expect_mut::<NetServer>()
                .notice(Target::All, Notice::Text { level, text });
        }
        RoomCommand::Close { reason } => {
            rt.closing.get_or_insert(Closing::Close(reason));
        }
        RoomCommand::Shutdown => {
            // A superseded copy closes as such (nothing uploaded; the live copy owns the room). A room that already
            // sent its players away to close finishes that close.
            if !rt.emptied && !matches!(rt.closing, Some(Closing::Shutdown { .. } | Closing::Superseded)) {
                rt.closing = Some(Closing::Shutdown { waited: 0 });
                rt.request_checkpoint();
                if rt.env.checkpoints.enabled() {
                    // It closes restorable: its players' rejoin restores it elsewhere.
                    rt.announce_move();
                }
            }
        }
        RoomCommand::MoveAcked => {
            if rt.awaiting_move_ack() {
                rt.move_notice = MoveNotice::Done;
            }
        }
        RoomCommand::Drain { deadline } => {
            let in_ms = deadline.as_millis().min(u128::from(u32::MAX)) as u32;
            if let Some(ctx) = res.get_mut::<RoomContext>() {
                ctx.drain_deadline_ms = Some(rt.env.unix.now_ms() + i64::from(in_ms));
            }
            let net = res.expect_mut::<NetServer>();
            let moves = rt.spec.persistent && rt.env.checkpoints.enabled();
            if moves {
                // A ticket the player service issued before it heard of the drain: the player
                // is to ask again (the player service holds the request until the room moved,
                // then places them in it) — `RoomClosed` would read as "gone for good", and
                // they would open a second copy of the world elsewhere.
                net.refuse_joins(moving_refusal());
            } else {
                net.set_joinable(false);
            }
            net.notice(Target::All, Notice::ShuttingDown { in_ms });
            if moves && rt.handoff == Handoff::None {
                // Persistent worlds move: once the player service acknowledged the move, the
                // room freezes (see `freeze_for_handoff`) and closes when its freeze capture is
                // stored; its players' rejoin then restores it on another server from exactly
                // that state.
                net.notice(Target::All, Notice::Reconnect);
                rt.handoff = Handoff::Freeze;
                rt.announce_move();
            }
            rt.set_phase(RoomPhase::Ending);
        }
        RoomCommand::Superseded => {
            rt.want_checkpoint = false;
            rt.queued_upload = None;
            rt.closing = Some(Closing::Superseded);
        }
        RoomCommand::Checkpoint => rt.request_checkpoint(),
        RoomCommand::SetJoinable(yes) => {
            res.expect_mut::<NetServer>().set_joinable(yes);
            rt.ticks_since_status = u32::MAX / 2;
        }
        RoomCommand::Inspect(reply) => {
            let net = res.expect::<NetServer>();
            let players = net
                .clients()
                .into_iter()
                .map(|c| {
                    let stats = net.stats(c.client).unwrap_or_default();
                    (
                        c.identity.player,
                        c.identity.display_name.clone(),
                        stats.rtt.as_secs_f32() * 1000.0,
                        stats.bytes_out_per_sec,
                        slot_label(c.state).to_owned(),
                    )
                })
                .collect();
            let entities = world.query::<&Replicated>().iter().count() as u32;
            let _ = reply.send(RoomDetail {
                status: rt.status.lock().clone(),
                players,
                entities,
            });
        }
        RoomCommand::PlayerData {
            player,
            keys,
            entries,
            failed,
        } => {
            res.init::<Events<PlayerDataLoaded>>().send(PlayerDataLoaded {
                player,
                keys,
                entries,
                failed,
            });
        }
    }
}

fn slot_label(state: SlotState) -> &'static str {
    match state {
        SlotState::Syncing => "syncing",
        SlotState::Connected => "connected",
        SlotState::Disconnected { .. } => "disconnected",
    }
}

pub(super) fn room_ops(ctx: &mut SystemCtx) {
    if !ctx.resources.contains::<RoomRuntime>() || !ctx.resources.contains::<NetServer>() {
        return;
    }
    ctx.resources.scope::<RoomRuntime, _>(|res, rt| {
        if rt.phase == RoomPhase::Closed {
            return;
        }
        forward_requests(res, rt);
        let arrived = presence(res, rt);
        enforce_bans(res, rt, arrived);
        if let MoveNotice::Sent { waited } = rt.move_notice {
            if waited >= rt.move_ack_wait_ticks {
                tracing::warn!(room = %rt.spec.room_id, "the player service did not acknowledge the move in time; sending the clients away anyway");
                rt.move_notice = MoveNotice::Done;
            } else {
                rt.move_notice = MoveNotice::Sent { waited: waited + 1 };
            }
        }
        if rt.handoff == Handoff::Freeze && !rt.awaiting_move_ack() {
            freeze_for_handoff(res, rt);
        }
        rt.poll_upload();
        if matches!(rt.handoff, Handoff::Frozen { .. })
            && rt.handoff_pending()
            && !rt.uploading()
            && !rt.want_checkpoint
        {
            // Retry the freeze capture itself (a new capture would miss the players' pawns
            // once the game handled their departure) — for as long as the process runs: the
            // room is not reported restorable before that capture is stored.
            rt.upload_retry_in = rt.upload_retry_in.saturating_sub(1);
            if rt.upload_retry_in == 0 {
                match rt.freeze_capture() {
                    Some(cp) => rt.start_upload(cp),
                    // The freeze capture itself failed: take it again.
                    None => rt.want_checkpoint = true,
                }
            }
        }
        if rt.closing.is_none() && matches!(rt.handoff, Handoff::Frozen { .. }) && !rt.handoff_pending() {
            rt.closing = Some(Closing::Handoff);
        }
        if rt.env.checkpoints.enabled() {
            rt.ticks_since_checkpoint = rt.ticks_since_checkpoint.saturating_add(1);
            if rt.ticks_since_checkpoint >= rt.checkpoint_every {
                rt.request_checkpoint();
            }
        }
        // Empty-room TTL (the TTL also covers the time for ticket holders to arrive).
        let slots = res.expect::<NetServer>().clients().len();
        if slots == 0 && !rt.spec.persistent {
            rt.empty_ticks = rt.empty_ticks.saturating_add(1);
            if rt.empty_ticks >= rt.empty_ttl_ticks && rt.closing.is_none() {
                rt.closing = Some(Closing::Close("empty".into()));
            }
        } else {
            rt.empty_ticks = 0;
        }
        close_if_requested(res, rt);
        rt.ticks_since_status = rt.ticks_since_status.saturating_add(1);
        if rt.ticks_since_status >= rt.ticks_per_second || rt.phase == RoomPhase::Closed {
            rt.ticks_since_status = 0;
            publish_status(res, rt);
        }
    });
}

fn forward_requests(res: &mut space3d_core::Resources, rt: &mut RoomRuntime) {
    let mut asked = res.expect_mut::<RoomControl>().take();
    if rt.emptied {
        // The players left because the room closes (see [`RoomControl::end_match`]).
        asked.retain(|req| {
            let result = matches!(req, RoomRequest::EndMatch(_));
            if result {
                tracing::info!(room = %rt.spec.room_id, "match result of a closing room ignored");
            }
            !result
        });
    }
    let mut requests = std::mem::take(&mut rt.unsent);
    requests.append(&mut asked);
    if requests.is_empty() {
        return;
    }
    // This tick's point in the room's history: a checkpoint captured after this tick includes
    // whatever led to these requests.
    let origin = Some(OpOrigin {
        room_id: rt.spec.room_id,
        at: RoomTick {
            epoch: rt.epoch,
            tick: res.expect::<NetServer>().tick().0,
        },
    });
    for req in requests {
        // Once one found no room, those after it wait behind it: of two saves of a key, the later one is to stay.
        if !rt.unsent.is_empty() {
            rt.unsent.push(req);
            continue;
        }
        let pushed = match &req {
            RoomRequest::EndMatch(result) => {
                // One result per match, whichever server reports it (a room restored elsewhere
                // may end the same match again; the player service applies the first).
                let msg = FleetUp::MatchResult {
                    op_id: format!("{}:match:{}", result.room_id, result.match_id),
                    result: result.clone(),
                    origin,
                };
                let ok = rt.env.outbox.push(msg).is_ok();
                if ok {
                    res.expect_mut::<NetServer>().notice(Target::All, Notice::MatchEnded);
                    rt.set_phase(RoomPhase::Ending);
                }
                ok
            }
            RoomRequest::WritePlayerData { player, key, value } => {
                let op_id = rt.next_op_id();
                rt.env
                    .outbox
                    .push(FleetUp::PlayerDataWrite {
                        op_id,
                        player: *player,
                        writes: vec![DataWrite {
                            key: key.clone(),
                            value: value.clone(),
                            expected_version: None,
                        }],
                        origin,
                    })
                    .is_ok()
            }
            RoomRequest::SubmitScore { board, player, score } => {
                let op_id = rt.next_op_id();
                rt.env
                    .outbox
                    .push(FleetUp::SubmitScore {
                        op_id,
                        board: board.clone(),
                        player: *player,
                        score: *score,
                        origin,
                    })
                    .is_ok()
            }
            RoomRequest::LoadPlayerData { player, keys } => {
                rt.uplink(FleetUp::FetchPlayerData {
                    request_id: 0,
                    player: *player,
                    keys: keys.clone(),
                });
                true
            }
            RoomRequest::Checkpoint => {
                rt.request_checkpoint();
                true
            }
            RoomRequest::Close(reason) if rt.handoff != Handoff::None => {
                // Game code closing a room whose players the handoff just moved out (e.g. "last
                // player left") would delete the checkpoint that carries the world over.
                tracing::debug!(room = %rt.spec.room_id, %reason, "close request ignored during a handoff");
                true
            }
            RoomRequest::Close(reason) => {
                rt.closing.get_or_insert(Closing::Close(reason.clone()));
                true
            }
        };
        // (A closed outbox never takes it: there is nothing to wait for.)
        if !pushed && !rt.env.outbox.is_closed() {
            rt.unsent.push(req);
        }
    }
    if !rt.unsent.is_empty() {
        tracing::warn!(room = %rt.spec.room_id, n = rt.unsent.len(), "outbox full; retrying next tick");
    }
}

/// Freeze a draining persistent room for its handoff (end of the first tick after the player
/// service acknowledged the move, after this tick's snapshot went out): its clients are
/// disconnected (`Disconnect(ServerShutdown)`, "rejoin"), so from here on nobody can change or
/// observe it, and the capture taken right after this tick holds everything its players saw.
/// The player service already holds their rejoins (it acknowledged `FleetUp::RoomMoving`) until
/// that capture is stored and the room closes (`RoomClosed { restorable }`). Keeping the room
/// playable during the upload lost every change made in that window: the restore used the
/// earlier capture.
fn freeze_for_handoff(res: &mut space3d_core::Resources, rt: &mut RoomRuntime) {
    res.expect_mut::<NetServer>().disconnect_all(
        DisconnectCode::ServerShutdown,
        "room moved to another server; rejoin",
        false,
    );
    rt.want_checkpoint = true;
    rt.queued_upload = None;
    rt.handoff = Handoff::Frozen { capture: None };
    tracing::info!(room = %rt.spec.room_id, "room frozen for a handoff; storing its final checkpoint");
}

/// Players who joined or resumed this tick (the ban check looks at them).
fn presence(res: &mut space3d_core::Resources, rt: &mut RoomRuntime) -> Vec<PlayerId> {
    let mut joined = Vec::new();
    if let Some(events) = res.get::<Events<PlayerJoined>>() {
        joined.extend(rt.joined.read(events).map(|e| e.identity.player));
    }
    let mut arrived = joined.clone();
    if let Some(events) = res.get::<Events<PlayerResumed>>() {
        arrived.extend(rt.resumed.read(events).map(|e| e.player));
    }
    let mut left = Vec::new();
    if let Some(events) = res.get::<Events<PlayerLeft>>() {
        left.extend(rt.left.read(events).map(|e| e.player));
    }
    let room_id = rt.spec.room_id;
    for player in joined {
        rt.uplink(FleetUp::PlayerJoined { room_id, player });
        if rt.phase == RoomPhase::Waiting {
            rt.set_phase(RoomPhase::Running);
        }
    }
    // A frozen room's players are in transit to its next server, not leaving it.
    if rt.handoff == Handoff::None {
        for player in left {
            rt.uplink(FleetUp::PlayerLeft { room_id, player });
        }
    }
    arrived
}

/// Account bans inside the room: players who (re)joined this tick — tickets are checked by the
/// gatekeeper, but resumes and supersedes are verified by the room alone — and, whenever the
/// ban list changed, everyone holding a slot (a ban reaches every room the player is in).
fn enforce_bans(res: &mut space3d_core::Resources, rt: &mut RoomRuntime, arrived: Vec<PlayerId>) {
    let Some(bans) = rt.env.bans.clone() else {
        return;
    };
    let generation = bans.generation();
    let net = res.expect_mut::<NetServer>();
    let check: Vec<PlayerId> = if generation != rt.bans_seen {
        rt.bans_seen = generation;
        net.clients().iter().map(|c| c.identity.player).collect()
    } else {
        arrived
    };
    if check.is_empty() {
        return;
    }
    let now = rt.env.unix.now_ms();
    for player in check {
        if let Some(ban) = bans.player(player, now) {
            net.kick(player, DisconnectCode::Banned, &ban.reason, false);
            tracing::info!(event = "ban_enforced", room = %rt.spec.room_id, %player, "banned player removed from room");
        }
    }
}

/// Seconds a shutting-down room waits for its final checkpoint upload.
const SHUTDOWN_UPLOAD_WAIT_S: u32 = 15;

fn close_if_requested(res: &mut space3d_core::Resources, rt: &mut RoomRuntime) {
    let Some(closing) = rt.closing.clone() else {
        return;
    };
    // What the outbox had no room for would be lost with the room: it closes once all of that went.
    if !rt.unsent.is_empty() {
        return;
    }
    // Closed by the game, an admin or a shutdown: not one that goes on as another copy.
    let ends = matches!(closing, Closing::Close(_) | Closing::Shutdown { .. });
    // `keep_checkpoint`: the stored checkpoint stays and the player service keeps the room
    // restorable (players' rejoin restores it on another server).
    let (code, reason, keep_checkpoint) = match closing {
        Closing::Close(reason) => (DisconnectCode::RoomClosed, reason, false),
        Closing::Shutdown { .. } if rt.handoff_pending() => {
            // A frozen room closes only once its freeze capture is stored: reporting it
            // restorable earlier would let a rejoin restore an older checkpoint (everything
            // since lost). It keeps retrying until then; if the process stops first, the
            // capture goes to the local rescue store ([`stop_hosted`]) and the room counts as
            // lost with its server.
            return;
        }
        Closing::Shutdown { waited } => {
            let unstored = rt.env.checkpoints.enabled() && !rt.final_capture_stored();
            let busy = rt.want_checkpoint || rt.uploading() || unstored;
            // The clients go once the player service holds their rejoins (bounded by
            // `MOVE_ACK_WAIT`), and the final capture is stored (bounded).
            if (busy && waited < SHUTDOWN_UPLOAD_WAIT_S * rt.ticks_per_second) || rt.awaiting_move_ack() {
                if unstored && !rt.want_checkpoint && !rt.uploading() {
                    // Its upload failed: try again every second (a room reports itself
                    // restorable once its final state is stored; after the wait, the capture
                    // goes to the local rescue store below).
                    rt.upload_retry_in = rt.upload_retry_in.saturating_sub(1);
                    if rt.upload_retry_in == 0 {
                        rt.upload_retry_in = rt.ticks_per_second;
                        match rt.last_checkpoint.clone() {
                            Some(cp) => rt.start_upload(cp),
                            None => rt.request_checkpoint(),
                        }
                    }
                }
                rt.closing = Some(Closing::Shutdown { waited: waited + 1 });
                return;
            }
            if busy {
                rescue_unstored(rt);
            }
            (DisconnectCode::ServerShutdown, "server shutting down".to_owned(), true)
        }
        Closing::Handoff | Closing::Superseded => (
            DisconnectCode::ServerShutdown,
            "room moved to another server; rejoin".to_owned(),
            true,
        ),
    };
    let restorable = keep_checkpoint && rt.env.checkpoints.enabled();
    let net = res.expect_mut::<NetServer>();
    let had_players = !net.clients().is_empty();
    net.disconnect_all(code, &reason, false);
    // A room that nothing restores closes a tick after its players left it, so that its game hears of each leave
    // (`PlayerLeft`) and what it then saves is sent. Once: a game may put a bot where a player was.
    if ends && !restorable && had_players && !rt.emptied {
        net.set_joinable(false);
        rt.emptied = true;
        return;
    }
    if !keep_checkpoint && rt.env.checkpoints.enabled() {
        // Delete after the uploads in flight settle (a later upload would resurrect the row, so
        // none is captured after this tick either), and only this copy's checkpoint (or an older
        // one).
        rt.want_checkpoint = false;
        let uploads = rt.take_uploads();
        delete_checkpoint_after(&rt.env, rt.spec.room_id, rt.epoch, uploads);
    }
    rt.uplink(FleetUp::RoomClosed {
        room_id: rt.spec.room_id,
        reason: reason.clone(),
        restorable,
    });
    tracing::info!(room = %rt.spec.room_id, %reason, "room closed");
    rt.phase = RoomPhase::Closed;
}

/// A shutting-down room gave up waiting for its final upload: keep its newest capture in the
/// local rescue store (uploaded on the next start) rather than only in memory.
fn rescue_unstored(rt: &RoomRuntime) {
    let (Some(store), Some(cp)) = (rt.env.rescue.clone(), rt.last_checkpoint.as_ref()) else {
        return;
    };
    if rt.uploaded_ms.is_some_and(|saved| saved >= cp.saved_ms) {
        return;
    }
    tracing::warn!(room = %cp.room_id, tick = cp.state.tick.0, "final checkpoint not confirmed by the store; kept in the local rescue store");
    let (room, cp) = (cp.room_id, cp.clone());
    drop(space3d_tasks::spawn(async move {
        let Some(bytes) = space3d_tasks::spawn_compute(move || cp.to_bytes()).wait().await else {
            return;
        };
        if let Some(Err(e)) = store.put(room, bytes).wait().await {
            tracing::error!(%room, error = %e, "rescue checkpoint write failed");
        }
    }));
}

fn publish_status(res: &mut space3d_core::Resources, rt: &mut RoomRuntime) {
    let net = res.expect::<NetServer>();
    let clients = net.clients();
    let disconnected = clients
        .iter()
        .filter(|c| matches!(c.state, SlotState::Disconnected { .. }))
        .count();
    let stats = net.room_stats().clone();
    let prev = std::mem::replace(&mut rt.prev_stats, stats.clone());
    let m = &rt.env.metrics;
    let reg = &m.registry;
    let delta = |a: u64, b: u64| a.saturating_sub(b);
    reg.counter(
        "space3d_bytes_total",
        "Bytes by direction.",
        &[("dir", "out"), ("channel", "all")],
    )
    .inc_by(delta(stats.bytes_out, prev.bytes_out));
    reg.counter(
        "space3d_bytes_total",
        "Bytes by direction.",
        &[("dir", "in"), ("channel", "all")],
    )
    .inc_by(delta(stats.bytes_in, prev.bytes_in));
    reg.counter("space3d_packets_total", "Packets by direction.", &[("dir", "out")])
        .inc_by(delta(stats.packets_out, prev.packets_out));
    reg.counter("space3d_packets_total", "Packets by direction.", &[("dir", "in")])
        .inc_by(delta(stats.packets_in, prev.packets_in));
    for (result, now, before) in [
        ("ok", stats.inputs_ok, prev.inputs_ok),
        ("late", stats.inputs_late, prev.inputs_late),
        ("missing", stats.inputs_missing, prev.inputs_missing),
        ("invalid", stats.inputs_invalid, prev.inputs_invalid),
    ] {
        reg.counter("space3d_input_total", "Inputs by result.", &[("result", result)])
            .inc_by(delta(now, before));
    }
    reg.counter("space3d_strikes_total", "Protocol strikes.", &[])
        .inc_by(delta(stats.strikes, prev.strikes));
    for code in DisconnectCode::ALL {
        let n = delta(stats.disconnects_with(code), prev.disconnects_with(code));
        if n > 0 {
            m.disconnects(code.label(), n);
        }
    }
    let lost = delta(stats.links_lost, prev.links_lost);
    if lost > 0 {
        m.disconnects("link_lost", lost);
    }
    for (kind, now, before) in [
        ("packets", stats.rate_limited_packets, prev.rate_limited_packets),
        ("messages", stats.rate_limited_messages, prev.rate_limited_messages),
    ] {
        let n = delta(now, before);
        if n > 0 {
            m.rate_limited_by(kind, n);
        }
    }
    m.snapshots_skipped("backlog", delta(stats.snapshots_skipped, prev.snapshots_skipped));
    let sent = delta(stats.snapshots_sent, prev.snapshots_sent);
    if sent > 0 {
        m.snapshot_bytes
            .observe(delta(stats.snapshot_bytes, prev.snapshot_bytes) as f64 / sent as f64);
    }
    for c in &clients {
        if let Some(s) = net.stats(c.client)
            && !s.rtt.is_zero()
        {
            m.rtt_seconds.observe_duration(s.rtt);
        }
    }
    let mut status = rt.status.lock();
    *status = RoomStatus {
        room_id: rt.spec.room_id,
        mode: rt.spec.mode.clone(),
        phase: rt.phase,
        players: (clients.len() - disconnected) as u16,
        max_players: rt.spec.max_players,
        joinable: net.is_joinable() && rt.phase != RoomPhase::Closed,
        tick: net.tick().0,
        tick_p99_us: status.tick_p99_us,
        bytes_out_per_sec: delta(stats.bytes_out, prev.bytes_out),
        created_ms: rt.created_ms,
        disconnected: disconnected as u16,
        player_ids: clients.iter().map(|c| c.identity.player).collect(),
        persistent: rt.spec.persistent,
        abandon_on_loss: rt.env.game.recovery_policy(&rt.spec) == crate::game::RecoveryPolicy::Abandon,
        origin: rt.origin,
        moves_on_drain: rt.spec.persistent && rt.env.checkpoints.enabled(),
    };
}
