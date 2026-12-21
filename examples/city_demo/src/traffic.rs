//! Paired avenues allow overtaking. The other streets carry through traffic,
//! short right-turn loops and longer left-turn circuits with shared junctions.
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
    pub paired: bool,
    /// Desired speed (m/s).
    pub v0: f32,
}

// A quarter turn with linear curvature ramps. Sample in metres so steering,
// speed and wheel travel are continuous through the tangent joins.
const SAMPLES: usize = 160;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Right,
    Left,
}

impl Turn {
    fn bend(self) -> &'static Bend {
        // A left turn crosses the junction. The 12.7 m centre radius also
        // leaves room for the bus's long front overhang and inside rear wheel.
        static RIGHT: LazyLock<Bend> = LazyLock::new(|| Bend::new(12., 2.4, PITCH * 0.5, -LANES[1], 4.4));
        static LEFT: LazyLock<Bend> = LazyLock::new(|| Bend::new(23.8, 3.8, PITCH, LANES[0], 5.5));
        match self {
            Self::Right => &RIGHT,
            Self::Left => &LEFT,
        }
    }

    fn sign(self) -> f32 {
        match self {
            Self::Left => 1.,
            Self::Right => -1.,
        }
    }
}

struct Bend {
    points: [Vec3; SAMPLES + 1], // lateral, longitudinal, heading
    half: f32,                   // distance from the centre of the circuit to the street centre
    side: f32,
    straight: f32,
    arc: f32,
    speed: f32,
    ramp: f32,
}

impl Bend {
    fn new(arc: f32, ramp: f32, half: f32, offset: f32, speed: f32) -> Self {
        let side = half + offset;
        let mut b = Self {
            points: [Vec3::ZERO; SAMPLES + 1],
            half,
            side,
            straight: 0.,
            arc,
            speed,
            ramp,
        };
        let ds = arc / SAMPLES as f32;
        for i in 0..SAMPLES {
            let p = b.points[i];
            let da = ds * b.curvature((i as f32 + 0.5) * ds);
            let (x, z) = (p.z + da * 0.5).sin_cos();
            b.points[i + 1] = p + Vec3::new(x * ds, z * ds, da);
        }
        b.straight = 2. * (side - b.points[SAMPLES].y);
        b
    }

    fn curvature(&self, s: f32) -> f32 {
        FRAC_PI_2 / (self.arc - self.ramp) * (s.min(self.arc - s) / self.ramp).clamp(0., 1.)
    }

    fn leg(&self) -> f32 {
        self.straight + self.arc
    }
    fn bar(&self) -> f32 {
        self.straight * 0.5 + self.half - STOP
    }

    fn sample(&self, s: f32, rear: f32, sign: f32, center: Vec2) -> (Vec3, f32, f32) {
        let leg = self.leg();
        let axle = (s - rear).rem_euclid(leg * 4.);
        let side = (axle / leg).floor();
        let u = axle - side * leg - self.straight;
        let (x, z, angle) = if u <= 0. {
            (self.side, u + self.straight * 0.5 + rear, 0.)
        } else {
            let f = u * SAMPLES as f32 / self.arc;
            let i = (f as usize).min(SAMPLES - 1);
            let p = self.points[i].lerp(self.points[i + 1], f - i as f32);
            let (sn, cs) = p.z.sin_cos();
            (self.side - p.x - rear * sn, self.straight * 0.5 + p.y + rear * cs, p.z)
        };
        let (x, z) = match side as i32 {
            1 => (-z, x),
            2 => (-x, -z),
            3 => (z, -x),
            _ => (x, z),
        };
        (
            Vec3::new(center.x - sign * x, 0., center.y + z),
            sign * (angle + side * FRAC_PI_2),
            sign * self.curvature(u),
        )
    }
}

pub enum Route {
    Through(Lane),
    Block {
        center: Vec2,
        speed: f32,
        turn: Turn,
        walk_until: [f32; 4],
    },
}

impl Route {
    pub fn circuit(center: Vec2, speed: f32, turn: Turn) -> Self {
        Self::Block {
            center,
            speed,
            turn,
            walk_until: [0.; 4],
        }
    }
    fn span(&self) -> f32 {
        match self {
            Self::Through(_) => SPAN,
            Self::Block { turn, .. } => 4. * turn.bend().leg(),
        }
    }

    fn speed(&self) -> f32 {
        match self {
            Self::Through(l) => l.v0,
            Self::Block { speed, .. } => *speed,
        }
    }

    // Stop bar, signal and optional corner. Larger circuits have a through
    // intersection halfway along each side, controlled by the same axis.
    fn signal(&self, front: f32, (sz, sx): (u32, u32), time: f32) -> (f32, u32, Option<usize>) {
        match self {
            Self::Through(l) => (
                ((front + STOP) / PITCH).ceil() * PITCH - STOP,
                if l.along_z { sz } else { sx },
                None,
            ),
            Self::Block { turn, walk_until, .. } => {
                let b = turn.bend();
                let k = ((front - b.bar()) / b.leg()).ceil();
                let bar = b.bar() + k * b.leg();
                let side = (k as i32).rem_euclid(4) as usize;
                let signal = if side & 1 == 0 { sz } else { sx };
                if *turn == Turn::Left && front <= bar - PITCH {
                    return (bar - PITCH, signal, None);
                }
                let elapsed = time.rem_euclid(SIGNAL_CYCLE * 0.5);
                // Even at turn speed a left turn takes over four seconds
                // to reach the far crosswalk from the stop bar.
                let approach = if *turn == Turn::Left { 3.8 } else { 1.6 };
                let wait = elapsed + approach < walk_until[side];
                (bar, if wait && signal == 2 { 0 } else { signal }, Some(side))
            }
        }
    }

    fn sample(&self, s: f32, rear: f32, shift: Shift) -> (Vec3, f32, f32) {
        match self {
            Self::Through(l) => {
                let (offset, angle, k) = if l.paired { shift.path(s) } else { (l.offset, 0., 0.) };
                let along = (l.dir * s + SPAN * 0.5).rem_euclid(SPAN) - SPAN * 0.5;
                let (p, a) = if l.along_z {
                    (
                        Vec3::new(l.line - l.dir * offset, 0., along),
                        if l.dir > 0. { 0. } else { 2. * FRAC_PI_2 },
                    )
                } else {
                    (Vec3::new(along, 0., l.line + l.dir * offset), l.dir * FRAC_PI_2)
                };
                // The path is defined at the rear axle. Rotate the body
                // about that point when it steers across a dashed line.
                let fwd = |yaw: f32| Vec3::new(yaw.sin(), 0., yaw.cos());
                (p + (fwd(a + angle) - fwd(a)) * rear, a + angle, k)
            }
            Self::Block { center, turn, .. } => turn.bend().sample(s, rear, turn.sign(), *center),
        }
    }
}

const CHANGE: f32 = 29.;
#[derive(Default, Clone, Copy)]
struct Shift {
    outer: bool,
    start: Option<f32>,
    // Odometer correction for the curved path between parallel lanes.
    extra: f32,
    next: f32,
}

impl Shift {
    fn direction(self) -> f32 {
        if self.outer { 1. } else { -1. }
    }

    fn path(self, s: f32) -> (f32, f32, f32) {
        let from = LANES[usize::from(self.outer)];
        let Some(start) = self.start else { return (from, 0., 0.) };
        let t = ((s - start) / CHANGE).clamp(0., 1.);
        let delta = -self.direction() * (LANES[1] - LANES[0]);
        // Quintic interpolation gives zero lateral speed and curvature
        // at both ends. The steering changes sign halfway through the move.
        let u = t * (1. - t);
        let x = from + delta * t * t * t * (10. + t * (-15. + 6. * t));
        let slope = -delta * 30. * u * u / CHANGE;
        let second = -delta * 60. * u * (1. - 2. * t) / (CHANGE * CHANGE);
        let scale = (1. + slope * slope).sqrt();
        (x, slope.atan(), second / (scale * scale * scale))
    }
}

// Keep the main avenue and a cross street open for passing. Other inner
// lanes alternate straight streets and two-block left-turn circuits. Every
// approach at a left-turn junction is turn-only, so there is no opposing
// straight movement to cut across. One-block loops own the remaining kerb lanes.
pub struct Spawn {
    pub lane: usize,
    pub along: f32,
    pub bus: bool,
}

pub fn routes(rng: &mut crate::city::Rng) -> (Traffic, Vec<Spawn>) {
    let mut lanes = Vec::new();
    let mut cars = Vec::new();
    for (along_z, lines, avenue) in [(true, [6, 8, 10], 8), (false, [5, 7, 9], 7)] {
        for line in lines {
            for dir in [1., -1.] {
                let paired = line == avenue;
                let n = if paired { 12 } else { 5 };
                for k in 0..n {
                    let along = -SPAN * 0.5 + SPAN / n as f32 * k as f32 + rng.range(-12., 12.);
                    cars.push(Spawn {
                        lane: lanes.len(),
                        along,
                        bus: rng.chance(0.10),
                    });
                }
                lanes.push(Route::Through(Lane {
                    along_z,
                    dir,
                    line: crate::city::street(line),
                    offset: LANES[0],
                    paired,
                    v0: rng.range(10., 14.),
                }));
            }
        }
    }
    for x in [6, 8, 10] {
        for z in [5, 7, 9, 11] {
            let start = rng.range(0., 100.);
            for k in 0..4 {
                cars.push(Spawn {
                    lane: lanes.len(),
                    along: start + 145. * k as f32 + rng.range(-12., 12.),
                    bus: k == 0,
                });
            }
            lanes.push(Route::circuit(
                Vec2::new(crate::city::street(x), crate::city::street(z)),
                rng.range(9., 12.),
                Turn::Left,
            ));
        }
    }
    for x in 5..11 {
        for z in 4..12 {
            if [7, 8].contains(&x) || [6, 7].contains(&z) {
                continue;
            }
            cars.push(Spawn {
                lane: lanes.len(),
                along: rng.range(0., 4. * Turn::Right.bend().leg()),
                bus: false,
            });
            lanes.push(Route::circuit(
                crate::city::block_center(x, z),
                rng.range(7.5, 11.5),
                Turn::Right,
            ));
        }
    }
    (Traffic::new(lanes), cars)
}

#[derive(Clone, Copy)]
struct Permit {
    junction: usize,
    clear: f32,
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
    shift: Shift,
    permit: Option<Permit>,
    waiting: f32,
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
    // The four corner keys of each circuit. Reserve a crossing until
    // the rear of a turning vehicle (especially a bus) has cleared it.
    corners: Vec<[usize; 4]>,
    occupied: Vec<bool>,
    priority: Vec<(f32, usize)>,
    start: Vec<State>,
    now: Vec<State>,
    prev: Vec<State>,
    t: f32,
}

impl Traffic {
    pub fn new(lanes: Vec<Route>) -> Self {
        let order = vec![Vec::new(); lanes.len()];
        let mut junctions = Vec::new();
        let corners = lanes
            .iter()
            .map(|route| {
                let Route::Block { center, turn, .. } = route else {
                    return [0; 4];
                };
                let h = turn.bend().half;
                [Vec2::new(h, h), Vec2::new(-h, h), Vec2::new(-h, -h), Vec2::new(h, -h)].map(|q| {
                    let p = *center + Vec2::new(-turn.sign() * q.x, q.y);
                    junctions.iter().position(|&point| point == p).unwrap_or_else(|| {
                        junctions.push(p);
                        junctions.len() - 1
                    })
                })
            })
            .collect();
        Self {
            occupied: vec![false; junctions.len()],
            priority: vec![(0., 0); junctions.len()],
            corners,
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
            if let Route::Block {
                center,
                walk_until,
                turn,
                ..
            } = lane
            {
                let p = Vec2::new(mid.x, mid.z) - *center;
                let h = turn.bend().half;
                let a = h - 10.;
                let exits = [Vec2::new(a, h), Vec2::new(-h, a), Vec2::new(-a, -h), Vec2::new(h, -a)];
                for (end, exit) in walk_until.iter_mut().zip(exits) {
                    let exit = Vec2::new(-turn.sign() * exit.x, exit.y);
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
            shift: Shift {
                outer: matches!(l, Route::Through(Lane { paired: true, .. })) && self.order[lane].len() % 2 == 1,
                ..Shift::default()
            },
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
        let (p, yaw, _) = self.lanes[lane].sample(self.distance(i, time), -car.z[0], self.prev[i].shift);
        (p, yaw)
    }

    pub fn ride(&self, i: usize, time: f32) -> Ride {
        let (lane, car) = self.cars[i];
        let s = self.distance(i, time);
        let (p, yaw, curvature) = self.lanes[lane].sample(s, -car.z[0], self.prev[i].shift);
        let k = ((time - self.t) / DT).clamp(0., 1.);
        let (a, b) = (self.prev[i], self.now[i]);
        Ride {
            body: a.body.lerp(b.body, k),
            ground: car.contact(p, yaw),
            distance: Vec4::splat(s + a.shift.extra + (b.shift.extra - a.shift.extra) * k)
                + a.differential.lerp(b.differential, k),
            curvature,
        }
    }

    pub fn half_len(&self, i: usize) -> f32 {
        self.cars[i].1.half
    }

    /// Driver's left is model +X. Keep signalling while queued, through
    /// the corner and until the rear axle reaches the exit tangent.
    pub fn indicator(&self, i: usize, time: f32) -> Option<usize> {
        let (lane, car) = self.cars[i];
        let s = self.distance(i, time);
        let direction = match &self.lanes[lane] {
            Route::Through(_) => {
                let shift = self.prev[i].shift;
                shift.start?;
                shift.direction()
            }
            Route::Block { turn, .. } => {
                let b = turn.bend();
                let u = (s + car.z[0]).rem_euclid(b.leg());
                if u < b.bar() - car.half + car.z[0] - 19. {
                    return None;
                }
                turn.sign()
            }
        };
        // 84 flashes per minute, with a stable independent phase per driver.
        ((time * 1.4 + i as f32 * 0.38197).rem_euclid(1.) < 0.53).then_some(usize::from(direction > 0.))
    }

    // Only the two paired avenues need a neighbour search. Account for
    // both lanes from the first blink until the rear wheels have crossed.
    fn passing(&self, i: usize, order: &[usize]) -> (Shift, Option<(f32, f32)>) {
        let me = self.prev[i];
        let mut shift = me.shift;
        let half = self.cars[i].1.half;
        let mut gap = [SPAN; 2];
        let mut speed = [0.; 2];
        let mut rear_clear = true;
        for &j in order {
            if i == j {
                continue;
            }
            let other = self.prev[j];
            let ds = (other.s - me.s).rem_euclid(SPAN);
            let space = half + self.cars[j].1.half;
            let same = other.shift.outer == shift.outer;
            // Earlier drivers may have claimed this gap on this tick.
            let both = other.shift.start.is_some() || self.now[j].shift.start.is_some();
            for lane in 0..2 {
                if !both && (lane == 0) != same {
                    continue;
                }
                if ds - space < gap[lane] {
                    gap[lane] = ds - space;
                    speed[lane] = other.v;
                }
            }
            if (!same || both) && SPAN - ds - space < 4. + 1.15 * other.v + 3. * (other.v - me.v).max(0.) {
                rear_clear = false;
            }
        }
        let u = me.s.rem_euclid(PITCH);
        if shift.start.is_none() && half < 3. && me.s >= shift.next && (4.0..14.).contains(&u) && me.v > 3. {
            let pass = shift.outer && gap[0] < 85. && gap[1] > gap[0] + 8.;
            let keep_right = !shift.outer && gap[1] > 42.;
            if (pass || keep_right) && rear_clear && gap[1] > 7. + 1.3 * me.v + 1.5 * (me.v - speed[1]).max(0.) {
                shift.start = Some(me.s + me.v.max(15. - u));
            }
        }
        let lane = usize::from(shift.start.is_some() && gap[1] < gap[0]);
        let leader = (gap[lane] < SPAN).then_some((me.s + half + gap[lane], speed[lane]));
        (shift, leader)
    }

    fn step(&mut self) {
        self.prev.clone_from(&self.now);
        let signals = SIGNAL_PHASES[signal_phase(self.t)];
        self.occupied.fill(false);
        self.priority.fill((-1., usize::MAX));
        // Pick the longest-waiting eligible driver before updating any car.
        // Fixed route iteration order would starve the last approach in a queue.
        for (i, car) in self.prev.iter().enumerate() {
            let (li, chassis) = self.cars[i];
            let Route::Block { .. } = self.lanes[li] else {
                continue;
            };
            if let Some(permit) = car.permit
                && car.s < permit.clear
            {
                self.occupied[permit.junction] = true;
                continue;
            }
            let front = car.s + chassis.half;
            let (bar, state, corner) = self.lanes[li].signal(front, signals, self.t);
            // After a full cycle, hold the next opening for this driver
            // while pedestrians finish crossing. Never enter until clear.
            if let Some(side) = corner
                && bar - front < 10.
                && (state == 2 || (car.waiting > SIGNAL_CYCLE && [signals.0, signals.1][side % 2] == 2))
            {
                // Only the front of a queue may claim the junction. A
                // following car can be inside the same 10 m approach.
                if self.order[li].iter().any(|&j| {
                    j != i && (self.prev[j].s - car.s).rem_euclid(self.lanes[li].span()) < bar - front + chassis.half
                }) {
                    continue;
                }
                let key = self.corners[li][side];
                if car.waiting > self.priority[key].0 {
                    self.priority[key] = (car.waiting, i);
                }
            }
        }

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
                let (mut shift, leader) = if matches!(l, Route::Through(Lane { paired: true, .. })) {
                    self.passing(i, order)
                } else {
                    (
                        me.shift,
                        (n > 1).then(|| {
                            let j = order[(k + 1) % n];
                            let mut ls = self.prev[j].s;
                            while ls <= me.s {
                                ls += span;
                            }
                            while ls - me.s > span {
                                ls -= span;
                            }
                            (ls - self.cars[j].1.half, self.prev[j].v)
                        }),
                    )
                };
                // Vary cruising speeds on the passing streets. The buses are
                // slower than cars and keep to their assigned lanes.
                let desired = if matches!(l, Route::Through(Lane { paired: true, .. })) {
                    if half > 4. { 8. } else { 10. + (i % 6) as f32 }
                } else {
                    l.speed()
                };
                let mut a = idm(
                    me.v,
                    desired,
                    leader.map_or(1e4, |(rear, _)| rear - front),
                    leader.map_or(0.0, |(_, v)| me.v - v),
                );
                let (bar, mut state, corner) = l.signal(front, signals, self.t);
                let mut permit = me.permit.filter(|p| me.s < p.clear);
                let mut waiting = 0.;
                if let Some(side) = corner
                    && let Route::Block { turn, .. } = l
                {
                    let junction = self.corners[li][side];
                    let b = turn.bend();
                    if bar - front < 18. {
                        waiting = me.waiting + DT;
                    }
                    if permit.is_none() && bar - front < 18. {
                        if self.occupied[junction] || (bar - front < 10. && self.priority[junction].1 != i) {
                            state = 0;
                        } else if state == 2 && bar - front < 10. {
                            permit = Some(Permit {
                                junction,
                                clear: bar + b.leg() - b.bar() + half,
                            });
                        }
                    }
                    // Honour a committed amber turn if braking would require
                    // a panic stop. Otherwise yield this slot on the next step.
                    if state != 2 && permit.is_some_and(|p| p.junction == junction) {
                        if me.v * me.v / (2. * B_COMF) >= bar - front {
                            state = 2;
                        } else {
                            permit = None;
                        }
                    }
                }
                // Brake before turn-in. The limit rises again as the rear axle
                // leaves the bend. Through traffic runs under the usual IDM.
                if let Route::Block { turn, .. } = l {
                    let bend = turn.bend();
                    let leg = span * 0.25;
                    let to_bend = (bend.straight - me.s - car.z[0]).rem_euclid(leg);
                    let room = if to_bend > bend.straight { 0. } else { to_bend };
                    let limit = (bend.speed.powi(2) + 2. * 2.2 * room).sqrt();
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
                let mut v = (me.v + a.max(-B_MAX) * DT).max(0.0);
                let mut s = me.s + v * DT;
                // No amber commitment on a turn that has not been reserved.
                if corner.is_some() && permit.is_none() && s + half >= bar {
                    s = me.s;
                    v = 0.;
                }
                // never into the car ahead
                if let Some((rear, _)) = leader {
                    s = s.min(rear - half - 0.5).max(me.s);
                }
                let (p, yaw, kappa) = l.sample(s, -car.z[0], shift);
                let mut travel = s - me.s;
                if let Some(start) = shift.start {
                    let (_, angle, _) = shift.path(s);
                    travel /= angle.cos();
                    shift.extra += travel - (s - me.s);
                    if s >= start + CHANGE {
                        shift.outer = !shift.outer;
                        shift.start = None;
                        shift.next = s + PITCH;
                    }
                }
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
                    differential += travel * ratios;
                }
                self.now[i] = State {
                    s,
                    v,
                    body,
                    rate,
                    differential,
                    shift,
                    permit,
                    waiting,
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
                            paired: false,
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
            paired: false,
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
            turn: Turn::Right,
            walk_until: [0.; 4],
        }
    }

    #[test]
    fn bends_join_at_speed_and_the_rear_axle_does_not_slide() {
        let route = circuit();
        let sample = |s| {
            let (p, a, k) = route.sample(s, 1.4, Shift::default());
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

    #[test]
    fn lane_change_waits_for_a_gap_signals_and_eases_back_to_parallel() {
        let mut sim = Traffic::new(vec![Route::Through(Lane {
            along_z: true,
            dir: 1.,
            line: 0.,
            offset: LANES[0],
            paired: true,
            v0: 12.,
        })]);
        sim.add(0, 8., CAR);
        sim.add(0, 2., CAR);
        let order = &sim.order[0];
        assert!(sim.passing(0, order).0.start.is_none());
        sim.prev[1].s = 120.;
        let shift = sim.passing(0, order).0;
        let s = shift.start.unwrap();
        assert!(s > 15.);
        sim.prev[0].shift = shift;
        assert_eq!(sim.indicator(0, 0.), Some(0));
        assert_eq!(sim.indicator(0, 0.5), None);
        let (x, a, k) = shift.path(s);
        assert_eq!((x, a, k), (LANES[0], 0., 0.));
        assert!(shift.path(s + CHANGE * 0.25).2 < 0.);
        assert!(shift.path(s + CHANGE * 0.75).2 > 0.);
        let (x, a, k) = shift.path(s + CHANGE);
        assert!((x - LANES[1]).abs() < 1e-5 && a.abs() + k.abs() < 1e-5);
    }

    #[test]
    fn actual_routes_keep_buses_and_cars_clear_and_moving() {
        let mut rng = crate::city::Rng::new(4242);
        let (mut sim, spawns) = routes(&mut rng);
        for (i, lane) in sim.lanes.iter_mut().enumerate() {
            if let Route::Block { walk_until, .. } = lane {
                *walk_until = [0., 9.2, 11.8, 0.];
                walk_until.rotate_left(i % 4);
            }
        }
        let models = crate::vehicles::fleet(&crate::coachwork::shells());
        for spawn in spawns {
            let car = if spawn.bus {
                Chassis {
                    half: 5.5,
                    z: [-3.6, 3.6],
                    track: 1.14,
                }
            } else {
                let m = &models[rng.int(models.len() as u32) as usize];
                let gear = m.close.as_ref().map_or(&m.near, |(_, gear)| gear);
                Chassis {
                    half: m.half,
                    z: gear.z,
                    track: gear.track_half,
                }
            };
            sim.add(spawn.lane, spawn.along, car);
        }
        let (mut left, mut right, mut shift, mut bus) = (false, false, false, false);
        sim.advance_to(0.);
        let start = sim.now.clone();
        let mut poses = Vec::new();
        for tick in 1..=1800 {
            let time = tick as f32 * 0.1;
            sim.advance_to(time);
            poses.clear();
            for i in 0..sim.len() {
                let (p, a) = sim.pose(i, time);
                let p = Vec2::new(p.x, p.z);
                let car = sim.cars[i].1;
                let is_bus = car.half > 4.;
                let (sn, cs) = a.sin_cos();
                let axes = [Vec2::new(cs, -sn), Vec2::new(sn, cs)];
                let extent = Vec2::new(if is_bus { 1.29 } else { 0.96 }, car.half);
                let (_, _, k) = sim.lanes[sim.cars[i].0].sample(sim.now[i].s, -car.z[0], sim.now[i].shift);
                if let Some(side) = sim.indicator(i, time) {
                    bus |= is_bus && side == 1 && k > 0.06;
                    left |= !is_bus && side == 1 && k > 0.06;
                    right |= side == 0 && k < -0.1;
                    shift |= sim.now[i].shift.start.is_some() && k.abs() > 0.01;
                }
                poses.push((p, axes, extent));
            }
            // Separating axes of the two oriented vehicle footprints.
            for (i, &(p, a, e)) in poses.iter().enumerate() {
                for (j, &(q, b, f)) in poses[..i].iter().enumerate() {
                    if p.distance_squared(q) > 144. {
                        continue;
                    }
                    let radius = |axis: Vec2, axes: [Vec2; 2], half: Vec2| {
                        axis.dot(axes[0]).abs() * half.x + axis.dot(axes[1]).abs() * half.y
                    };
                    assert!(
                        a.into_iter()
                            .chain(b)
                            .any(|axis| (p - q).dot(axis).abs() + 0.02 >= radius(axis, a, e) + radius(axis, b, f)),
                        "t={time} {i} at {p} {a:?} {e} and {j} at {q} {b:?} {f}"
                    );
                }
            }
        }
        assert!(left && right && bus && shift, "{left} {right} {bus} {shift}");
        for (i, car) in sim.now.iter().enumerate() {
            assert!(car.s - start[i].s > PITCH, "stuck driver {i}");
        }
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
