//! Lane geometry, yielding, collision avoidance and deterministic traffic.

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
                lanes.push(Route::Through(Lane {
                    along_z,
                    dir,
                    line,
                    v0: 12.,
                }));
            }
        }
    }
    let mut t = Traffic::new(lanes);
    for lane in 0..t.lanes.len() {
        for k in 0..16 {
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
        center: Vec2::splat(-HALF),
        speed: 11.,
        turn: Turn::Right,
        walk_until: [0.; 4],
    }
}

#[test]
fn bends_join_at_speed_and_the_rear_axle_does_not_slide() {
    let route = circuit();
    let sample = |s| {
        let (p, a, k) = route.sample(
            s,
            1.4,
            Shift {
                outer: true,
                ..Shift::default()
            },
        );
        let fwd = Vec3::new(a.sin(), 0., a.cos());
        (p - fwd * 1.4, fwd, k)
    };
    let mut last = sample(0.);
    for i in 1..=(route.span() * 100.) as usize {
        let (hub, dir, k) = sample(i as f32 * 0.01);
        let step = hub - last.0;
        assert!((step.length() - 0.01).abs() < 0.0001);
        assert!(step.normalize().dot(dir) > 0.9998);
        assert!((k - last.2).abs() < 0.0008);
        let inner = hub + Vec3::new(-dir.z, 0., dir.x) * 1.0;
        let block = |x: f32| ((x + PITCH * 0.5).rem_euclid(PITCH) - PITCH * 0.5).abs();
        assert!(block(inner.x).min(block(inner.z)) < PITCH * 0.5 - crate::city::CURB);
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
    assert_eq!(lane.signal(Turn::Right.bend().bar() - 4., (2, 0), 3.).1, 0);
    assert_eq!(lane.signal(Turn::Right.bend().bar() - 4., (2, 0), 10.).1, 2);
    assert_eq!(lane.signal(Turn::Right.bend().bar() - 4., (0, 2), 18.).1, 0);
}

#[test]
fn lane_change_waits_for_a_gap_signals_and_eases_back_to_parallel() {
    let mut sim = Traffic::new(vec![Route::Through(Lane {
        along_z: true,
        dir: 1.,
        line: 0.,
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
fn coach_sweeps_clear_of_the_kerb_and_returns_to_lane() {
    let route = circuit();
    let b = Turn::Right.bend();
    let rear = 3.6;
    let sample = |s| {
        route.sample(
            s,
            rear,
            Shift {
                outer: true,
                ..Shift::default()
            },
        )
    };
    let mut last = None;
    let mut min_clearance = f32::MAX;
    let mut swing = 0f32;
    // First corner at the origin. Include the whole 11 m body and
    // mirrors, not just wheel contact points, at 2 cm intervals.
    for step in -3000..=3000 {
        let (pos, a, k) = sample(b.leg() + step as f32 * 0.02);
        let fwd = Vec2::new(a.sin(), a.cos());
        let side = Vec2::new(a.cos(), -a.sin());
        let centre = Vec2::new(pos.x, pos.z);
        let axle = centre - fwd * rear;
        if let Some(prev) = last {
            let d: Vec2 = axle - prev;
            assert!((d.length() - 0.02).abs() < 0.00015 && d.normalize().dot(fwd) > 0.9998);
        }
        last = Some(axle);
        if axle.y < -15. {
            swing = swing.max(axle.x + LANES[1]);
        }
        assert!(k.abs() < 0.096);
        let curb = Vec2::splat(-PITCH * 0.5);
        let separation = [Vec2::X, Vec2::Y, fwd, side]
            .into_iter()
            .map(|axis| {
                (centre - curb).dot(axis).abs()
                    - axis.abs().element_sum() * crate::city::CURB
                    - 5.54 * axis.dot(fwd).abs()
                    - 1.52 * axis.dot(side).abs()
            })
            .fold(f32::NEG_INFINITY, f32::max);
        min_clearance = min_clearance.min(separation);
    }
    assert!(min_clearance > 0.1, "kerb clearance {min_clearance}");
    assert!(swing > 0.9 && swing < 1.2, "swing {swing}");
    let (p, a, k) = sample(b.leg() + 60.);
    assert!((p.z + LANES[1]).abs() < 0.001 && (a + FRAC_PI_2).abs() < 0.001 && k == 0.);
}

#[test]
fn coach_rear_tyres_roll_the_distance_of_the_swept_path() {
    let mut sim = Traffic::new(vec![circuit()]);
    sim.add(
        0,
        0.,
        Chassis {
            half: 5.5,
            z: [-3.6, 3.6],
            track: 1.14,
        },
    );
    let frame = |sim: &mut Traffic, t| {
        sim.advance_to(t);
        let (p, a) = sim.pose(0, t);
        let axle = p - Vec3::new(a.sin(), 0., a.cos()) * 3.6;
        let d = sim.ride(0, t).distance;
        (axle, (d.x + d.y) * 0.5)
    };
    let mut prev = frame(&mut sim, 0.);
    let mut turned = false;
    for tick in 1..=5400 {
        let time = tick as f32 * DT;
        let next = frame(&mut sim, time);
        let roll = next.1 - prev.1;
        assert!((next.0.distance(prev.0) - roll).abs() < 0.0004, "t={time} {roll}");
        turned |= sim.ride(0, time).curvature < -0.08 && roll > 0.04;
        prev = next;
    }
    assert!(turned);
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
            let gear = &m.near;
            Chassis {
                half: m.half,
                z: gear.z,
                track: gear.track_half,
            }
        };
        sim.add(spawn.lane, spawn.along, car);
    }
    let (mut left, mut right, mut bus, mut bus_right) = (false, false, false, false);
    let mut changed = [[false; crate::city::GRID as usize + 1]; 2];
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
                bus_right |= is_bus && side == 0 && k < -0.08;
                if sim.now[i].shift.start.is_some() && k.abs() > 0.01 {
                    assert!(!is_bus);
                    let along_z = cs.abs() > sn.abs();
                    let line = if along_z { p.x } else { p.y };
                    let street = ((line - crate::city::street(0)) / PITCH).round() as usize;
                    changed[usize::from(along_z)][street] = true;
                }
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
    assert!(left && right && bus && bus_right, "{left} {right} {bus} {bus_right}");
    assert!(changed.iter().flatten().all(|&b| b), "{changed:?}");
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
