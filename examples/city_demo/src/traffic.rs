//! Through lanes loop across the city. Kerb lanes follow closed circuits around
//! blocks so a right turn never needs to merge through a neighbouring queue.
//! All distances are metres along the route, including the eased corners.
//! The simulation steps at a fixed rate from a fixed start, so a given time always shows the
//! same traffic (the screenshot runs jump in time); going back in time starts it over.

use crate::city::{LANES, PITCH, SIGNAL_CYCLE, SIGNAL_PHASES, signal_phase};
use space3d::prelude::*;
use std::f32::consts::FRAC_PI_2;
use std::sync::LazyLock;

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

// A quarter turn with linear curvature ramps (clothoids). Integrate once at
// 10 cm intervals. Equal arc-length samples keep speed continuous at the joins.
const ARC: f32 = 12.;
const RAMP: f32 = 2.4;
const SAMPLES: usize = 120;
const SIDE: f32 = PITCH * 0.5 - LANES[1];
const CORNER_SPEED: f32 = 4.4;

fn curvature(s: f32) -> f32 {
    -FRAC_PI_2 / (ARC - RAMP) * (s.min(ARC - s) / RAMP).clamp(0., 1.)
}

struct Bend {
    points: [Vec3; SAMPLES + 1], // x, z, heading from the tangent
    straight: f32,
}

static BEND: LazyLock<Bend> = LazyLock::new(|| {
    let mut points = [Vec3::ZERO; SAMPLES + 1];
    let ds = ARC / SAMPLES as f32;
    for i in 0..SAMPLES {
        let p = points[i];
        let da = ds * curvature((i as f32 + 0.5) * ds);
        let (x, z) = (p.z + da * 0.5).sin_cos();
        points[i + 1] = p + Vec3::new(x * ds, z * ds, da);
    }
    Bend {
        straight: 2. * (SIDE - points[SAMPLES].y),
        points,
    }
});

pub enum Route {
    Through(Lane),
    Block {
        center: Vec2,
        speed: f32,
        walk_until: [f32; 4],
    },
}

impl Route {
    fn span(&self) -> f32 {
        match self {
            Self::Through(_) => SPAN,
            Self::Block { .. } => 4. * (BEND.straight + ARC),
        }
    }

    fn speed(&self) -> f32 {
        match self {
            Self::Through(l) => l.v0,
            Self::Block { speed, .. } => *speed,
        }
    }

    // Route coordinate of the next stop bar, and the signal controlling it.
    fn signal(&self, front: f32, (sz, sx): (u32, u32), time: f32) -> (f32, u32) {
        match self {
            Self::Through(l) => (
                ((front + STOP) / PITCH).ceil() * PITCH - STOP,
                if l.along_z { sz } else { sx },
            ),
            Self::Block { walk_until, .. } => {
                let first = BEND.straight * 0.5 + PITCH * 0.5 - STOP;
                let leg = BEND.straight + ARC;
                let k = ((front - first) / leg).ceil();
                let side = (k as i32).rem_euclid(4) as usize;
                let signal = if side & 1 == 0 { sz } else { sx };
                // Yield before turning across the outgoing pedestrian crossing.
                // Even at full speed the nose takes >1.6 s to get there.
                let elapsed = time.rem_euclid(SIGNAL_CYCLE * 0.5);
                let wait = elapsed + 1.6 < walk_until[side];
                (first + k * leg, if wait && signal == 2 { 0 } else { signal })
            }
        }
    }

    // Follow the rear axle, then place the body ahead of it. Rotating a
    // centred car along the tangent would drag its rear tyres sideways.
    fn sample(&self, s: f32, rear: f32) -> (Vec3, f32, f32) {
        match self {
            Self::Through(l) => {
                let along = (l.dir * s + SPAN * 0.5).rem_euclid(SPAN) - SPAN * 0.5;
                if l.along_z {
                    (
                        Vec3::new(l.line - l.dir * l.offset, 0., along),
                        if l.dir > 0. { 0. } else { 2. * FRAC_PI_2 },
                        0.,
                    )
                } else {
                    (Vec3::new(along, 0., l.line + l.dir * l.offset), l.dir * FRAC_PI_2, 0.)
                }
            }
            Self::Block { center, .. } => {
                let leg = BEND.straight + ARC;
                let axle = (s - rear).rem_euclid(leg * 4.);
                let side = (axle / leg).floor();
                let u = axle - side * leg - BEND.straight;
                let (x, z, angle) = if u <= 0. {
                    (SIDE, u + BEND.straight * 0.5 + rear, 0.)
                } else {
                    let f = u * SAMPLES as f32 / ARC;
                    let i = (f as usize).min(SAMPLES - 1);
                    let p = BEND.points[i].lerp(BEND.points[i + 1], f - i as f32);
                    let (sn, cs) = p.z.sin_cos();
                    (SIDE + p.x + rear * sn, BEND.straight * 0.5 + p.y + rear * cs, p.z)
                };
                let (x, z) = match side as i32 {
                    1 => (-z, x),
                    2 => (-x, -z),
                    3 => (z, -x),
                    _ => (x, z),
                };
                (
                    Vec3::new(center.x + x, 0., center.y + z),
                    angle - side * FRAC_PI_2,
                    curvature(u),
                )
            }
        }
    }
}

#[derive(Clone, Copy)]
pub struct Chassis {
    pub half: f32,
    pub z: [f32; 2],
    pub track: f32,
}

impl Chassis {
    fn contact(self, pos: Vec3, yaw: f32) -> Vec4 {
        let (sn, cs) = yaw.sin_cos();
        let side = Vec2::new(cs, -sn) * self.track;
        let h = |i: usize, sign: f32| {
            let p = Vec2::new(pos.x, pos.z) + Vec2::new(sn, cs) * self.z[i] + side * sign;
            crate::road::height(p.x, p.y)
        };
        Vec4::new(h(0, -1.), h(0, 1.), h(1, -1.), h(1, 1.))
    }
}

#[derive(Default, Clone, Copy)]
struct State {
    s: f32,
    v: f32,
    // Sprung mass displacement (heave, nose-down pitch, roll) and rate.
    body: Vec3,
    rate: Vec3,
    // Extra metres travelled by each tyre relative to the rear axle centre.
    differential: Vec4,
}

pub struct Ride {
    pub body: Vec3,
    pub ground: Vec4,
    pub distance: Vec4,
    pub curvature: f32,
}

pub struct Traffic {
    lanes: Vec<Route>,
    /// Per car: its route and running gear.
    cars: Vec<(usize, Chassis)>,
    /// Per lane, its cars' indices from the back of the loop to the front.
    order: Vec<Vec<usize>>,
    start: Vec<State>,
    now: Vec<State>,
    prev: Vec<State>,
    t: f32,
}

impl Traffic {
    pub fn new(lanes: Vec<Route>) -> Self {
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

    /// Register the actual crosswalks in the scene once, before the warmup.
    pub fn yield_to(&mut self, w: &crate::people::Walker) {
        if w.gate.is_none() {
            return;
        }
        let mid = w.origin + w.axis * (w.len * 0.5);
        for lane in &mut self.lanes {
            if let Route::Block { center, walk_until, .. } = lane {
                let p = Vec2::new(mid.x, mid.z) - *center;
                let h = PITCH * 0.5;
                let a = h - 10.;
                let exits = [Vec2::new(a, h), Vec2::new(-h, a), Vec2::new(-a, -h), Vec2::new(h, -a)];
                for (end, exit) in walk_until.iter_mut().zip(exits) {
                    if p.distance_squared(exit) < 1. {
                        *end = end.max(w.walk_delay() + w.len / w.speed);
                    }
                }
            }
        }
    }

    /// Adds a car on `lane` at world coordinate `along` (−SPAN/2..SPAN/2); returns its index.
    pub fn add(&mut self, lane: usize, along: f32, car: Chassis) -> usize {
        let i = self.cars.len();
        let l = &self.lanes[lane];
        self.cars.push((lane, car));
        let st = State {
            s: match l {
                Route::Through(l) => l.dir * along,
                _ => along,
            }
            .rem_euclid(l.span()),
            v: l.speed() * 0.7,
            ..State::default()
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

    pub fn pose(&self, i: usize, time: f32) -> (Vec3, f32) {
        let (lane, car) = self.cars[i];
        let (p, yaw, _) = self.lanes[lane].sample(self.distance(i, time), -car.z[0]);
        (p, yaw)
    }

    pub fn ride(&self, i: usize, time: f32) -> Ride {
        let (lane, car) = self.cars[i];
        let s = self.distance(i, time);
        let (p, yaw, curvature) = self.lanes[lane].sample(s, -car.z[0]);
        let k = ((time - self.t) / DT).clamp(0., 1.);
        let (a, b) = (self.prev[i], self.now[i]);
        Ride {
            body: a.body.lerp(b.body, k),
            ground: car.contact(p, yaw),
            distance: Vec4::splat(s) + a.differential.lerp(b.differential, k),
            curvature,
        }
    }

    pub fn half_len(&self, i: usize) -> f32 {
        self.cars[i].1.half
    }

    fn step(&mut self) {
        self.prev.clone_from(&self.now);
        let (sz, sx) = SIGNAL_PHASES[signal_phase(self.t)];
        for (li, order) in self.order.iter().enumerate() {
            let l = &self.lanes[li];
            let span = l.span();
            let n = order.len();
            for k in 0..n {
                let i = order[k];
                let me = self.prev[i];
                let car = self.cars[i].1;
                let half = car.half;
                let front = me.s + half;
                // The car ahead (the loop closes on the first car).
                let leader = (n > 1).then(|| {
                    let j = order[(k + 1) % n];
                    let mut ls = self.prev[j].s;
                    while ls <= me.s {
                        ls += span;
                    }
                    while ls - me.s > span {
                        ls -= span;
                    }
                    (ls - self.cars[j].1.half, self.prev[j].v)
                });
                let mut a = idm(
                    me.v,
                    l.speed(),
                    leader.map_or(1e4, |(rear, _)| rear - front),
                    leader.map_or(0.0, |(_, v)| me.v - v),
                );
                let (bar, state) = l.signal(front, (sz, sx), self.t);
                // Brake before turn-in. The limit rises again as the rear axle
                // leaves the bend. Through traffic runs under the usual IDM.
                if matches!(l, Route::Block { .. }) {
                    let leg = span * 0.25;
                    let to_bend = (BEND.straight - me.s - car.z[0]).rem_euclid(leg);
                    let room = if to_bend > BEND.straight { 0. } else { to_bend };
                    let limit = (CORNER_SPEED.powi(2) + 2. * 2.2 * room).sqrt();
                    a = a.min((limit - me.v) / 0.28);
                }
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
                    a = a.min(idm(me.v, l.speed(), to_bar.max(0.0) + 0.5, me.v));
                }
                let v = (me.v + a.max(-B_MAX) * DT).max(0.0);
                let mut s = me.s + v * DT;
                // never into the car ahead
                if let Some((rear, _)) = leader {
                    s = s.min(rear - half - 0.5).max(me.s);
                }
                let (p, yaw, kappa) = l.sample(s, -car.z[0]);
                let h = car.contact(p, yaw);
                let base = car.z[1] - car.z[0];
                // Resolve the four contact heights into the road plane under
                // the car. Load transfer acts on the body, never on the hubs.
                let pitch = (h.x + h.y - h.z - h.w) * 0.5;
                let roll = (h.y + h.w - h.x - h.z) * 0.5;
                let target = Vec3::new(
                    h.element_sum() * 0.25,
                    (pitch - ((v - me.v) / DT * 0.011).clamp(-0.034, 0.034)) / base,
                    roll / (2. * car.track) + (kappa * v * v * 0.009).clamp(-0.035, 0.035),
                );
                // Damped oscillator at 60 Hz. Longer vehicles settle more slowly.
                let omega = if base > 4. { 6.5 } else { 9.5 };
                let rate = me.rate + DT * (omega * omega * (target - me.body) - 1.36 * omega * me.rate);
                let body = me.body + DT * rate;
                let mut differential = me.differential;
                if kappa != 0. {
                    let d = car.track * kappa;
                    let f = base * kappa;
                    let ratios = Vec4::new(
                        d,
                        -d,
                        ((1. + d).powi(2) + f * f).sqrt() - 1.,
                        ((1. - d).powi(2) + f * f).sqrt() - 1.,
                    );
                    differential += (s - me.s) * ratios;
                }
                self.now[i] = State {
                    s,
                    v,
                    body,
                    rate,
                    differential,
                };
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

    const CAR: Chassis = Chassis {
        half: 2.2,
        z: [-1.4, 1.4],
        track: 0.8,
    };
    fn town() -> Traffic {
        let mut lanes = Vec::new();
        for line in [-75.0f32, 0.0, 75.0] {
            for along_z in [true, false] {
                for dir in [1.0f32, -1.0] {
                    for offset in crate::city::LANES {
                        lanes.push(Route::Through(Lane {
                            along_z,
                            dir,
                            line,
                            offset,
                            v0: 12.0,
                        }));
                    }
                }
            }
        }
        let mut t = Traffic::new(lanes);
        for lane in 0..t.lanes.len() {
            for k in 0..8 {
                t.add(lane, -300.0 + 75.0 * k as f32 + 11.0 * lane as f32 % 40.0, CAR);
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
                    (
                        p,
                        matches!(t.lanes[t.cars[i].0], Route::Through(Lane { along_z: true, .. })),
                        t.half_len(i),
                    )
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
        let mut sim = Traffic::new(vec![Route::Through(Lane {
            along_z: true,
            dir: -1.,
            line: 0.,
            offset: 1.6,
            v0: 12.,
        })]);
        sim.add(0, 0., CAR);
        sim.advance_to(0.);
        let mut last = sim.distance(0, 0.);
        let mut z = sim.pose(0, 0.).0.z;
        let (mut stop, mut wrap, mut brake, mut launch) = (false, false, false, false);
        for i in 1..=6000 {
            let time = i as f32 * DT;
            sim.advance_to(time);
            let d = sim.distance(0, time);
            let next = sim.pose(0, time).0.z;
            let pitch = sim.ride(0, time).body.y;
            let step = (z - next + SPAN * 0.5).rem_euclid(SPAN) - SPAN * 0.5;
            assert!((step - (d - last)).abs() < 0.0003);
            assert!(d >= last && d - last < 0.21);
            assert!(pitch.abs() <= 0.028);
            wrap |= (z - next).abs() > SPAN * 0.5;
            stop |= d == last;
            brake |= pitch > 0.003;
            launch |= pitch < -0.003;
            (last, z) = (d, next);
        }
        assert!(stop && wrap && brake && launch, "{stop} {wrap} {brake} {launch}");
    }

    fn circuit() -> Route {
        Route::Block {
            center: Vec2::splat(-PITCH * 0.5),
            speed: 11.,
            walk_until: [0.; 4],
        }
    }

    #[test]
    fn bends_join_at_speed_and_the_rear_axle_does_not_slide() {
        let route = circuit();
        let sample = |s| {
            let (p, a, k) = route.sample(s, 1.4);
            let fwd = Vec3::new(a.sin(), 0., a.cos());
            (p - fwd * 1.4, fwd, k)
        };
        let mut last = sample(0.);
        for i in 1..=27000 {
            let (hub, dir, k) = sample(i as f32 * 0.01);
            let step = hub - last.0;
            assert!((step.length() - 0.01).abs() < 0.0001);
            assert!(step.normalize().dot(dir) > 0.9998);
            assert!((k - last.2).abs() < 0.0008);
            let inner = hub + Vec3::new(-dir.z, 0., dir.x) * 1.0;
            assert!((inner.x + 37.5).abs().max((inner.z + 37.5).abs()) > crate::city::CURB);
            last = (hub, dir, k);
        }
    }

    #[test]
    fn suspension_and_differential_follow_the_route_on_replay() {
        let mut sim = Traffic::new(vec![circuit()]);
        sim.add(0, 0., CAR);
        let mut turns = 0;
        let mut banked = false;
        let mut jounce = false;
        let mut prev = sim.ride(0, -WARMUP);
        for frame in 1..=7200 {
            let t = frame as f32 * DT;
            sim.advance_to(t);
            let r = sim.ride(0, t);
            let delta = r.distance - prev.distance;
            if r.curvature < -0.15 && delta.x > 0.01 && frame > 1 {
                turns += 1;
                assert!(delta.y > delta.x && delta.w > delta.z && delta.z > delta.x);
                assert!(sim.now[0].v < 5.2);
                banked |= r.body.z < -0.018;
            }
            assert!(r.body.is_finite() && r.body.abs().max_element() < 0.06);
            jounce |= r.ground.min_element() < -0.016 && r.body.x.abs() > 0.002;
            prev = r;
        }
        assert!(turns > 120 && banked && jounce);
        sim.advance_to(5.);
        sim.advance_to(120.);
        let replay = sim.ride(0, 120.);
        assert!((prev.distance - replay.distance).abs().max_element() < 0.001);
        assert!((prev.body - replay.body).length() < 0.0001);
    }

    #[test]
    fn turn_waits_for_the_outgoing_crosswalk() {
        let mut t = Traffic::new(vec![circuit()]);
        t.yield_to(&crate::people::Walker {
            origin: Vec3::new(-10., 0., -6.5),
            axis: Vec3::Z,
            len: 13.,
            phase: 0.,
            speed: 1.3,
            outfit: 0,
            gate: Some(0.),
        });
        let lane = &t.lanes[0];
        assert_eq!(lane.signal(40., (2, 0), 3.).1, 0);
        assert_eq!(lane.signal(40., (2, 0), 10.).1, 2);
        assert_eq!(lane.signal(40., (0, 2), 18.).1, 0);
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
