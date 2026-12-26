//! Sun position and atmospheric color for procedural skies.

use super::*;

/// The direction toward the sun: low over the horizon, a little off the streets' axis.
pub fn sun_direction() -> Vec3 {
    let (el, az) = (6.0f32.to_radians(), 18.0f32.to_radians());
    Vec3::new(el.cos() * az.sin(), el.sin(), -el.cos() * az.cos()).normalize()
}

/// Linear HDR radiance of the dusk sky toward `d`.
pub fn sky(d: Vec3) -> Vec3 {
    let sun = sun_direction();
    let up = d.y;
    let cos_s = d.dot(sun).clamp(-1.0, 1.0);
    let ang = cos_s.acos();
    // Gradient: warm band at the horizon, teal-to-indigo toward the zenith.
    let h = up.clamp(0.0, 1.0);
    let zenith = Vec3::new(0.018, 0.045, 0.15);
    let mid = Vec3::new(0.09, 0.17, 0.36);
    let horizon_far = Vec3::new(0.30, 0.20, 0.30);
    let horizon_sun = Vec3::new(1.5, 0.55, 0.16);
    let toward = smooth(-0.2, 1.0, cos_s);
    let horizon = horizon_far.lerp(horizon_sun, toward);
    let t1 = h.powf(0.45);
    let t2 = h.powf(0.8);
    let mut col = horizon.lerp(mid, t1).lerp(zenith, t2 * 0.8 + t1 * 0.0);
    // Sun glow: a wide scatter lobe, a tighter bright one and the disc.
    col += Vec3::new(1.0, 0.42, 0.12) * 0.45 * (-ang * 4.0).exp();
    col += Vec3::new(1.0, 0.62, 0.3) * 2.2 * (-ang * 11.0).exp();
    col += Vec3::new(1.0, 0.85, 0.6) * 220.0 * smooth(0.0105, 0.0065, ang.min(0.0105)) * (ang < 0.0105) as u32 as f32;
    // Clouds: a layer of stratocumulus, lit from below by the low sun.
    if up > 0.01 {
        let p = Vec3::new(d.x, 0.0, d.z) / (up + 0.18) * 2.2;
        let big = fbm3(Vec3::new(p.x * 0.7, 3.7, p.z * 1.2), 5, 41);
        let fine = fbm3(Vec3::new(p.x * 3.0, 1.3, p.z * 4.0), 4, 77);
        let dens = smooth(0.46, 0.7, big * 0.75 + fine * 0.3);
        let fade = smooth(0.0, 0.14, up) * (1.0 - smooth(0.7, 1.0, up) * 0.6);
        let sun_side = smooth(-0.3, 1.0, cos_s);
        // dark violet bases, orange-pink edges toward the sun
        let base = Vec3::new(0.10, 0.09, 0.2).lerp(Vec3::new(0.85, 0.42, 0.3), sun_side * (1.0 - h * 0.6));
        let edge = (1.0 - dens).powf(1.5) * 0.9 + 0.1;
        let lit = Vec3::new(1.6, 0.7, 0.35) * sun_side * sun_side * edge;
        let cloud = base * (0.55 + 0.5 * fine) + lit;
        col = col.lerp(cloud, dens * fade * 0.92);
    }
    if up < 0.0 {
        // Below the horizon: the dark warm city ground.
        let g = Vec3::new(0.085, 0.06, 0.05);
        col = col.lerp(g, smooth(0.0, -0.08, up));
    }
    col
}
