//! The camera's path: a closed loop past the lake, the fountain and the highway.

use space3d::prelude::*;

/// Seconds per leg of the path.
const LEG: f32 = 9.0;

/// Where the camera is and what it looks at, leg by leg.
const PATH: [(Vec3, Vec3); 8] = [
    // Across the lake, the whole tower ahead.
    (Vec3::new(20.0, 62.0, 850.0), Vec3::new(0.0, 330.0, 0.0)),
    (Vec3::new(-120.0, 16.0, 450.0), Vec3::new(10.0, 105.0, 120.0)),
    (Vec3::new(-190.0, 60.0, 330.0), Vec3::new(30.0, 70.0, 160.0)),
    // Up the tower and around it.
    (Vec3::new(-420.0, 260.0, 90.0), Vec3::new(0.0, 300.0, 0.0)),
    (Vec3::new(-360.0, 480.0, -420.0), Vec3::new(0.0, 380.0, 0.0)),
    // Over the highway, then back across the city.
    (Vec3::new(330.0, 330.0, -720.0), Vec3::new(20.0, 180.0, -80.0)),
    (Vec3::new(760.0, 300.0, 40.0), Vec3::new(0.0, 230.0, 40.0)),
    (Vec3::new(500.0, 205.0, 690.0), Vec3::new(0.0, 215.0, 60.0)),
];

/// Seconds of one lap.
pub const LAP: f32 = LEG * PATH.len() as f32;

/// The camera's position and target at `time` seconds (a smooth loop).
pub fn sample(time: f32) -> (Vec3, Vec3) {
    let t = time.rem_euclid(LAP) / LEG;
    let (i, f) = (t as usize, t.fract());
    let at = |k: usize| PATH[(i + PATH.len() + k - 1) % PATH.len()];
    let [a, b, c, d] = [0, 1, 2, 3].map(at);
    (curve(a.0, b.0, c.0, d.0, f), curve(a.1, b.1, c.1, d.1, f))
}

/// Catmull-Rom between `b` and `c`.
fn curve(a: Vec3, b: Vec3, c: Vec3, d: Vec3, t: f32) -> Vec3 {
    0.5 * (2.0 * b + (c - a) * t + (2.0 * a - 5.0 * b + 4.0 * c - d) * t * t + (3.0 * b - a - 3.0 * c + d) * t * t * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flight_is_a_smooth_loop_above_the_ground() {
        let mut last = sample(0.0).0;
        for i in 1..=(LAP as u32 * 10) {
            let (p, _) = sample(i as f32 / 10.0);
            assert!(p.y > 8.0, "{p}");
            assert!(p.distance(last) < 12.0, "a jump to {p}");
            last = p;
        }
        assert!(last.distance(sample(0.0).0) < 0.1);
    }
}
