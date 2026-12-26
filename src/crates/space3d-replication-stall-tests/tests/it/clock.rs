//! The client's estimate of the server tick when the server, or only the network, stalls.

use space3d_replication::Tick;
use space3d_replication::protocol::control::Pong;
use space3d_replication::time::ServerClock;
use std::time::Duration;

const HZ: f64 = 60.0;

/// The pong to a ping sent at `sent_ms`, answered when the server was at `tick`, received
/// `rtt_ms` after the ping left.
fn pong(clock: &mut ServerClock, sent_ms: u64, rtt_ms: u64, tick: f64) {
    let pong = Pong {
        id: 0,
        client_time_us: sent_ms * 1000,
        server_tick: Tick(tick as u32),
        tick_frac: (tick.fract() * 65_536.0) as u16,
        hold_us: 0,
    };
    clock.on_pong(&pong, Duration::from_millis(sent_ms + rtt_ms));
}

/// Where a server that never stalled is at `ms`.
fn on_time(ms: u64) -> f64 {
    1_000.0 + ms as f64 * HZ / 1000.0
}

/// Four seconds of pongs, 80 ms round trips.
fn synced() -> ServerClock {
    let mut clock = ServerClock::new(HZ);
    for sent in (0..4_000).step_by(250) {
        pong(&mut clock, sent, 80, on_time(sent + 40));
    }
    assert!(!clock.take_fell_behind());
    clock
}

fn error(clock: &ServerClock, ms: u64, truth: f64) -> f64 {
    clock.estimate(Duration::from_millis(ms)).unwrap() - truth
}

#[test]
fn one_pong_after_a_server_stall_sets_the_estimate_right() {
    let mut clock = synced();
    // The server lost three seconds (180 ticks); this ping left after it was back.
    pong(&mut clock, 7_000, 80, on_time(7_040) - 180.0);
    assert!(clock.take_fell_behind());
    let off = error(&clock, 7_080, on_time(7_080) - 180.0);
    assert!(off.abs() < 1.0, "{off:.1} ticks off");
    assert!(!clock.take_fell_behind(), "told once");
    let rtt = clock.path_rtt().unwrap();
    assert!(rtt <= Duration::from_millis(80), "the path did not change: {rtt:?}");
}

#[test]
fn a_network_stall_is_not_taken_for_a_server_stall() {
    // Downlink: pongs of a server on time, held up for 900 ms and delivered together.
    let mut clock = synced();
    for (sent, rtt) in [(4_000, 980), (4_250, 730), (4_500, 480), (4_750, 230)] {
        pong(&mut clock, sent, rtt, on_time(sent + 40));
    }
    // Uplink: the pings are held up and answered together.
    for (sent, rtt) in [(5_000, 940), (5_250, 690), (5_500, 440), (5_750, 190)] {
        pong(&mut clock, sent, rtt, on_time(5_900));
    }
    assert!(!clock.take_fell_behind());
    let off = error(&clock, 6_000, on_time(6_000));
    assert!(off.abs() < 1.5, "{off:.1} ticks off");
}
