//! Trees made of alpha-masked leaf cards on a branching trunk, the generated leaf texture, and
//! the animated rain-ripple normal maps of the puddles.

use crate::city::Rng;
use crate::mesh::MeshBuilder;
use crate::procgen::{cell, hash};
use space3d::prelude::*;

/// Metres one ripple tile covers.
pub const RIPPLE_TILE_M: f32 = 8.0;
/// Frames per second the ripple frames play at; the loop is `frames / RIPPLE_FPS` seconds.
pub const RIPPLE_FPS: f32 = 12.0;

/// Leaf texture size (one card shows a spray of leaves).
const LEAF: u32 = 128;

/// A spray of small leaves, RGBA: leaf colour in RGB (a midrib, tonal variation), alpha is the
/// mask (use with an alpha-mask material).
pub fn leaf_texture() -> ImageData {
    let mut img = ImageData::new(LEAF, LEAF);
    let n = 100;
    let mut rng = Rng::new(77);
    struct L {
        c: Vec2,
        dir: Vec2,
        len: f32,
        wid: f32,
        tone: f32,
    }
    let leaves: Vec<L> = (0..n)
        .map(|_| {
            let a = rng.range(0.0, std::f32::consts::TAU);
            L {
                c: Vec2::new(rng.range(0.0, 1.0), rng.range(0.0, 1.0)),
                dir: Vec2::new(a.cos(), a.sin()),
                len: rng.range(0.06, 0.10),
                wid: rng.range(0.026, 0.04),
                tone: rng.range(0.7, 1.3),
            }
        })
        .collect();
    for y in 0..LEAF {
        for x in 0..LEAF {
            let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) / LEAF as f32;
            let mut px = [0u8, 0, 0, 0];
            let mut best = -1.0f32;
            for (k, l) in leaves.iter().enumerate() {
                // wrapped offset (the card does not tile, but leaves near the edge are cut cleanly)
                let d = p - l.c;
                let (u, v) = (d.dot(l.dir) / l.len, d.dot(Vec2::new(-l.dir.y, l.dir.x)) / l.wid);
                // a pointed ellipse
                let w = 1.0 - u.abs();
                if u.abs() < 1.0 && v.abs() < w.powf(0.7) * 1.0 {
                    let z = k as f32; // later leaves on top
                    if z > best {
                        best = z;
                        let rib = (v.abs() < 0.12) as i32 as f32;
                        let shade = l.tone * (0.85 + 0.25 * (u * 0.5 + 0.5)) * (1.0 - 0.25 * rib);
                        let g = (hash(k as u32, 3, 5) & 15) as f32 / 15.0;
                        px = [
                            (46.0 * shade * (0.8 + 0.4 * g)).min(255.0) as u8,
                            (112.0 * shade).min(255.0) as u8,
                            (26.0 * shade).min(255.0) as u8,
                            255,
                        ];
                    }
                }
            }
            img.set(x, y, px);
        }
    }
    img
}

/// A street tree: a tapering trunk with a few branches, and a crown of crossed leaf cards in
/// `leaves` (outward-pointing normals so the crown shades like one soft volume).
pub fn tree(trunk: &mut MeshBuilder, leaves: &mut MeshBuilder, p: Vec3, rng: &mut Rng) {
    let h = rng.range(5.5, 8.0);
    let bark = Vec4::new(0.55, 0.42, 0.32, 1.0);
    // trunk: two stacked segments for a taper
    trunk.cylinder(p, Vec3::Y, 0.2, h * 0.35, 8, cell::RUBBER, bark);
    trunk.cylinder(p + Vec3::Y * h * 0.35, Vec3::Y, 0.14, h * 0.3, 8, cell::RUBBER, bark);
    let k = rng.range(0.85, 1.35);
    let center = p + Vec3::Y * (h * 0.74);
    // branches into the crown
    for i in 0..4 {
        let a = i as f32 * 1.57 + rng.f();
        let dir = Vec3::new(a.cos() * 0.8, rng.range(0.9, 1.4), a.sin() * 0.8).normalize();
        let base = p + Vec3::Y * (h * rng.range(0.4, 0.6));
        trunk.cylinder(base, dir, 0.07, h * 0.3, 5, cell::RUBBER, bark);
    }
    let radii = Vec3::new(2.3, 2.0, 2.3) * k;
    let cards = 56;
    for i in 0..cards {
        // a point in the ellipsoid, denser toward the shell
        let d = loop {
            let v = Vec3::new(rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(-1.0, 1.0));
            if v.length() <= 1.0 && v.length() > 0.25 {
                break v;
            }
        };
        let c = center + d * radii + Vec3::Y * 0.3;
        let out = (c - center).normalize_or_zero();
        // card orientation: random, leaning toward facing outward
        let rnd = Vec3::new(rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(-1.0, 1.0)).normalize_or(Vec3::Y);
        let n = (rnd * 0.8 + out * 0.6).normalize();
        let side = n.cross(Vec3::Y).normalize_or(Vec3::X);
        let upv = n.cross(side);
        let s = rng.range(1.0, 1.7) * k.sqrt();
        let lit = 0.75 + 0.5 * rng.f() + 0.25 * (out.y * 0.5 + 0.5);
        let tint = Vec4::new(lit * rng.range(0.9, 1.15), lit, lit * rng.range(0.8, 1.0), 1.0);
        let base = leaves.m.positions.len() as u32;
        for (sx, sy, u, v) in [
            (-1.0, -1.0, 0.0, 1.0),
            (1.0, -1.0, 1.0, 1.0),
            (1.0, 1.0, 1.0, 0.0),
            (-1.0, 1.0, 0.0, 0.0),
        ] {
            let pos = c + side * (sx * s * 0.5) + upv * (sy * s * 0.5);
            // normals: mostly outward from the crown centre, a little of the card's own
            let nn = ((pos - center).normalize_or(Vec3::Y) * 0.8 + n * 0.2).normalize();
            leaves.push_vertex(pos, nn, [u, v], tint);
        }
        leaves
            .m
            .indices
            .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        let _ = i;
    }
}

// ----------------------------------------------------------------------------------------------
// Rain ripples
// ----------------------------------------------------------------------------------------------

/// Frames of a looping, tileable rain-ripple tangent-space normal map: rings that spread from
/// random drop points and fade. Play them at [`RIPPLE_FPS`]. The tile is [`RIPPLE_TILE_M`]
/// wide and every drop lands once per loop at its own place (about 1.5 drops per m² and
/// second), so neither the tile nor the loop shows as a grid of rings blinking in step.
pub fn ripple_frames(frames: u32, size: u32) -> Vec<ImageData> {
    let mut rng = Rng::new(404);
    struct Drop {
        c: Vec2,
        phase: f32,
        life: f32,
    }
    let loop_s = frames as f32 / RIPPLE_FPS;
    let n = (RIPPLE_TILE_M * RIPPLE_TILE_M * 1.5 * loop_s).round() as usize;
    // a ring lives about 0.9 s, whatever the loop length
    let life = 0.9 / loop_s;
    // ring sizes in metres, as tile fractions
    let m = 1.0 / RIPPLE_TILE_M;
    let drops: Vec<Drop> = (0..n)
        .map(|_| Drop {
            c: Vec2::new(rng.f(), rng.f()),
            phase: rng.f(),
            life: life * rng.range(0.8, 1.0),
        })
        .collect();
    let px = size as f32;
    (0..frames)
        .map(|f| {
            let t = f as f32 / frames as f32;
            // each live drop adds its ring's slope to the pixels the ring covers (wrapping
            // round the tile), instead of every pixel visiting every drop
            let mut grad = vec![Vec2::ZERO; (size * size) as usize];
            for d in &drops {
                let age = (t + d.phase).rem_euclid(1.0);
                if age > d.life {
                    continue;
                }
                let a = age / d.life;
                let radius = (0.09 + 0.6 * a) * m;
                let w = (0.036 + 0.03 * a) * m;
                let amp = (1.0 - a).powf(1.4) * (a * 12.0).min(1.0);
                let reach = ((radius + 3.0 * w) * px).ceil() as i32 + 1;
                let (cx, cy) = (d.c.x * px - 0.5, d.c.y * px - 0.5);
                for oy in -reach..=reach {
                    for ox in -reach..=reach {
                        let (x, y) = (cx.round() as i32 + ox, cy.round() as i32 + oy);
                        let dv = Vec2::new(x as f32 - cx, y as f32 - cy) / px;
                        let r = dv.length();
                        let q = (r - radius) / w;
                        if q.abs() > 3.0 {
                            continue;
                        }
                        // derivative of a damped ring: cos(k q) exp(-q^2)
                        let k = 2.6;
                        let dh = (-k * (k * q).sin() - 2.0 * q * (k * q).cos()) * (-q * q).exp();
                        let i = (y.rem_euclid(size as i32) * size as i32 + x.rem_euclid(size as i32)) as usize;
                        grad[i] += dv / r.max(1e-4) * dh * amp;
                    }
                }
            }
            let mut img = ImageData::new(size, size);
            let s = 0.22;
            let enc = |v: f32| ((v * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8;
            for y in 0..size {
                for x in 0..size {
                    let g = grad[(y * size + x) as usize];
                    let n = Vec3::new(-g.x * s, -g.y * s, 1.0).normalize();
                    img.set(x, y, [enc(n.x), enc(n.y), enc(n.z), 255]);
                }
            }
            img
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ripple loop is quick to make and its frames are real normal maps (rings present).
    #[test]
    fn ripple_frames_are_quick_and_rippled() {
        let t0 = std::time::Instant::now();
        let frames = ripple_frames(24, 384);
        let ms = t0.elapsed().as_millis();
        println!("ripple frames: {} in {ms} ms", frames.len());
        assert_eq!(frames.len(), 24);
        for f in &frames {
            let tilted = f.pixels.chunks(4).filter(|p| p[2] < 250).count();
            assert!(tilted > 500, "{tilted}");
        }
    }
}
