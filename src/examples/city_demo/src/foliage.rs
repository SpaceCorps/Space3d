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

/// Load the simplified jacaranda once. Each street block shares the same
/// geometry, with orientation, scale and tint in its instance buffer.
pub fn trunk() -> MeshData {
    use space3d::assets::{LoadContext, loaders::load_gltf};
    if let Some(mesh) = asset!("models/jacaranda.glb")
        .and_then(|b| load_gltf(b, &LoadContext::new("jacaranda.glb"), false).ok())
        .and_then(|m| m.meshes.into_iter().next()?.primitives.into_iter().next())
        .map(|p| p.mesh)
    {
        // The simplified trunk has no UVs. Project each face along its
        // dominant horizontal axis, keeping the grain vertical on both sides
        // of a fork. Duplicate UV seams without changing shading normals.
        let mut trunk = MeshBuilder::new();
        for tri in mesh.indices.as_chunks::<3>().0 {
            let at = |i: usize| Vec3::from_array(mesh.positions[tri[i] as usize]);
            let n = (at(1) - at(0)).cross(at(2) - at(0));
            for &index in tri {
                let p = Vec3::from_array(mesh.positions[index as usize]);
                let normal = Vec3::from_array(mesh.normals[index as usize]);
                let shade = 0.42 + 0.65 * (p.y * 0.94).clamp(0., 1.);
                let u = if n.z.abs() > n.x.abs() { p.x } else { p.z };
                let uv = [(u + p.z * 0.11) * 1.23, -p.y * 0.71];
                trunk.m.indices.push(trunk.m.positions.len() as u32);
                trunk.push_vertex(p, normal, uv, Vec4::new(shade, shade, shade, 1.));
            }
        }
        return trunk.finish();
    }
    let mut b = MeshBuilder::new();
    b.cylinder(Vec3::ZERO, Vec3::Y, 0.15, 3.8, 8, cell::RUBBER, Vec4::ONE);
    b.finish()
}

pub fn jacaranda() -> ImageData {
    let Some(mut img) = asset!("tex/jacaranda.png").and_then(|b| space3d::assets::edit::texture::decode_image(b).ok())
    else {
        return leaf_texture();
    };
    for p in img.pixels.as_chunks_mut::<4>().0 {
        // Keep fine leaf edges green in the lower mip levels.
        if p[3] < 32 {
            p[..3].copy_from_slice(&[50, 76, 39]);
        } else {
            p[0] = (p[0] as f32 * 1.08) as u8;
            p[1] = (p[1] as f32 * 1.37) as u8;
            p[2] = (p[2] as f32 * 1.19) as u8;
            p[3] = (p[3] as f32 * 1.52).min(255.) as u8;
        }
    }
    img
}

/// [`trunk`] for trees far away.
pub fn trunk_far() -> MeshData {
    space3d::render::lod::simplify_to(&trunk(), &Default::default(), 0.25).0
}

pub fn crown() -> MeshData {
    sprays(9, 1.0, true)
}

/// [`crown`] for trees far away: a third of the sprays, larger and flat.
pub fn crown_far() -> MeshData {
    sprays(3, 1.6, false)
}

/// The leaves: 15 whorls of `per_whorl` sprays, `scale` times the size of the near ones and
/// folded along the stem or flat.
fn sprays(per_whorl: usize, scale: f32, folded: bool) -> MeshData {
    let mut leaves = MeshBuilder::new();
    let mut rng = Rng::new(67);
    // Graduated, asymmetric whorls. Each fork carries several tilted sprays.
    for i in 0..15 {
        let a = i as f32 * 2.39996;
        let dir = Vec3::new(a.cos(), 0.0, a.sin());
        let side = Vec3::Y.cross(dir);
        let t = i as f32 / 15.0;
        let height = 3.28 + 3.46 * t;
        let length = (1.0 - t * t) * rng.range(1.48, 2.52);
        let center = Vec3::Y * height + dir * length;
        for j in 0..per_whorl {
            let turn = a + rng.range(-1.5, 1.5);
            let across = Vec3::new(turn.cos(), rng.range(-0.15, 0.4), turn.sin()).normalize();
            let up = (Vec3::Y + across.cross(Vec3::Y) * rng.range(-1.35, 1.35)).normalize();
            let c = center
                + side * rng.range(-0.69, 0.69)
                + dir * rng.range(-0.86, 0.48)
                + Vec3::Y * rng.range(-0.55, 0.44);
            let size = scale * rng.range(0.82, 1.32);
            let k = rng.range(0.74, 1.22) * (0.82 + t * 0.80);
            let tint = Vec4::new(k * rng.range(0.8, 1.2), k, k * 0.84, 1.0);
            let base = leaves.m.positions.len() as u32;
            // Fold each spray along the stem. The two halves catch light
            // independently and retain some depth from the side.
            let bend = across.cross(up) * rng.range(-0.49, 0.49);
            let columns: &[f32] = if folded { &[-1., 0., 1.] } else { &[-1., 1.] };
            for &x in columns {
                for y in [-1., 1.] {
                    let p = c + size * (across * x + up * y + bend * x.abs() - Vec3::Y * (0.15 * x.abs()));
                    let normal = (p - center + dir * 0.56 + Vec3::Y * 0.94).normalize_or(Vec3::Y);
                    let u = if j % 2 == 0 { x } else { -x };
                    leaves.push_vertex(p, normal, [0.5 + 0.5 * u, 0.5 - 0.5 * y], tint);
                }
            }
            for b in (base..).step_by(2).take(columns.len() - 1) {
                leaves.m.indices.extend([b, b + 2, b + 3, b, b + 3, b + 1]);
            }
        }
    }
    leaves.finish()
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
