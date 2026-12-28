//! A room driven by frame time (a listen server, or a test) runs as many ticks in an update as
//! the frame was long: none, one or several. Nothing that is sent "every n ticks" may depend on
//! which ticks the updates end on, and nothing that is simulated on how many an update ran.

use crate::bounds::Cheat;
use crate::game::{Protocol, Rules};
use serde::{Deserialize, Serialize};
use space3d_core::prelude::*;
use space3d_replication::harness::{ClientHandle, ClientSpec, HarnessConfig, NetHarness};
use space3d_replication::prelude::*;
use std::sync::atomic::Ordering;

/// Counted up by the test, but looked at only every 10 ticks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Beacon(u32);

struct Beacons;

impl Plugin for Beacons {
    fn build(&self, app: &mut App) {
        app.replicate_with::<Beacon>("frames.beacon", ComponentRule::serde().send(SendRule::Interval(10)));
    }
}

/// A room that ticks at `hz` from tick `first` and is updated every 1/60 s, so each update runs
/// `hz / 60` ticks, with one player who has joined and synced.
fn room(hz: f64, first: Tick) -> (NetHarness, ClientHandle) {
    let mut h = NetHarness::new(HarnessConfig::default(), |app| {
        app.resources.expect_mut::<TickRate>().hz = hz;
        app.resources.expect_mut::<NetServer>().set_tick(first);
        app.add_plugin(Protocol).add_plugin(Beacons).add_plugin(Rules);
    });
    let c = h.add_client(ClientSpec::named("alice"), |app| {
        app.add_plugin(Protocol).add_plugin(Beacons);
    });
    assert!(h.run_until(300, |h| h.client_net(c).is_connected()), "never synced");
    (h, c)
}

#[test]
fn snapshots_keep_arriving_when_every_update_runs_two_ticks_from_an_odd_one() {
    // Every update ends on an odd tick: no collection is on a multiple of `send_interval` (2).
    let (mut h, c) = room(120.0, Tick(1));
    let mut newest = h.client_net(c).last_snapshot_tick();
    let mut arrived = 0;
    for _ in 0..120 {
        let before = h.server_net().tick();
        h.step();
        let now = h.server_net().tick();
        assert_eq!((now.since(before), now.0 % 2), (2, 1));
        let tick = h.client_net(c).last_snapshot_tick();
        arrived += u32::from(tick > newest);
        newest = tick;
    }
    assert!(arrived >= 115, "{arrived} new snapshots from 120 updates");
    h.assert_converged(c).unwrap();
}

/// Moves every pawn at 2 m/s: 16.7 mm a tick at 120 Hz, which the codec's millimetres round.
fn drift(ctx: &mut SystemCtx) {
    let dt = ctx.resources.expect::<SimTime>().dt_secs();
    for t in ctx.world.query_mut::<&mut Transform>().with::<&Simulated>() {
        t.translation.z += 2.0 * dt;
    }
}

#[test]
fn a_predicting_player_is_not_corrected_when_every_update_runs_two_ticks() {
    // The client rounds its prediction after every tick: so must the room, within an update too.
    let (mut h, c) = room(120.0, Tick::ZERO);
    h.server_mut().add_sim_system("frames::drift", drift);
    h.client_mut(c).add_sim_system("frames::drift", drift);
    h.step_ticks(120);
    let corrected = h.client_net(c).stats().rollbacks;
    h.step_ticks(120);
    assert_eq!(h.client_net(c).stats().rollbacks - corrected, 0);
}

#[test]
fn an_update_that_runs_no_tick_sends_no_snapshot() {
    // A frame rate above the tick rate: every other update runs no tick.
    let (mut h, _) = room(30.0, Tick::ZERO);
    let (sent, from) = (h.server_net().room_stats().snapshots_sent, h.server_net().tick());
    h.step_ticks(240);
    let sent = h.server_net().room_stats().snapshots_sent - sent;
    assert_eq!(h.server_net().tick().since(from), 120);
    // One for every `send_interval` (2) ticks.
    assert!((59..=61).contains(&sent), "{sent} snapshots in 120 ticks");
}

#[test]
fn an_interval_component_arrives_when_no_collection_is_on_a_multiple_of_it() {
    let (mut h, c) = room(120.0, Tick(1));
    let beacon = h.server_mut().world.spawn((Replicated, Beacon(0)));
    let mut seen = None;
    let mut values = 0;
    for _ in 0..100 {
        h.server_mut().world.get::<&mut Beacon>(beacon).unwrap().0 += 1;
        h.step();
        let now = h
            .client_entity(c, beacon)
            .and_then(|e| h.client(c).world.get::<&Beacon>(e).ok().map(|b| b.0));
        values += u32::from(now.is_some() && now != seen);
        seen = now.or(seen);
    }
    // 200 ticks at `Interval(10)`.
    assert!((18..=21).contains(&values), "{values} values in 200 ticks");
}

#[test]
fn a_slowed_client_keeps_its_halved_rate_when_every_update_runs_four_ticks() {
    let mut c = Cheat::join();
    // From here every update runs four ticks and ends where `tick / send_interval` is odd.
    while c.net().tick().0 % 4 != 2 {
        c.tick();
    }
    let limit = c.net().config().backlog_skip_bytes;
    c.link.backlog.store(limit + 1, Ordering::Relaxed);
    c.frame(4);
    assert_eq!(c.net().room_stats().snapshots_skipped, 1);
    // The link drains to three quarters of the limit: the rate stays halved, at one snapshot
    // for every four ticks.
    c.link.backlog.store(limit / 4 * 3, Ordering::Relaxed);
    let sent = c.net().room_stats().snapshots_sent;
    for _ in 0..20 {
        c.frame(4);
    }
    assert_eq!(c.net().room_stats().snapshots_sent - sent, 20);
}
