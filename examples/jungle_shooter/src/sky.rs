//! Two panoramas: the sky one sees (a humid tropical morning with clouds and a hot sun) and
//! the light one stands in (under a canopy: patches of sky among leaves above, a green and
//! brown bounce below). The first is the skybox, the second the image-based light.

use crate::math::{fbm, smoothstep};
use space3d::core::HdrImageData;
use space3d::prelude::*;
use std::f32::consts::{PI, TAU};

/// The direction from the ground toward the sun.
pub fn sun_dir() -> Vec3 {
    Vec3::new(0.40, 0.66, -0.52).normalize()
}

fn dir_of(x: u32, y: u32, w: u32, h: u32) -> Vec3 {
    let az = ((x as f32 + 0.5) / w as f32 - 0.5) * TAU;
    let el = (0.5 - (y as f32 + 0.5) / h as f32) * PI;
    Vec3::new(el.cos() * az.sin(), el.sin(), -el.cos() * az.cos())
}

fn panorama(w: u32, f: impl Fn(Vec3) -> Vec3) -> HdrImageData {
    let h = w / 2;
    let mut pixels = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let c = f(dir_of(x, y, w, h));
            pixels.push([c.x, c.y, c.z, 1.0]);
        }
    }
    HdrImageData::new(w, h, pixels)
}

fn sky_color(d: Vec3) -> Vec3 {
    let up = d.y.max(0.0);
    let horizon = Vec3::new(0.62, 0.70, 0.66);
    let mid = Vec3::new(0.32, 0.52, 0.82);
    let zenith = Vec3::new(0.10, 0.25, 0.62);
    let mut c = horizon.lerp(mid, smoothstep(0.0, 0.25, up));
    c = c.lerp(zenith, smoothstep(0.25, 0.9, up));
    // Toward the sun the haze glows warm.
    let s = d.dot(sun_dir()).max(0.0);
    c += Vec3::new(1.0, 0.72, 0.42) * (s.powi(6) * 0.55 + s.powi(48) * 1.6);
    c
}

/// The visible sky: gradient, billowing clouds and the sun disc.
pub fn sky(width: u32) -> HdrImageData {
    let sun = sun_dir();
    panorama(width, |d| {
        let mut c = sky_color(d) * 1.15;
        if d.y > 0.0 {
            // Clouds on a plane overhead.
            let p = Vec2::new(d.x, d.z) / (d.y + 0.12);
            let warp = fbm(p.x * 0.9, p.y * 0.9, 4, 3);
            let n = fbm(p.x * 1.6 + warp * 1.4, p.y * 1.6 + warp * 1.4, 6, 7);
            let cover = smoothstep(0.50, 0.74, n) * smoothstep(0.0, 0.16, d.y);
            let toward = fbm(
                p.x * 1.6 + warp * 1.4 - sun.x * 0.25,
                p.y * 1.6 + warp * 1.4 - sun.z * 0.25,
                6,
                7,
            );
            let lit = (0.5 + (n - toward) * 4.0).clamp(0.0, 1.0);
            let cloud = Vec3::new(0.55, 0.61, 0.72).lerp(Vec3::new(1.9, 1.75, 1.55), lit);
            let edge = d.dot(sun).max(0.0).powi(12) * (1.0 - cover) * 2.0;
            c = c.lerp(cloud + Vec3::new(1.0, 0.8, 0.5) * edge, cover * 0.92);
        } else {
            c = Vec3::new(0.10, 0.14, 0.08);
        }
        let s = d.dot(sun);
        if s > 0.9996 {
            c += Vec3::new(60.0, 50.0, 36.0) * smoothstep(0.9996, 0.9999, s);
        }
        c
    })
}

/// The light inside the forest (image-based light and reflections).
pub fn canopy(width: u32) -> HdrImageData {
    panorama(width, |d| {
        // Seam-free noise on the sphere.
        let n = fbm(d.x * 3.1 + d.y * 1.7, d.z * 3.1 - d.y * 1.3, 4, 29);
        let m = fbm(d.x * 9.0 + d.y * 5.0, d.z * 9.0 - d.y * 4.0, 3, 31);
        let leaf = Vec3::new(0.035, 0.085, 0.022).lerp(Vec3::new(0.16, 0.30, 0.06), m);
        if d.y >= 0.0 {
            let open = smoothstep(0.52, 0.66, n + d.y * 0.2 - 0.08) * smoothstep(0.1, 0.5, d.y);
            let sky = sky_color(d) * 1.4;
            leaf.lerp(sky, open)
        } else {
            let floor = Vec3::new(0.085, 0.062, 0.035).lerp(Vec3::new(0.06, 0.10, 0.03), m);
            leaf.lerp(floor, smoothstep(0.0, 0.35, -d.y))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sun_is_in_the_sky_panorama() {
        let img = sky(512);
        let brightest = img
            .pixels
            .iter()
            .enumerate()
            .max_by(|a, b| a.1[0].total_cmp(&b.1[0]))
            .unwrap()
            .0 as u32;
        let d = dir_of(brightest % img.width, brightest / img.width, img.width, img.height);
        assert!(d.dot(sun_dir()) > 0.995, "{d}");
    }
}
