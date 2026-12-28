//! Snapshot interpolation for remote entities. The per-component buffers are the jitter buffer.
//!
//! `render_tick = server_estimate − interp_delay` ([`crate::time::InterpClock`]). For each
//! `Interpolate`/`PredictAndInterpolate` component of a non-predicted entity, the client keeps
//! a [`SnapshotBuffer<T>`] and writes `T::interpolate(a, b, frac)` for the bracketing samples.
//! Past the last sample it holds (or extrapolates up to `max_extrapolation`), then freezes.
//! Gap fix: when a sample arrives more than `send_interval` after the previous one and a
//! snapshot received in between did not carry the entity (it was at rest: unchanged values are
//! not sent), a copy of the previous value is inserted at that snapshot's tick so the entity
//! does not slide across the gap. A gap no received snapshot explains — lost datagrams,
//! snapshots the sender skipped — says nothing about rest, so the entity interpolates across it
//! (holding there made every lost snapshot step a moving entity back). Records the server's
//! byte budget held back carry the `DEFERRED` op bit: that gap was motion, so no hold sample is
//! inserted and the entity is drawn `lag` ticks further in the past (its observed update gap),
//! which keeps it between two samples instead of freezing and jumping.

use super::{ConnectionState, NetClient};
use crate::registry::{ClientMode, ReplicationRegistry};
use space3d_core::{SystemCtx, Time};
pub use space3d_replication_schema::snapshot::SnapshotBuffer;

/// The `replication::client_interpolate` system (Update): render clock, interpolation buffers,
/// `Delayed` values, render-timed messages and the predicted visual correction.
pub(crate) fn client_interpolate(ctx: &mut SystemCtx) {
    let now = ctx.resources.init::<crate::time::NetClockHandle>().now();
    let frame_dt = ctx.resources.get::<Time>().map(|t| t.delta).unwrap_or_default();
    let world = &mut *ctx.world;
    let resources = &mut *ctx.resources;
    if !resources.contains::<NetClient>() || !resources.contains::<ReplicationRegistry>() {
        return;
    }
    resources.scope::<NetClient, _>(|res, net| {
        res.scope::<ReplicationRegistry, _>(|res, registry| {
            if !registry.is_frozen() {
                return;
            }
            if matches!(net.state, ConnectionState::Syncing | ConnectionState::Connected)
                && let Some(conn) = net.conn.as_ref()
                && let Some(welcome) = conn.welcome.as_ref()
                && let Some(est) = conn.clock.estimate(now)
            {
                let hz = f64::from(welcome.tick_hz.max(1));
                // Snapshots describe the server as it was one trip ago: the jitter-buffer delay
                // is applied to the newest tick that can have arrived, not to the server's now.
                // Stall-resistant RTT / jitter: a head-of-line stall must not pull the render
                // clock back or balloon the delay.
                let rtt = conn.clock.path_rtt().unwrap_or_else(|| conn.rtt.srtt());
                let arrived = est - rtt.as_secs_f64() / 2.0 * hz;
                let render = net
                    .interp
                    .update(frame_dt, arrived, conn.clock.jitter(), hz, welcome.send_interval);
                let max_ext = net.interp.max_extrapolation_ticks(hz);
                for entry in registry.components() {
                    match entry.mode {
                        ClientMode::Interpolate | ClientMode::PredictAndInterpolate => {
                            entry
                                .ops
                                .interpolate_all(world, render, max_ext, net.last_snapshot_tick)
                        }
                        ClientMode::Delayed => entry.ops.release_delayed_all(world, render),
                        _ => {}
                    }
                }
                if !net.timed_messages.is_empty() {
                    let mut keep = Vec::new();
                    for (tick, kind, body) in std::mem::take(&mut net.timed_messages) {
                        if f64::from(tick.0) <= render {
                            if let Some(m) = registry.message(kind)
                                && let Err(e) = m.ops.deliver_from_server(res, &body, tick)
                            {
                                tracing::warn!(%e, message = m.name, "bad message from server");
                            }
                        } else {
                            keep.push((tick, kind, body));
                        }
                    }
                    net.timed_messages = keep;
                }
                net.stats.interp_delay_ticks = net.interp.delay_ticks() as f32;
            }
            super::prediction::apply_visual_offsets(world, frame_dt, net.config.prediction.smoothing_half_life);
        });
    });
}
