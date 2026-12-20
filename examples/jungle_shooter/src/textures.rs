//! Scanned surfaces and procedural foliage, masonry and ripples.
//! Colors are sRGB bytes. Normal and ORM maps are linear.

use crate::math::{fbm_tile, hash, lerp, noise_p, smoothstep};
use space3d::assets::edit::texture::{Filter, decode_image, resize};
use space3d::prelude::*;
use space3d::render::TextureSource;

/// The three maps of an opaque surface.
pub struct Surface {
    pub base: ImageData,
    pub normal: ImageData,
    /// Occlusion, roughness, metallic.
    pub orm: ImageData,
}

// Keep the low tier's GPU footprint small. Packed AO/roughness maps need less
// spatial detail than the base and normal maps and ship at half resolution.
fn scan(bytes: [&[u8]; 3], limit: u32) -> Option<Surface> {
    let map = |data: &[u8]| {
        let image = decode_image(data).ok()?;
        Some(if image.width > limit {
            resize(&image, limit, limit, Filter::Bilinear)
        } else {
            image
        })
    };
    Some(Surface {
        base: map(bytes[0])?,
        normal: map(bytes[1])?,
        orm: map(bytes[2])?,
    })
}

macro_rules! scanned {
    ($id:literal, $limit:expr) => {
        scan(
            [
                include_bytes!(concat!("../assets/", $id, "_Diffuse.jpg")),
                include_bytes!(concat!("../assets/", $id, "_nor_gl.jpg")),
                include_bytes!(concat!("../assets/", $id, "_arm.jpg")),
            ],
            $limit,
        )
    };
}

pub fn forest_floor(size: u32) -> Surface {
    scanned!("brown_mud_leaves_01", size).unwrap_or_else(|| litter(size))
}

pub fn trunk(size: u32) -> Surface {
    scanned!("bark_brown_02", size).unwrap_or_else(|| bark(size))
}

pub fn rock(size: u32) -> Surface {
    scanned!("mossy_rock", size).unwrap_or_else(|| temple_stone(size))
}

fn byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

fn px(c: Vec3) -> [u8; 4] {
    [byte(c.x), byte(c.y), byte(c.z), 255]
}

/// A tangent-space normal map of a tiling height field (`strength` ≈ slope per texel unit).
pub fn normals_of(height: &[f32], size: u32, strength: f32) -> ImageData {
    let s = size as i32;
    let at = |x: i32, y: i32| height[(y.rem_euclid(s) * s + x.rem_euclid(s)) as usize];
    let mut out = ImageData::new(size, size);
    for y in 0..s {
        for x in 0..s {
            let dx = (at(x + 1, y) - at(x - 1, y)) * strength;
            // +Y of the map is up in the image.
            let dy = (at(x, y - 1) - at(x, y + 1)) * strength;
            let n = Vec3::new(-dx, -dy, 1.0).normalize();
            out.set(x as u32, y as u32, px(n * 0.5 + Vec3::splat(0.5)));
        }
    }
    out
}

struct Canvas {
    size: u32,
    color: Vec<Vec3>,
    height: Vec<f32>,
    rough: Vec<f32>,
    ao: Vec<f32>,
}

impl Canvas {
    fn fill(size: u32, mut f: impl FnMut(f32, f32) -> (Vec3, f32, f32, f32)) -> Self {
        let n = (size * size) as usize;
        let mut c = Canvas {
            size,
            color: Vec::with_capacity(n),
            height: Vec::with_capacity(n),
            rough: Vec::with_capacity(n),
            ao: Vec::with_capacity(n),
        };
        for y in 0..size {
            for x in 0..size {
                let (u, v) = (x as f32 / size as f32, y as f32 / size as f32);
                let (color, h, r, ao) = f(u, v);
                c.color.push(color);
                c.height.push(h);
                c.rough.push(r);
                c.ao.push(ao);
            }
        }
        c
    }

    fn surface(self, normal_strength: f32) -> Surface {
        let mut base = ImageData::new(self.size, self.size);
        let mut orm = ImageData::new(self.size, self.size);
        for (i, c) in self.color.iter().enumerate() {
            let (x, y) = (i as u32 % self.size, i as u32 / self.size);
            base.set(x, y, px(*c));
            orm.set(x, y, [byte(self.ao[i]), byte(self.rough[i]), 0, 255]);
        }
        let normal = normals_of(&self.height, self.size, normal_strength);
        Surface { base, normal, orm }
    }
}

/// Deeply furrowed tropical bark with moss and lichen. Tiles both ways.
pub fn bark(size: u32) -> Surface {
    let c = Canvas::fill(size, |u, v| {
        let warp = fbm_tile(u, v, 4, 4, 11) - 0.5;
        let ridge_noise = noise_p((u + warp * 0.12) * 18.0, v * 4.0, 0, 5);
        let u2 = u + warp * 0.09 + (ridge_noise - 0.5) * 0.02;
        // Vertical ridges: a periodic wave, broken into plates by noise.
        let wave = ((u2 * 14.0).fract() - 0.5).abs() * 2.0;
        let plate = fbm_tile(u, v, 8, 4, 23);
        let furrow = smoothstep(0.05, 0.55, wave + (plate - 0.5) * 0.9);
        let fine = fbm_tile(u, v, 64, 3, 41);
        let cracks = smoothstep(0.42, 0.5, fbm_tile(u, v * 3.0, 12, 3, 57));
        let h = furrow * 0.75 + fine * 0.25 - (1.0 - cracks) * 0.15;
        let tone = fbm_tile(u, v, 5, 4, 3);
        let mut col = Vec3::new(0.19, 0.13, 0.09).lerp(Vec3::new(0.42, 0.33, 0.24), furrow * tone * 1.3);
        col *= 0.75 + 0.5 * fine;
        let moss = smoothstep(0.52, 0.68, fbm_tile(u, v, 6, 5, 77));
        let moss_col = Vec3::new(0.13, 0.22, 0.05).lerp(Vec3::new(0.30, 0.40, 0.09), fine);
        col = col.lerp(moss_col, moss * 0.85);
        let lichen = smoothstep(0.66, 0.72, fbm_tile(u, v, 9, 4, 91)) * (1.0 - moss);
        col = col.lerp(Vec3::new(0.55, 0.6, 0.48), lichen * 0.6);
        let ao = 0.35 + 0.65 * furrow;
        (col, h + moss * fine * 0.2, 0.92 - 0.1 * lichen, ao)
    });
    c.surface(size as f32 / 90.0)
}

/// The forest floor: dark wet soil, moss, and hundreds of fallen leaves and twigs. Tiles.
pub fn litter(size: u32) -> Surface {
    let mut c = Canvas::fill(size, |u, v| {
        let soil = fbm_tile(u, v, 8, 5, 101);
        let grain = fbm_tile(u, v, 96, 2, 103);
        let mut col = Vec3::new(0.09, 0.062, 0.04).lerp(Vec3::new(0.22, 0.15, 0.09), soil);
        col *= 0.7 + 0.6 * grain;
        let moss = smoothstep(0.50, 0.66, fbm_tile(u, v, 5, 5, 107));
        col = col.lerp(
            Vec3::new(0.10, 0.17, 0.035).lerp(Vec3::new(0.24, 0.33, 0.08), grain),
            moss,
        );
        let h = soil * 0.4 + grain * 0.15 + moss * grain * 0.25;
        (col, h, lerp(0.55, 0.95, soil.max(moss)), 0.8 + 0.2 * soil)
    });
    // Fallen leaves, wrapped around the edges so the tile repeats.
    let mut rng = crate::math::Rng::new(211);
    let palette = [
        Vec3::new(0.42, 0.25, 0.07),
        Vec3::new(0.55, 0.42, 0.10),
        Vec3::new(0.27, 0.15, 0.07),
        Vec3::new(0.20, 0.27, 0.07),
        Vec3::new(0.36, 0.40, 0.12),
        Vec3::new(0.48, 0.17, 0.05),
        Vec3::new(0.30, 0.22, 0.13),
    ];
    let s = size as i32;
    let count = (size * size / 1500) as usize;
    for k in 0..count {
        let center = Vec2::new(rng.f(), rng.f()) * size as f32;
        let a = rng.angle();
        let dir = Vec2::new(a.cos(), a.sin());
        let len = size as f32 * rng.range(0.018, 0.045);
        let wid = len * rng.range(0.32, 0.55);
        let col = palette[rng.int(palette.len() as u32) as usize] * rng.range(0.7, 1.15);
        let z = 0.45 + 0.5 * (k as f32 / count as f32);
        let r = len.ceil() as i32 + 2;
        for oy in -r..=r {
            for ox in -r..=r {
                let d = Vec2::new(ox as f32, oy as f32);
                let (lu, lv) = (d.dot(dir) / len, d.dot(Vec2::new(-dir.y, dir.x)) / wid);
                let half = (1.0 - lu * lu).max(0.0).powf(0.8);
                let x = (center.x as i32 + ox).rem_euclid(s) as usize;
                let y = (center.y as i32 + oy).rem_euclid(s) as usize;
                let i = y * size as usize + x;
                // A soft shadow under the leaf.
                let su = (d.x - 2.0) * dir.x + (d.y - 3.0) * dir.y;
                if lu.abs() < 1.0 && lv.abs() < half {
                    let rib = if lv.abs() < 0.06 { 1.35 } else { 1.0 };
                    let vein = if ((lu * 7.0 + lv.abs() * 3.0).fract() - 0.5).abs() < 0.07 {
                        1.15
                    } else {
                        1.0
                    };
                    let edge = 1.0 - 0.35 * smoothstep(0.55, 1.0, lv.abs() / half.max(0.01));
                    let spot =
                        1.0 - 0.45 * smoothstep(0.7, 0.8, noise_p(x as f32 * 0.09, y as f32 * 0.09, 0, k as u32));
                    c.color[i] = col * rib * vein * edge * spot;
                    c.height[i] = z + (1.0 - (lv / half.max(0.01)).abs()) * 0.12;
                    c.rough[i] = 0.55 + 0.2 * (1.0 - spot);
                    c.ao[i] = 0.75 + 0.25 * edge;
                } else if (su / len).abs() < 1.0 && lv.abs() < half + 0.35 && c.height[i] < z {
                    c.ao[i] = c.ao[i].min(0.7);
                    c.color[i] *= 0.86;
                }
            }
        }
    }
    // Twigs.
    for _ in 0..(size / 8) {
        let mut p = Vec2::new(rng.f(), rng.f()) * size as f32;
        let mut a = rng.angle();
        let col = Vec3::new(0.2, 0.13, 0.07) * rng.range(0.6, 1.3);
        for _ in 0..(rng.int(40) + 25) {
            a += rng.range(-0.12, 0.12);
            p += Vec2::new(a.cos(), a.sin());
            for (ox, oy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let x = (p.x as i32 + ox).rem_euclid(s) as usize;
                let y = (p.y as i32 + oy).rem_euclid(s) as usize;
                let i = y * size as usize + x;
                c.color[i] = col;
                c.height[i] = 1.05;
            }
        }
    }
    c.surface(size as f32 / 220.0)
}

/// Weathered ashlar blocks with moss in the joints (temple). Tiles; 4 m across.
pub fn temple_stone(size: u32) -> Surface {
    let rows = 6.0;
    let c = Canvas::fill(size, |u, v| {
        let row = (v * rows).floor();
        let cols = 4.0;
        let shift = hash(row as i32, 3, 9);
        let uu = u * cols + shift;
        let col_i = (uu.floor() as i32).rem_euclid(cols as i32);
        let fx = uu.fract();
        let fy = (v * rows).fract();
        let wobble = (fbm_tile(u, v, 24, 3, 301) - 0.5) * 0.09;
        let edge_x = fx.min(1.0 - fx) * (1.0 / cols);
        let edge_y = fy.min(1.0 - fy) * (1.0 / rows);
        let edge = edge_x.min(edge_y) + wobble * 0.06;
        let joint = 1.0 - smoothstep(0.004, 0.012, edge);
        let tone = hash(col_i, row as i32, 307);
        let grain = fbm_tile(u, v, 48, 4, 311);
        let pits = smoothstep(0.64, 0.74, fbm_tile(u, v, 32, 3, 313));
        let mut color = Vec3::new(0.36, 0.34, 0.29).lerp(Vec3::new(0.52, 0.47, 0.38), tone);
        color *= 0.72 + 0.56 * grain;
        color *= 1.0 - 0.35 * pits;
        // Carved band on every third course.
        let mut carve = 0.0;
        if row as i32 % 3 == 1 {
            let k = (fx * 4.0).fract() - 0.5;
            let d = k.abs().max((fy - 0.5).abs() * 1.4);
            if (d - 0.22).abs() < 0.05 || d < 0.07 {
                carve = 1.0;
                color *= 0.62;
            }
        }
        let stain = fbm_tile(u * 4.0, v, 6, 4, 317);
        color *= 1.0 - 0.3 * smoothstep(0.52, 0.7, stain);
        let moss_n = fbm_tile(u, v, 5, 5, 331);
        let moss = smoothstep(0.48, 0.62, moss_n + joint * 0.14 + (1.0 - fy) * 0.07 - 0.06);
        let moss_col = Vec3::new(0.09, 0.17, 0.03).lerp(Vec3::new(0.30, 0.39, 0.08), grain);
        color = color.lerp(Vec3::new(0.07, 0.06, 0.04), joint * 0.85);
        color = color.lerp(moss_col, moss);
        let h = (1.0 - joint) * (0.6 + 0.25 * grain - 0.2 * pits - 0.25 * carve) + moss * grain * 0.3;
        let ao = 1.0 - 0.55 * joint - 0.2 * carve - 0.15 * pits;
        (color, h, 0.88 - 0.1 * moss, ao)
    });
    c.surface(size as f32 / 110.0)
}

/// The city demo's CC0 concrete scan (Poly Haven `brushed_concrete_04`), overgrown: moss,
/// dark rain streaks and cracks. Falls back to painted concrete if it does not decode.
pub fn ruin_concrete() -> Surface {
    let decode = |bytes: &[u8]| decode_image(bytes).ok();
    let base = decode(include_bytes!(
        "../../city_demo/assets/tex/brushed_concrete_04_Diffuse.jpg"
    ));
    let normal = decode(include_bytes!(
        "../../city_demo/assets/tex/brushed_concrete_04_nor_gl.jpg"
    ));
    let orm = decode(include_bytes!("../../city_demo/assets/tex/brushed_concrete_04_arm.jpg"));
    let size = base.as_ref().map_or(512, |b| b.width);
    let flat = || ImageData::filled(size, size, [128, 128, 255, 255]);
    let mut base = base.unwrap_or_else(|| ImageData::filled(size, size, [130, 126, 118, 255]));
    let normal = normal.unwrap_or_else(flat);
    let mut orm = orm.unwrap_or_else(|| ImageData::filled(size, size, [255, 220, 0, 255]));
    for y in 0..base.height {
        for x in 0..base.width {
            let (u, v) = (x as f32 / base.width as f32, y as f32 / base.height as f32);
            let p = base.get(x, y);
            let mut c = Vec3::new(f32::from(p[0]), f32::from(p[1]), f32::from(p[2])) / 255.0;
            c *= 0.82;
            let streak = fbm_tile(u * 6.0, v, 4, 5, 401);
            c *= 1.0 - 0.5 * smoothstep(0.5, 0.74, streak);
            let crack = (fbm_tile(u, v, 6, 5, 409) - 0.5).abs();
            c *= 0.45 + 0.55 * smoothstep(0.002, 0.014, crack);
            let rust = smoothstep(0.62, 0.74, fbm_tile(u * 3.0, v, 5, 4, 419));
            c = c.lerp(Vec3::new(0.35, 0.17, 0.07), rust * 0.55);
            let grain = fbm_tile(u, v, 64, 3, 431);
            let moss = smoothstep(0.52, 0.63, fbm_tile(u, v, 4, 6, 433));
            let moss_col = Vec3::new(0.08, 0.15, 0.03).lerp(Vec3::new(0.28, 0.37, 0.08), grain);
            c = c.lerp(moss_col, moss);
            base.set(x, y, px(c));
            let mut o = orm.get(x, y);
            o[1] = o[1].max(byte(0.75));
            o[2] = 0;
            orm.set(x, y, o);
        }
    }
    Surface { base, normal, orm }
}

/// Pitted, rusting armor plate (machines, crates, the rifle). Tiles.
pub fn plating(size: u32) -> Surface {
    let c = Canvas::fill(size, |u, v| {
        let grain = fbm_tile(u, v, 64, 3, 501);
        let panel = |t: f32| {
            let f = (t * 3.0).fract();
            smoothstep(0.0, 0.02, f.min(1.0 - f))
        };
        let seam = panel(u).min(panel(v));
        let wear = smoothstep(0.55, 0.72, fbm_tile(u, v, 5, 6, 503));
        let scratch = smoothstep(0.7, 0.78, noise_p(u * 220.0 + v * 30.0, v * 14.0, 0, 509));
        let mut col = Vec3::splat(0.5 + 0.12 * grain);
        col = col.lerp(Vec3::new(0.34, 0.19, 0.1), wear * 0.8);
        col = col.lerp(Vec3::splat(0.78), scratch * 0.6);
        col *= 0.4 + 0.6 * seam;
        let rough = lerp(0.34, 0.75, wear) - scratch * 0.12;
        (col, seam * 0.7 + grain * 0.08, rough, 0.6 + 0.4 * seam)
    });
    let mut s = c.surface(size as f32 / 200.0);
    // Mostly metal, except where it rusted.
    for y in 0..size {
        for x in 0..size {
            let mut o = s.orm.get(x, y);
            o[2] = if o[1] > 140 { 60 } else { 235 };
            s.orm.set(x, y, o);
        }
    }
    s
}

/// A tiling normal map of small crossing waves.
pub fn ripples(size: u32) -> ImageData {
    let mut h = Vec::with_capacity((size * size) as usize);
    for y in 0..size {
        for x in 0..size {
            let (u, v) = (x as f32 / size as f32, y as f32 / size as f32);
            let a = fbm_tile(u, v, 7, 4, 601);
            let b = fbm_tile(u + a * 0.15, v, 13, 3, 607);
            h.push(a * 0.6 + b * 0.4);
        }
    }
    normals_of(&h, size, size as f32 / 60.0)
}

/// A cut-out being painted: leaf shapes over transparency.
struct Cutout {
    size: u32,
    pix: Vec<[f32; 4]>,
}

impl Cutout {
    fn new(size: u32) -> Self {
        Self {
            size,
            pix: vec![[0.0; 4]; (size * size) as usize],
        }
    }

    /// A pointed, veined leaf from `base` along `dir`; coordinates in `0..1` of the card.
    #[allow(clippy::too_many_arguments)]
    fn leaf(&mut self, base: Vec2, dir: Vec2, len: f32, wid: f32, color: Vec3, shine: f32, jag: f32) {
        let dir = dir.normalize_or(Vec2::Y);
        let side = Vec2::new(-dir.y, dir.x);
        let s = self.size as f32;
        let tip = base + dir * len;
        let pad = Vec2::splat(wid + 2.0 / s);
        let lo = (base.min(tip) - pad) * s;
        let hi = (base.max(tip) + pad) * s;
        let max = self.size as i32 - 1;
        for y in (lo.y.floor() as i32).max(0)..=(hi.y.ceil() as i32).min(max) {
            for x in (lo.x.floor() as i32).max(0)..=(hi.x.ceil() as i32).min(max) {
                let p = (Vec2::new(x as f32, y as f32) + Vec2::splat(0.5)) / s - base;
                let t = p.dot(dir) / len;
                if !(0.0..=1.0).contains(&t) {
                    continue;
                }
                let o = p.dot(side);
                let mut half = wid * (std::f32::consts::PI * t.powf(0.8)).sin().max(0.0).powf(0.8);
                if jag > 0.0 {
                    half *= 1.0 - jag * ((t * 23.0).fract());
                }
                if o.abs() > half || half <= 0.0 {
                    continue;
                }
                let across = o.abs() / half;
                let mut c = color;
                // Midrib and side veins.
                c *= 1.0 + 0.55 * (1.0 - smoothstep(0.0, 0.09, across)) * (1.0 - t * 0.5);
                let vein = ((t * 9.0 - across * 2.2).fract() - 0.5).abs();
                c *= 1.0 + 0.22 * (1.0 - smoothstep(0.02, 0.14, vein)) * (1.0 - across);
                // One half of the leaf catches more light.
                c *= if o > 0.0 { 1.0 + shine } else { 1.0 - shine };
                c *= 0.82 + 0.3 * t;
                c *= 0.9 + 0.2 * noise_p(x as f32 * 0.11, y as f32 * 0.11, 0, 71);
                c *= 1.0 - 0.3 * smoothstep(0.75, 1.0, across);
                self.pix[(y as u32 * self.size + x as u32) as usize] = [c.x, c.y, c.z, 1.0];
            }
        }
    }

    fn stem(&mut self, points: &[Vec2], width: f32, color: Vec3) {
        let s = self.size as f32;
        for w in points.windows(2) {
            let steps = (w[0].distance(w[1]) * s).ceil().max(1.0) as i32;
            for k in 0..=steps {
                let p = w[0].lerp(w[1], k as f32 / steps as f32) * s;
                let r = (width * s * 0.5).max(0.8);
                for oy in -(r.ceil() as i32)..=(r.ceil() as i32) {
                    for ox in -(r.ceil() as i32)..=(r.ceil() as i32) {
                        let (x, y) = (p.x as i32 + ox, p.y as i32 + oy);
                        let inside = (Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - p).length() <= r;
                        if inside && x >= 0 && y >= 0 && x < self.size as i32 && y < self.size as i32 {
                            self.pix[(y as u32 * self.size + x as u32) as usize] = [color.x, color.y, color.z, 1.0];
                        }
                    }
                }
            }
        }
    }

    /// The texture with a mip chain that keeps its coverage: plain averaging would thin the
    /// leaves away with distance.
    fn finish(self) -> TextureSource {
        let size = self.size;
        // Bleed the average leaf color into the transparency so mips have no dark fringes.
        let (mut sum, mut n) = (Vec3::ZERO, 0.0);
        for p in self.pix.iter().filter(|p| p[3] > 0.5) {
            sum += Vec3::new(p[0], p[1], p[2]);
            n += 1.0;
        }
        let mean = if n > 0.0 { sum / n } else { Vec3::splat(0.2) };
        let mut level: Vec<[f32; 4]> = self
            .pix
            .iter()
            .map(|p| if p[3] > 0.5 { *p } else { [mean.x, mean.y, mean.z, 0.0] })
            .collect();
        const CUT: f32 = 0.45;
        let coverage = |l: &[[f32; 4]], k: f32| l.iter().filter(|p| p[3] * k >= CUT).count() as f32 / l.len() as f32;
        let want = coverage(&level, 1.0);
        let mut data = Vec::new();
        let mut w = size;
        let mut mips = 0;
        loop {
            // The alpha scale that keeps the same share of texels above the cutoff.
            let k = if mips == 0 {
                1.0
            } else {
                let (mut lo, mut hi) = (0.2f32, 6.0f32);
                for _ in 0..14 {
                    let mid = (lo + hi) * 0.5;
                    if coverage(&level, mid) < want {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                (lo + hi) * 0.5
            };
            for p in &level {
                data.extend([byte(p[0]), byte(p[1]), byte(p[2]), byte(p[3] * k)]);
            }
            mips += 1;
            if w == 1 {
                break;
            }
            let h = w / 2;
            let mut next = Vec::with_capacity((h * h) as usize);
            for y in 0..h {
                for x in 0..h {
                    let mut acc = [0.0f32; 4];
                    let mut weight = 0.0;
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let p = level[((y * 2 + dy) * w + x * 2 + dx) as usize];
                        let a = p[3] + 0.02;
                        for c in 0..3 {
                            acc[c] += p[c] * a;
                        }
                        acc[3] += p[3] * 0.25;
                        weight += a;
                    }
                    next.push([acc[0] / weight, acc[1] / weight, acc[2] / weight, acc[3]]);
                }
            }
            level = next;
            w = h;
        }
        let mut src = TextureSource::from_image(ImageData::new(size, size));
        src.data = data;
        src.mip_level_count = mips;
        src.generate_mipmaps = false;
        src.sampler.address = space3d::render::AddressMode::Clamp;
        src
    }
}

fn green(rng: &mut crate::math::Rng) -> Vec3 {
    let deep = Vec3::new(0.065, 0.24, 0.14);
    let lime = Vec3::new(0.36, 0.53, 0.16);
    let olive = Vec3::new(0.26, 0.33, 0.07);
    let t = rng.f();
    let base = deep.lerp(lime, t * t);
    base.lerp(olive, rng.f() * 0.5) * rng.range(0.85, 1.15)
}

/// A spray of broad leaves on twigs: the stuff of tree crowns and bushes.
pub fn leaf_spray(size: u32, seed: u64) -> TextureSource {
    let mut c = Cutout::new(size);
    let mut rng = crate::math::Rng::new(seed);
    let center = Vec2::new(0.5, 0.5);
    for _ in 0..11 {
        let a = rng.angle();
        let end = center + Vec2::new(a.cos(), a.sin()) * rng.range(0.22, 0.36);
        let mid = center.lerp(end, 0.5) + Vec2::new(rng.range(-0.05, 0.05), rng.range(-0.05, 0.05));
        c.stem(&[center, mid, end], 0.008, Vec3::new(0.18, 0.12, 0.05));
        for k in 0..9 {
            let t = 0.2 + 0.1 * k as f32;
            let p = if t < 0.5 {
                center.lerp(mid, t * 2.0)
            } else {
                mid.lerp(end, (t - 0.5) * 2.0)
            };
            let side = if k % 2 == 0 { 1.0 } else { -1.0 };
            let along = (end - center).normalize_or(Vec2::Y);
            let dir = along * rng.range(0.3, 1.0) + Vec2::new(-along.y, along.x) * side * rng.range(0.4, 1.0);
            let len = rng.range(0.085, 0.145);
            let col = green(&mut rng);
            c.leaf(
                p,
                dir,
                len,
                len * rng.range(0.26, 0.36),
                col,
                rng.range(-0.12, 0.12),
                0.0,
            );
        }
        let col = green(&mut rng);
        c.leaf(end, end - center, 0.12, 0.036, col, 0.08, 0.0);
    }
    c.finish()
}

/// A fern frond: a rib with ever shorter leaflets. Base at the bottom.
pub fn fern(size: u32) -> TextureSource {
    let mut c = Cutout::new(size);
    let mut rng = crate::math::Rng::new(31);
    let n = 24;
    for k in 0..n {
        let t = k as f32 / n as f32;
        let y = 0.97 - t * 0.9;
        let len = 0.47 * (1.0 - t).powf(0.7) * (0.35 + 0.65 * smoothstep(0.0, 0.2, t)) + 0.03;
        for side in [-1.0f32, 1.0] {
            let dir = Vec2::new(side, -0.34 - t * 0.5);
            let col = Vec3::new(0.13, 0.33, 0.06).lerp(Vec3::new(0.36, 0.54, 0.11), t * 0.8 + rng.f() * 0.2);
            c.leaf(
                Vec2::new(0.5, y + rng.range(-0.006, 0.006)),
                dir,
                len,
                0.030 * (1.0 - t * 0.5),
                col,
                0.06 * side,
                0.35,
            );
        }
    }
    c.stem(
        &[Vec2::new(0.5, 1.0), Vec2::new(0.5, 0.03)],
        0.016,
        Vec3::new(0.3, 0.34, 0.08),
    );
    c.finish()
}

/// A palm frond: long narrow leaflets hanging from a rib.
pub fn palm(size: u32) -> TextureSource {
    let mut c = Cutout::new(size);
    let mut rng = crate::math::Rng::new(43);
    let n = 30;
    for k in 0..n {
        let t = k as f32 / n as f32;
        let y = 0.95 - t * 0.85 + rng.range(-0.006, 0.006);
        for side in [-1.0f32, 1.0] {
            let dir = Vec2::new(side * 0.8, -0.75 + rng.range(-0.1, 0.1));
            let col = Vec3::new(0.14, 0.30, 0.06).lerp(Vec3::new(0.42, 0.52, 0.12), rng.f() * 0.7);
            // Broken tips and gaps between leaflets interrupt the comb silhouette.
            let wear = if rng.f() < 0.12 { rng.range(0.32, 0.68) } else { 1.0 };
            let len = (0.55 - t * 0.3) * rng.range(0.8, 1.08) * wear;
            c.leaf(
                Vec2::new(0.5, y),
                dir,
                len,
                rng.range(0.011, 0.019),
                col,
                0.1 * side,
                0.0,
            );
        }
    }
    c.stem(
        &[Vec2::new(0.5, 1.0), Vec2::new(0.5, 0.05)],
        0.018,
        Vec3::new(0.42, 0.40, 0.10),
    );
    c.finish()
}

/// One great banana / elephant-ear leaf with torn edges. Base at the bottom.
pub fn big_leaf(size: u32) -> TextureSource {
    let mut c = Cutout::new(size);
    let s = size as f32;
    for y in 0..size {
        for x in 0..size {
            let u = (x as f32 + 0.5) / s - 0.5;
            let t = 1.0 - (y as f32 + 0.5) / s;
            let half = 0.47 * (std::f32::consts::PI * (t * 0.93 + 0.035)).sin().max(0.0).powf(0.55);
            if u.abs() > half {
                continue;
            }
            let across = u.abs() / half.max(1e-3);
            // Tears run along the veins, from the edge inward.
            let vein_t = t - across * 0.14;
            let cell = (vein_t * 13.0).floor();
            let tear = hash(cell as i32, i32::from(u > 0.0), 5);
            if tear > 0.7 && (vein_t * 13.0).fract() < 0.10 * across && across > 0.35 {
                continue;
            }
            let mut col = Vec3::new(0.13, 0.31, 0.05).lerp(
                Vec3::new(0.30, 0.50, 0.10),
                noise_p(x as f32 * 0.02, y as f32 * 0.02, 0, 3),
            );
            let vein = ((vein_t * 40.0).fract() - 0.5).abs();
            col *= 1.0 + 0.16 * (1.0 - smoothstep(0.05, 0.35, vein));
            if u.abs() < 0.012 * (1.2 - t) {
                col = Vec3::new(0.52, 0.62, 0.2);
            }
            col *= if u > 0.0 { 1.06 } else { 0.92 };
            let yellow = smoothstep(0.8, 1.0, across) * smoothstep(0.4, 0.8, noise_p(t * 30.0, u * 30.0, 0, 8));
            col = col.lerp(Vec3::new(0.5, 0.4, 0.08), yellow * 0.8);
            c.pix[(y * size + x) as usize] = [col.x, col.y, col.z, 1.0];
        }
    }
    c.finish()
}

/// A clump of grass blades. Roots at the bottom.
pub fn grass(size: u32) -> TextureSource {
    let mut c = Cutout::new(size);
    let mut rng = crate::math::Rng::new(53);
    for _ in 0..46 {
        let root = Vec2::new(rng.range(0.3, 0.7), 1.0);
        let lean = rng.range(-0.45, 0.45);
        let h = rng.range(0.45, 0.96);
        let col = Vec3::new(0.14, 0.30, 0.05).lerp(Vec3::new(0.46, 0.55, 0.14), rng.f());
        let mid = root + Vec2::new(lean * 0.35, -h * 0.6);
        let tip = root + Vec2::new(lean, -h);
        c.leaf(root, mid - root, root.distance(mid) * 1.15, 0.011, col * 0.8, 0.05, 0.0);
        c.leaf(mid, tip - mid, mid.distance(tip), 0.009, col, 0.05, 0.0);
    }
    c.finish()
}

/// A hanging vine: a wandering stem with heart-shaped leaves, tiling top to bottom.
pub fn vine(size: u32) -> TextureSource {
    let mut c = Cutout::new(size);
    let mut rng = crate::math::Rng::new(67);
    for strand in 0..2 {
        let x0 = 0.35 + strand as f32 * 0.3;
        let points: Vec<Vec2> = (0..=24)
            .map(|k| {
                let t = k as f32 / 24.0;
                Vec2::new(x0 + (t * 12.0 + strand as f32 * 2.0).sin() * 0.06, t)
            })
            .collect();
        c.stem(&points, 0.012, Vec3::new(0.2, 0.17, 0.07));
        for (k, p) in points.iter().enumerate() {
            if rng.chance(0.15) {
                continue;
            }
            let side = if k % 2 == 0 { 1.0 } else { -1.0 };
            let col = green(&mut rng);
            let len = rng.range(0.08, 0.15);
            c.leaf(
                *p,
                Vec2::new(side, rng.range(0.1, 0.9)),
                len,
                len * 0.42,
                col,
                0.08,
                0.0,
            );
        }
    }
    c.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cutouts_keep_their_coverage_down_the_mips() {
        let t = leaf_spray(128, 1);
        assert_eq!(t.mip_level_count, 8);
        let cover = |data: &[u8]| data.chunks(4).filter(|p| p[3] >= 115).count() as f32 / (data.len() / 4) as f32;
        let level0 = cover(&t.data[..128 * 128 * 4]);
        let at = 128 * 128 * 4 + 64 * 64 * 4;
        let level2 = cover(&t.data[at..at + 32 * 32 * 4]);
        assert!(level0 > 0.2 && level0 < 0.9, "{level0}");
        assert!((level2 - level0).abs() < 0.08, "{level0} {level2}");
    }

    #[test]
    fn forest_scans_decode_and_fit_the_low_tier() {
        for s in [
            scanned!("brown_mud_leaves_01", 512),
            scanned!("bark_brown_02", 512),
            scanned!("mossy_rock", 512),
        ] {
            let s = s.expect("all three maps decode");
            for image in [s.base, s.normal, s.orm] {
                assert_eq!((image.width, image.height), (512, 512));
            }
        }
    }

    #[test]
    fn surfaces_have_matching_maps() {
        for s in [bark(64), litter(64), temple_stone(64), plating(64)] {
            assert_eq!((s.base.width, s.normal.width, s.orm.width), (64, 64, 64));
        }
        assert_eq!(ripples(64).height, 64);
    }
}
