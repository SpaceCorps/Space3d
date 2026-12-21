//! The cinematic flythrough: a closed Catmull-Rom spline through camera positions; the camera
//! looks a couple of seconds ahead along the path, lifted by a per-waypoint amount.

use space3d::prelude::*;

/// A waypoint: position, how far above the path ahead the camera looks (meters), and the
/// seconds of the leg to the next waypoint. The loop closes from the last to the first.
pub struct Waypoint {
    pub pos: [f32; 3],
    pub lift: f32,
    pub secs: f32,
    /// 0..1: how much the camera looks at [`FOCUS`] instead of along the path.
    pub focus: f32,
}

const fn wp(x: f32, y: f32, z: f32, lift: f32, secs: f32) -> Waypoint {
    Waypoint {
        pos: [x, y, z],
        lift,
        secs,
        focus: 0.0,
    }
}

const fn wpf(x: f32, y: f32, z: f32, lift: f32, secs: f32, focus: f32) -> Waypoint {
    Waypoint {
        pos: [x, y, z],
        lift,
        secs,
        focus,
    }
}

/// Beyond the city toward the sun: the closing shots look across the skyline at it.
pub const FOCUS: [f32; 3] = [40.0, 50.0, -900.0];

// Streets run along multiples of 75 m on both axes (x = 0 is the central avenue, heading
// north (-Z) is into the sun); blocks stand between them.
pub const WAYPOINTS: &[Waypoint] = &[
    // opening: low over the southern roofs, looking north across the skyline at the sun
    wpf(-70.0, 62.0, 640.0, 6.0, 7.0, 0.8),
    wpf(-45.0, 58.0, 570.0, 5.0, 7.0, 0.7),
    wpf(-15.0, 52.0, 500.0, 3.0, 7.0, 0.3),
    // down into the central avenue, then street level, heading north into the low sun
    wp(3.4, 28.0, 440.0, 0.0, 5.0),
    // Drift toward the median to see both lanes. Keep the low pass
    // above the 3.49 m bus roof unit and below the signal wires.
    wp(1.7, 6.5, 380.0, 3.0, 6.0),
    wp(0.3, 4.0, 300.0, 3.5, 7.0),
    wp(0.0, 3.95, 200.0, 4.0, 7.0),
    wp(0.1, 4.0, 100.0, 5.0, 8.0),
    wp(0.3, 4.0, -10.0, 7.0, 7.5),
    wp(1.0, 4.0, -100.0, 10.0, 5.0),
    // west along a cross street with the sun at our back
    wp(-4.0, 4.5, -150.0, 6.0, 5.0),
    wp(-60.0, 5.0, -150.5, 5.0, 6.0),
    wp(-140.0, 6.0, -150.0, 8.0, 6.0),
    // up a cross avenue between the towers, then out over the roofs
    wp(-225.0, 25.0, -150.0, 25.0, 6.0),
    wpf(-228.0, 60.0, -250.0, -8.0, 6.0, 0.6),
    wpf(-228.0, 150.0, -330.0, -35.0, 9.0, 0.7),
    // out over the roofs and round the west side, closing on the skyline against the sunset
    wpf(-380.0, 130.0, -100.0, -5.0, 11.0, 0.5),
    wpf(-450.0, 110.0, 300.0, 0.0, 9.0, 0.9),
    wpf(-300.0, 90.0, 560.0, 4.0, 7.0, 0.95),
];

/// Seconds of one loop.
pub fn duration() -> f32 {
    WAYPOINTS.iter().map(|w| w.secs).sum()
}

fn catmull(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, t: f32) -> Vec3 {
    let (t2, t3) = (t * t, t * t * t);
    0.5 * ((2.0 * p1)
        + (-p0 + p2) * t
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
}

/// The path position and the lift at `time` (seconds; the path loops).
fn point(time: f32) -> (Vec3, f32, f32) {
    let n = WAYPOINTS.len() as i32;
    let mut t = time.rem_euclid(duration());
    let mut i = 0;
    while t > WAYPOINTS[i as usize].secs {
        t -= WAYPOINTS[i as usize].secs;
        i += 1;
    }
    let f = t / WAYPOINTS[i as usize].secs;
    // ease within the leg so the camera never lurches at a waypoint
    let f = (f * f * (3.0 - 2.0 * f)) * 0.4 + f * 0.6;
    let at = |k: i32| &WAYPOINTS[k.rem_euclid(n) as usize];
    let pos = |k: i32| Vec3::from(at(k).pos);
    let p = catmull(pos(i - 1), pos(i), pos(i + 1), pos(i + 2), f);
    let lift = at(i).lift + (at(i + 1).lift - at(i).lift) * f;
    let focus = at(i).focus + (at(i + 1).focus - at(i).focus) * f;
    (p, lift, focus)
}

/// The camera position and look-at target at `time` seconds.
pub fn sample(time: f32) -> (Vec3, Vec3) {
    let (p, lift, focus) = point(time);
    let (ahead, _, _) = point(time + 2.4);
    let mut target = (ahead + Vec3::Y * lift).lerp(Vec3::from(FOCUS), focus);
    // never look straight along the vertical when the path climbs steeply
    if Vec2::new(target.x - p.x, target.z - p.z).length() < 5.0 {
        target += Vec3::new(0.0, 0.0, -10.0);
    }
    (p, target)
}

#[cfg(test)]
mod tests {
    #[test]
    fn flythrough_clears_bus_roofs_even_between_waypoints() {
        for frame in 0..(super::duration() * 60.) as u32 {
            let (eye, _) = super::sample(frame as f32 / 60.);
            // Include the handheld sway and a little near-plane room.
            assert!(eye.y > 3.8, "camera at {eye:?}");
        }
    }
}
