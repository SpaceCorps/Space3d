//! Honest players of a server that stalls: never struck or kicked, nothing they sent is thrown
//! away by the rate limits, and soon back in step.

use crate::game::{Fire, Move, Protocol, Room, Rules};
use space3d_core::prelude::*;
use space3d_replication::Controlled;
use space3d_replication::harness::{ClientHandle, ClientSpec, HarnessConfig, NetHarness};
use space3d_replication::prelude::*;
use space3d_replication::transport::conditioner::{LinkConditions, LinkProfile, Semantics};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// `(tick, resimulating, x)` of every simulation step of a client's own pawn.
type Steps = Arc<Mutex<Vec<(u32, bool, f32)>>>;

struct Player {
    handle: ClientHandle,
    steps: Steps,
    /// Commands sent so far.
    fired: u32,
}

struct Game {
    h: NetHarness,
    players: Vec<Player>,
    /// Server `x` of each player's pawn, by server tick.
    server_x: Vec<HashMap<u32, f32>>,
    frame: u32,
}

impl Game {
    fn new(seed: u64, semantics: Semantics) -> Self {
        Self::with_latency(seed, semantics, 40)
    }

    /// Two players, `latency` ms each way, after five seconds of play.
    fn with_latency(seed: u64, semantics: Semantics, latency: u64) -> Self {
        let mut h = NetHarness::new(
            HarnessConfig {
                seed,
                semantics,
                link: LinkProfile::symmetric(LinkConditions {
                    latency: Duration::from_millis(latency),
                    jitter: Duration::from_millis(3),
                    ..LinkConditions::perfect()
                }),
                ..Default::default()
            },
            |app| {
                app.add_plugin(Protocol).add_plugin(Rules);
            },
        );
        let players: Vec<Player> = ["alice", "bob"]
            .iter()
            .map(|name| {
                let steps = Steps::default();
                let record = steps.clone();
                let handle = h.add_client(ClientSpec::named(name), |app| {
                    app.add_plugin(Protocol);
                    app.add_sim_system("stall::record", move |ctx| {
                        let time = *ctx.resources.expect::<SimTime>();
                        for (t, _) in ctx.world.query_mut::<(&Transform, &Controlled)>() {
                            record
                                .lock()
                                .unwrap()
                                .push((time.tick.0, time.resimulating, t.translation.x));
                        }
                    });
                    // A player who turns every half second: a held input would not show it.
                    let mut samples = 0u32;
                    space3d_replication::bots::install_bot(app, move |_: &World, _: Tick| {
                        samples += 1;
                        Move {
                            x: if (samples / 30).is_multiple_of(2) { 1 } else { -1 },
                        }
                    });
                });
                Player {
                    handle,
                    steps,
                    fired: 0,
                }
            })
            .collect();
        assert!(h.run_until(900, |h| (0..2).all(|i| h.client_net(ClientHandle(i)).is_connected())));
        let mut game = Self {
            h,
            players,
            server_x: vec![HashMap::new(); 2],
            frame: 0,
        };
        game.play(300);
        game
    }

    /// Play `ticks` ticks of time; each player fires five times a second.
    fn play(&mut self, ticks: u32) {
        for _ in 0..ticks {
            self.frame += 1;
            if self.frame.is_multiple_of(12) {
                for p in &mut self.players {
                    let net = self.h.client_mut(p.handle).resources.expect_mut::<NetClient>();
                    if net.send(&Fire(p.fired)).is_ok() {
                        p.fired += 1;
                    }
                }
            }
            self.h.step();
            let tick = self.h.server_net().tick().0;
            for (i, p) in self.players.iter().enumerate() {
                let player = self.h.player(p.handle);
                let room = self.h.server().resources.expect::<Room>();
                let Some((_, pawn)) = room.pawns.iter().find(|(id, _)| *id == player) else {
                    continue;
                };
                let x = self.h.server().world.get::<&Transform>(*pawn).unwrap().translation.x;
                self.server_x[i].insert(tick, x);
            }
        }
    }

    fn stall(&mut self, seconds: f64) {
        let d = Duration::from_secs_f64(seconds);
        self.h.stall_server(d);
        self.play((seconds * 60.0).round() as u32);
    }

    /// Nobody was struck, kicked or cut off, and the limits threw nothing away.
    #[track_caller]
    fn assert_nobody_punished(&self, case: &str) {
        let stats = self.h.server_net().room_stats();
        let punished = [
            ("strikes", stats.strikes),
            ("kicks", stats.kicks),
            ("disconnects", stats.disconnects.iter().sum()),
            ("packets dropped by the rate limits", stats.rate_limited_packets),
            ("messages dropped by the rate limits", stats.rate_limited_messages),
        ];
        assert!(punished.iter().all(|(_, n)| *n == 0), "{case}: {punished:?}");
        for p in &self.players {
            assert!(
                self.h.client_net(p.handle).is_connected(),
                "{case}: {:?}",
                self.h.client_net(p.handle).state()
            );
        }
    }

    /// Ticks from now until the server has had every input of both players for one second.
    fn ticks_to_get_back_in_step(&mut self, limit: u32) -> Option<u32> {
        let mut last_missing = self.h.server_net().room_stats().inputs_missing;
        let mut clean = 0;
        for t in 1..=limit + 60 {
            self.play(1);
            let missing = self.h.server_net().room_stats().inputs_missing;
            clean = if missing == last_missing { clean + 1 } else { 0 };
            last_missing = missing;
            if clean == 60 {
                return Some(t - 60);
            }
        }
        None
    }

    /// Two seconds of play in step: a short lead, no missing or late input, every fresh
    /// prediction matching the server, and every command there.
    #[track_caller]
    fn assert_in_step(&mut self, case: &str) {
        for p in &self.players {
            p.steps.lock().unwrap().clear();
        }
        let before = self.h.server_net().room_stats().clone();
        self.play(120);
        let after = self.h.server_net().room_stats();
        assert_eq!(
            (
                after.inputs_missing - before.inputs_missing,
                after.inputs_late - before.inputs_late
            ),
            (0, 0),
            "{case}: (missing, late) inputs"
        );
        let server_tick = self.h.server_net().tick().0;
        for (i, p) in self.players.iter().enumerate() {
            let lead = i64::from(self.h.client_net(p.handle).predicted_tick().unwrap().0) - i64::from(server_tick);
            assert!((1..=16).contains(&lead), "{case}: player {i} leads by {lead} ticks");
            // A render clock ahead of the server would show everyone else standing still.
            let render = self.h.client_net(p.handle).render_tick().unwrap();
            assert!(
                render < f64::from(server_tick),
                "{case}: player {i} renders tick {render:.0}, the server is at {server_tick}"
            );
            let steps = p.steps.lock().unwrap();
            let checked: Vec<bool> = steps
                .iter()
                .filter(|(_, resim, _)| !resim)
                .filter_map(|(tick, _, x)| self.server_x[i].get(tick).map(|sx| (x - sx).abs() <= 1e-3))
                .collect();
            assert!(checked.len() > 60, "{case}: player {i} simulated {}", checked.len());
            let wrong = checked.iter().filter(|ok| !**ok).count();
            assert_eq!(wrong, 0, "{case}: player {i} mispredicted");
        }
        // Commands still on their way need a moment.
        let sent: Vec<u32> = self.players.iter().map(|p| p.fired).collect();
        self.h.step_ticks(30);
        let room = self.h.server().resources.expect::<Room>();
        for (i, p) in self.players.iter().enumerate() {
            let player = self.h.player(p.handle);
            let got: Vec<u32> = room
                .fired
                .iter()
                .filter(|(id, _)| *id == player)
                .map(|(_, n)| *n)
                .collect();
            assert!(
                got.iter().copied().eq(0..sent[i]),
                "{case}: player {i} sent {} commands, the server got {}",
                sent[i],
                got.len()
            );
        }
    }
}

/// Regression: a server that fell ~2 s behind (a busy or small host) kicked honest players as
/// protocol violators: their inputs were more than `4 × max_input_ahead` ticks ahead of it.
#[test]
fn a_stalled_server_kicks_nobody_and_play_goes_on() {
    for semantics in [Semantics::Stream, Semantics::Datagram] {
        for seconds in [3.0, 0.3, 0.5, 1.5, 2.5, 4.5] {
            let case = format!("{semantics:?}, {seconds} s stall");
            let mut g = Game::new(7, semantics);
            g.assert_in_step(&case);
            g.stall(seconds);
            let settled = g.ticks_to_get_back_in_step(240);
            g.assert_nobody_punished(&case);
            assert!(settled.is_some(), "{case}: not back in step after 4 s");
            println!("{case}: back in step after {} ticks", settled.unwrap());
            g.assert_in_step(&case);
            g.assert_nobody_punished(&case);
        }
    }
}

/// A host that keeps stalling: every burst of queued packets used to count against the rate
/// limits, and drops in consecutive seconds end in a `RateLimited` kick.
#[test]
fn a_server_that_keeps_stalling_kicks_nobody() {
    for semantics in [Semantics::Stream, Semantics::Datagram] {
        let case = format!("{semantics:?}, repeated stalls");
        let mut g = Game::new(3, semantics);
        for _ in 0..8 {
            g.stall(1.3);
            g.play(20);
            g.assert_nobody_punished(&case);
        }
        assert!(g.ticks_to_get_back_in_step(240).is_some(), "{case}: not back in step");
        g.assert_in_step(&case);
        g.assert_nobody_punished(&case);
    }
}

/// A host too slow for its tick rate falls further behind all the time.
#[test]
fn a_server_slower_than_its_tick_rate_kicks_nobody() {
    for semantics in [Semantics::Stream, Semantics::Datagram] {
        let case = format!("{semantics:?}, slow server");
        let mut g = Game::new(5, semantics);
        let step = Duration::from_secs_f64(1.0 / 60.0);
        let before = g.h.server_net().room_stats().clone();
        // Two ticks in six never happen: 40 a second instead of 60, for half a minute.
        for _ in 0..300 {
            g.h.stall_server(2 * step);
            g.play(6);
        }
        g.assert_nobody_punished(&case);
        let after = g.h.server_net().room_stats();
        println!(
            "{case}: inputs on time {}, missing {}, late {}",
            after.inputs_ok - before.inputs_ok,
            after.inputs_missing - before.inputs_missing,
            after.inputs_late - before.inputs_late
        );
        assert!(g.ticks_to_get_back_in_step(240).is_some(), "{case}: not back in step");
        // What the render clock still leads by it works off a few percent at a time.
        g.play(120);
        g.assert_in_step(&case);
        g.assert_nobody_punished(&case);
    }
}

/// On a slow link a short stall sent the pacer back too far; every input then arrived late, none
/// was consumed, and the feedback that waited for one never came: the server ignored the player
/// for good.
#[test]
fn a_short_stall_on_a_slow_link_does_not_leave_inputs_late() {
    let mut g = Game::with_latency(5, Semantics::Datagram, 150);
    g.stall(0.3);
    let settled = g.ticks_to_get_back_in_step(360);
    assert!(settled.is_some(), "inputs still late 6 s later");
    g.assert_nobody_punished("slow link");
}

/// Longer than the client's idle timeout (5 s): it reconnects and resumes its slot, and what
/// the old link still had queued is no violation. Past 10 s it also gave up on a first resume
/// while the server was still away, and tries again with the same token: that used to be
/// refused (`ResumeExpired`), which a player with a single-use join ticket cannot get past.
#[test]
fn a_stall_past_the_clients_idle_timeout_is_a_resume_not_a_kick() {
    for seconds in [7.0, 12.0] {
        let mut g = Game::new(11, Semantics::Stream);
        let slots: Vec<_> = g.players.iter().map(|p| g.h.client_net(p.handle).client_id()).collect();
        g.stall(seconds);
        g.play(120);
        // The render clock ran on through the silence: left there, it would stay ahead of the
        // server for seconds, and others would move in steps.
        let server_tick = f64::from(g.h.server_net().tick().0);
        for p in &g.players {
            let render = g.h.client_net(p.handle).render_tick().unwrap();
            assert!(
                render < server_tick,
                "{seconds} s: renders tick {render:.0}, the server is at {server_tick}"
            );
        }
        g.play(180);
        let stats = g.h.server_net().room_stats();
        assert_eq!(
            (stats.strikes, stats.kicks, stats.rejects),
            (0, 0, 0),
            "{seconds} s: (strikes, kicks, rejects)"
        );
        assert_eq!((stats.joins, stats.resumes), (2, 2), "{seconds} s: (joins, resumes)");
        for (p, slot) in g.players.iter().zip(slots) {
            assert!(g.h.client_net(p.handle).is_connected());
            assert_eq!(g.h.client_net(p.handle).client_id(), slot);
        }
    }
}

/// A host a little too slow loses a few ticks all the time. Each time the client corrects its
/// prediction, but it must not throw the render clock back with it: everybody else would jump.
#[test]
fn a_server_a_little_too_slow_does_not_make_others_jump_back() {
    let mut g = Game::new(13, Semantics::Datagram);
    let step = Duration::from_secs_f64(1.0 / 60.0);
    let mut last = [f64::MIN; 2];
    // Three ticks in ten never happen, for half a minute.
    for t in 0..1800 {
        if t % 10 == 0 {
            g.h.stall_server(3 * step);
        }
        g.play(1);
        for (i, p) in g.players.iter().enumerate() {
            let render = g.h.client_net(p.handle).render_tick().unwrap();
            assert!(
                render >= last[i],
                "player {i}: render tick went from {:.1} back to {render:.1}",
                last[i]
            );
            last[i] = render;
        }
    }
    g.assert_nobody_punished("a little too slow");
}
