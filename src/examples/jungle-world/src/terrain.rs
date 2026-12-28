//! The same ground surface drives collision, mesh construction and plant placement.

use crate::noise::{fbm, lerp, smoothstep};
use glam::{Vec2, Vec3};

/// Where the stream's surface lies.
pub const WATER: f32 = -0.62;
/// How far from the middle the player may walk.
pub const PLAY_RADIUS: f32 = 104.0;

/// The `z` of the stream's middle at `x`.
pub fn stream_z(x: f32) -> f32 {
    19.0 + 8.0 * (x * 0.041).sin() + 3.5 * (x * 0.113 + 1.3).sin()
}

/// Flattened places: center, inner radius, blend width, height.
pub const PADS: [(f32, f32, f32, f32, f32); 8] = [
    // plaza and temple
    (0.0, -22.0, 24.0, 12.0, 0.0),
    (0.0, -52.0, 30.0, 10.0, 0.0),
    // towers
    (-46.0, -14.0, 13.0, 9.0, 0.3),
    (47.0, -24.0, 13.0, 9.0, 0.2),
    (-38.0, -80.0, 15.0, 10.0, 0.8),
    (42.0, -78.0, 13.0, 10.0, 0.5),
    (58.0, 40.0, 12.0, 9.0, 0.2),
    // the landing site
    (0.0, 52.0, 7.0, 8.0, 0.2),
];

pub fn height(x: f32, z: f32) -> f32 {
    let mut h = fbm(x * 0.021 + 5.0, z * 0.021 + 9.0, 4, 1301) * 6.4 - 3.0;
    h += fbm(x * 0.085, z * 0.085, 3, 1303) * 1.1 - 0.55;
    h += fbm(x * 0.41, z * 0.41, 2, 1307) * 0.16 - 0.08;
    h = h.max(-0.25);
    for (px, pz, r, blend, y) in PADS {
        let d = ((x - px).powi(2) + (z - pz).powi(2)).sqrt();
        h = lerp(y, h, smoothstep(r, r + blend, d));
    }
    // The stream cuts a channel.
    let d = (z - stream_z(x)).abs();
    h = lerp(
        -1.32 + 0.15 * fbm(x * 0.3, z * 0.3, 2, 1309),
        h,
        smoothstep(1.7, 5.4, d),
    );
    let r = (x * x + z * z).sqrt();
    h + smoothstep(PLAY_RADIUS, PLAY_RADIUS + 90.0, r) * 17.0
}

pub fn normal(x: f32, z: f32) -> Vec3 {
    let e = 0.35;
    Vec3::new(
        height(x - e, z) - height(x + e, z),
        2.0 * e,
        height(x, z - e) - height(x, z + e),
    )
    .normalize()
}

/// The trails kept clear of trees: from the landing site to the temple and to the towers.
const TRAILS: [[(f32, f32); 2]; 6] = [
    [(0.0, 52.0), (0.0, -8.0)],
    [(0.0, -10.0), (-46.0, -14.0)],
    [(0.0, -10.0), (47.0, -24.0)],
    [(-46.0, -14.0), (-38.0, -80.0)],
    [(47.0, -24.0), (42.0, -78.0)],
    [(4.0, 30.0), (58.0, 40.0)],
];

/// Distance to the nearest trail.
pub fn trail_distance(x: f32, z: f32) -> f32 {
    let p = Vec2::new(x, z);
    let wobble = Vec2::new(
        fbm(x * 0.09, z * 0.09, 2, 1311) - 0.5,
        fbm(x * 0.09, z * 0.09, 2, 1313) - 0.5,
    ) * 7.0;
    let p = p + wobble;
    TRAILS
        .iter()
        .map(|&[a, b]| {
            let (a, b) = (Vec2::from(a), Vec2::from(b));
            let t = ((p - a).dot(b - a) / (b - a).length_squared()).clamp(0.0, 1.0);
            p.distance(a.lerp(b, t))
        })
        .fold(f32::MAX, f32::min)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stream_lies_below_its_banks() {
        for i in -20..20 {
            let x = i as f32 * 5.0;
            let z = stream_z(x);
            assert!(height(x, z) < WATER - 0.3, "at {x}");
            assert!(height(x, z + 8.0) > WATER, "bank at {x}");
        }
    }
}
