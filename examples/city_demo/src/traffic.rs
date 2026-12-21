//! Traffic: cars on lanes that loop (`SPAN` meters long), each following the car ahead with
//! the intelligent driver model, stopping at the stop bar when its signal is red (or amber
//! when it can still stop), and never waiting inside a crossing. Cross traffic only moves on
//! its own green, so cars never meet in an intersection.
//!
//! The simulation steps at a fixed rate from a fixed start, so a given time always shows the
//! same traffic (the screenshot runs jump in time); going back in time starts it over.

use crate::city::{PITCH, SIGNAL_PHASES, signal_phase};
use space3d::prelude::*;

/// Length of one lane loop, centered on the city.
pub const SPAN: f32 = 600.0;
const DT: f32 = 1.0 / 60.0;
/// Seconds simulated before time zero, so the traffic has settled into queues and platoons.
const WARMUP: f32 = 45.0;
/// The stop bar is this far before the crossing's center line (the painted bar is at 12.6).
const STOP: f32 = 13.2;
/// A car has left the crossing once its rear is this far past the center line.
const CLEAR: f32 = 12.0;

const A_MAX: f32 = 1.8;
const B_COMF: f32 = 3.0;
const B_MAX: f32 = 9.0;
const HEADWAY: f32 = 1.1;
const S0: f32 = 2.2;

/// One lane: its street, side, and the cars on it (in driving order).
pub struct Lane {
    pub along_z: bool,
    /// +1 drives toward +Z (or +X), −1 the other way.
    pub dir: f32,
    /// The street's center line coordinate and the lane's offset from it.
    pub line: f32,
    pub offset: f32,
    /// Desired speed (m/s).
    pub v0: f32,
}

#[derive(Clone, Copy)]
struct State {
    /// Distance along the lane in the driving direction (unwrapped; `dir * s` is the world
    /// coordinate before wrapping).
    s: f32,
    v: f32,
    /// Sprung body only, in radians. Positive X rotation dips the nose (+Z).
    pitch: f32,
}

pub struct Traffic {
    pub lanes: Vec<Lane>,
    /// Per car: its lane and half length.
    cars: Vec<(usize, f32)>,
    /// Per lane, its cars' indices from the back of the loop to the front.
    order: Vec<Vec<usize>>,
    start: Vec<State>,
    now: Vec<State>,
    prev: Vec<State>,
    t: f32,
}

impl Traffic {
    pub fn new(lanes: Vec<Lane>) -> Self {
        let order = vec![Vec::new(); lanes.len()];
        Self {
            lanes,
            cars: Vec::new(),
            order,
            start: Vec::new(),
            now: Vec::new(),
            prev: Vec::new(),
            t: -WARMUP,
        }
    }

    /// Adds a car on `lane` at world coordinate `along` (−SPAN/2..SPAN/2); returns its index.
    pub fn add(&mut self, lane: usize, along: f32, half_len: f32) -> usize {
        let i = self.cars.len();
        let l = &self.lanes[lane];
        self.cars.push((lane, half_len));
        let st = State {
            s: (l.dir * along).rem_euclid(SPAN),
            v: l.v0 * 0.7,
            pitch: 0.,
        };
        self.start.push(st);
        let at = st.s;
        let start = &self.start;
        let order = &mut self.order[lane];
        let k = order.partition_point(|&o| start[o].s < at);
        order.insert(k, i);
        self.now = self.start.clone();
        self.prev = self.start.clone();
        self.t = -WARMUP;
        i
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.cars.len()
    }

    /// Steps the traffic to `time` (from the start again when `time` is earlier).
    pub fn advance_to(&mut self, time: f32) {
        if time < self.t - 1e-3 {
            self.now = self.start.clone();
            self.prev = self.start.clone();
            self.t = -WARMUP;
        }
        while self.t + DT <= time {
            self.step();
        }
    }

    /// The same interpolated odometer drives translation and wheel rotation. Keep
    /// the unwrapped coordinate so a lap, a stop or a replay seek cannot slip a wheel.
    pub fn distance(&self, i: usize, time: f32) -> f32 {
        let k = ((time - self.t) / DT).clamp(0.0, 1.0);
        self.prev[i].s + (self.now[i].s - self.prev[i].s) * k
    }

    pub fn pitch(&self, i: usize, time: f32) -> f32 {
        let k = ((time - self.t) / DT).clamp(0.0, 1.0);
        self.prev[i].pitch + (self.now[i].pitch - self.prev[i].pitch) * k
    }

    /// Where car `i` is at `time` (after [`Self::advance_to`]): position and heading (yaw about
    /// +Y, 0 = +Z), between the last two steps.
    pub fn pose(&self, i: usize, time: f32) -> (Vec3, f32) {
        let (lane, _) = self.cars[i];
        let l = &self.lanes[lane];
        let s = self.distance(i, time);
        let along = (l.dir * s + SPAN * 0.5).rem_euclid(SPAN) - SPAN * 0.5;
        if l.along_z {
            // Right-hand traffic: heading +Z drives on the −X side of the street line.
            (
                Vec3::new(l.line - l.dir * l.offset, 0.0, along),
                if l.dir > 0.0 { 0.0 } else { std::f32::consts::PI },
            )
        } else {
            (
                Vec3::new(along, 0.0, l.line + l.dir * l.offset),
                if l.dir > 0.0 {
                    std::f32::consts::FRAC_PI_2
                } else {
                    -std::f32::consts::FRAC_PI_2
                },
            )
        }
    }

    pub fn half_len(&self, i: usize) -> f32 {
        self.cars[i].1
    }

    fn step(&mut self) {
        self.prev.clone_from(&self.now);
        let (sz, sx) = SIGNAL_PHASES[signal_phase(self.t)];
        for (li, order) in self.order.iter().enumerate() {
            let l = &self.lanes[li];
            let state = if l.along_z { sz } else { sx };
            let n = order.len();
            for k in 0..n {
                let i = order[k];
                let me = self.prev[i];
                let half = self.cars[i].1;
                let front = me.s + half;
                // The car ahead (the loop closes on the first car).
                let leader = (n > 1).then(|| {
                    let j = order[(k + 1) % n];
                    let mut ls = self.prev[j].s;
                    while ls <= me.s {
                        ls += SPAN;
                    }
                    while ls - me.s > SPAN {
                        ls -= SPAN;
                    }
                    (ls - self.cars[j].1, self.prev[j].v)
                });
                let mut a = idm(
                    me.v,
                    l.v0,
                    leader.map_or(1e4, |(rear, _)| rear - front),
                    leader.map_or(0.0, |(_, v)| me.v - v),
                );
                // The next stop bar ahead of the front bumper (crossings every PITCH meters, in
                // the same places in both directions since the loop is a multiple of PITCH).
                let bar = ((front + STOP) / PITCH).ceil() * PITCH - STOP;
                let to_bar = bar - front;
                let crossing = bar + STOP;
                let must_stop = match state {
                    2 => {
                        // green: go only if there is room past the crossing (no blocking it)
                        leader.is_some_and(|(rear, _)| {
                            rear < crossing + 40.0 && rear - (crossing + CLEAR) < 2.0 * half + S0
                        })
                    }
                    // amber: stop if it can do so comfortably
                    1 => me.v * me.v / (2.0 * B_COMF) < to_bar,
                    // red: stop unless it is too late to (it went on amber)
                    _ => me.v * me.v / (2.0 * B_MAX) < to_bar + 0.5,
                };
                if must_stop && to_bar < 120.0 {
                    a = a.min(idm(me.v, l.v0, to_bar.max(0.0) + 0.5, me.v));
                }
                let v = (me.v + a.max(-B_MAX) * DT).max(0.0);
                let mut s = me.s + v * DT;
                // never into the car ahead
                if let Some((rear, _)) = leader {
                    s = s.min(rear - half - 0.5).max(me.s);
                }
                // Filter longitudinal load transfer at the simulation rate. Limit
                // the excursion at the wheel arches to about two centimetres.
                let target = (-0.0035 * (v - me.v) / DT).clamp(-0.014, 0.014);
                let pitch = me.pitch + (target - me.pitch) * (DT / 0.16);
                self.now[i] = State { s, v, pitch };
            }
        }
        self.t += DT;
    }
}

/// The intelligent driver model's acceleration at speed `v` (desired `v0`) with `gap` meters
/// to the obstacle ahead, closing on it at `dv`.
fn idm(v: f32, v0: f32, gap: f32, dv: f32) -> f32 {
    let s_star = S0 + (v * HEADWAY + v * dv / (2.0 * (A_MAX * B_COMF).sqrt())).max(0.0);
    A_MAX * (1.0 - (v / v0).powi(4) - (s_star / gap.max(0.1)).powi(2))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn town() -> Traffic {
        let mut lanes = Vec::new();
        for line in [-75.0f32, 0.0, 75.0] {
            for along_z in [true, false] {
                for dir in [1.0f32, -1.0] {
                    for offset in crate::city::LANES {
                        lanes.push(Lane {
                            along_z,
                            dir,
                            line,
                            offset,
                            v0: 12.0,
                        });
                    }
                }
            }
        }
        let mut t = Traffic::new(lanes);
        for lane in 0..t.lanes.len() {
            for k in 0..8 {
                t.add(lane, -300.0 + 75.0 * k as f32 + 11.0 * lane as f32 % 40.0, 2.2);
            }
        }
        t
    }

    /// Over five minutes no two cars ever overlap: neither on a lane nor in a crossing.
    #[test]
    fn cars_never_overlap() {
        let mut t = town();
        let mut time = 0.0;
        while time < 300.0 {
            t.advance_to(time);
            let poses: Vec<(Vec3, bool, f32)> = (0..t.len())
                .map(|i| {
                    let (p, _) = t.pose(i, time);
                    (p, t.lanes[t.cars[i].0].along_z, t.half_len(i))
                })
                .collect();
            for (i, a) in poses.iter().enumerate() {
                for b in &poses[i + 1..] {
                    let ext = |q: &(Vec3, bool, f32)| if q.1 { Vec2::new(1.1, q.2) } else { Vec2::new(q.2, 1.1) };
                    let (ea, eb) = (ext(a), ext(b));
                    let d = Vec2::new((a.0.x - b.0.x).abs(), (a.0.z - b.0.z).abs());
                    assert!(
                        d.x >= ea.x + eb.x - 0.05 || d.y >= ea.y + eb.y - 0.05,
                        "t={time}: cars at {:?} and {:?} overlap",
                        a.0,
                        b.0
                    );
                }
            }
            time += 0.1;
        }
    }

    #[test]
    fn travel_matches_the_lane_through_stops_and_wraps() {
        let mut sim = Traffic::new(vec![Lane {
            along_z: true,
            dir: -1.,
            line: 0.,
            offset: 1.6,
            v0: 12.,
        }]);
        sim.add(0, 0., 2.3);
        sim.advance_to(0.);
        let mut last = sim.distance(0, 0.);
        let mut z = sim.pose(0, 0.).0.z;
        let (mut stop, mut wrap, mut brake, mut launch) = (false, false, false, false);
        for i in 1..=6000 {
            let time = i as f32 * DT;
            sim.advance_to(time);
            let d = sim.distance(0, time);
            let next = sim.pose(0, time).0.z;
            let pitch = sim.pitch(0, time);
            let step = (z - next + SPAN * 0.5).rem_euclid(SPAN) - SPAN * 0.5;
            assert!((step - (d - last)).abs() < 0.0003);
            assert!(d >= last && d - last < 0.21);
            assert!(pitch.abs() <= 0.0141);
            wrap |= (z - next).abs() > SPAN * 0.5;
            stop |= d == last;
            brake |= pitch > 0.003;
            launch |= pitch < -0.003;
            (last, z) = (d, next);
        }
        assert!(stop && wrap && brake && launch, "{stop} {wrap} {brake} {launch}");
    }

    /// Traffic flows: every car gets somewhere, and the same time gives the same picture.
    #[test]
    fn moves_and_is_repeatable() {
        let mut t = town();
        t.advance_to(0.0);
        let p0 = t.pose(0, 0.0).0;
        t.advance_to(120.0);
        let p1 = t.pose(0, 120.0).0;
        assert!(p0.distance(p1) > 1.0);
        t.advance_to(10.0);
        assert_eq!(t.pose(0, 10.0).0, {
            let mut u = town();
            u.advance_to(10.0);
            u.pose(0, 10.0).0
        });
    }
}
