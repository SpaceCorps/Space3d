//! Pedestrians: the CC0 "Animated Human" by Quaternius (rigged mesh), its own Walk animation
//! skinned into 24 baked frames (`assets/models/quaternius_human_walk.bin`, made by
//! `tools/bake_human_blender.py`; a colour zone per vertex), recoloured per outfit. Each walker swaps
//! between the frames by the distance it has walked, so legs and arms swing in step with the
//! ground. Umbrellas are procedural.

use crate::city::SIGNAL_CYCLE;
use crate::mesh::MeshBuilder;
use crate::procgen::{cell, cell_uv};
use space3d::prelude::*;

/// One path a pedestrian paces: from `origin` along `axis` for `len` meters and back.
#[derive(Clone, Copy)]
pub struct Walker {
    pub origin: Vec3,
    pub axis: Vec3,
    pub len: f32,
    pub speed: f32,
    /// Distance already walked at time zero.
    pub phase: f32,
    pub outfit: u32,
    /// On a crosswalk: the second of the signal cycle its walk window opens (the crossing
    /// traffic has red from then on); it crosses once per window and waits at the kerb.
    pub gate: Option<f32>,
}

impl Walker {
    pub fn walk_delay(&self) -> f32 {
        0.3 + self.phase.rem_euclid(1.7)
    }
}

#[derive(Clone, Copy)]
pub struct Outfit {
    pub skin: Vec3,
    pub hair: Vec3,
    pub shirt: Vec3,
    pub pants: Vec3,
    pub umbrella: Option<Vec3>,
}

pub const OUTFITS: usize = 16;

/// Muted city clothing, a few skin tones, about every third person under an umbrella.
pub fn outfit(i: u32) -> Outfit {
    let skins = [
        Vec3::new(0.62, 0.42, 0.32),
        Vec3::new(0.45, 0.29, 0.21),
        Vec3::new(0.24, 0.14, 0.1),
        Vec3::new(0.55, 0.38, 0.28),
    ];
    let hairs = [
        Vec3::new(0.04, 0.03, 0.03),
        Vec3::new(0.16, 0.09, 0.05),
        Vec3::new(0.3, 0.2, 0.1),
        Vec3::new(0.35, 0.34, 0.33),
    ];
    let shirts = [
        Vec3::new(0.03, 0.035, 0.045),
        Vec3::new(0.3, 0.05, 0.04),
        Vec3::new(0.05, 0.1, 0.22),
        Vec3::new(0.4, 0.36, 0.3),
        Vec3::new(0.06, 0.2, 0.1),
        Vec3::new(0.5, 0.38, 0.06),
        Vec3::new(0.45, 0.45, 0.46),
        Vec3::new(0.12, 0.06, 0.18),
    ];
    let pants = [
        Vec3::new(0.02, 0.02, 0.025),
        Vec3::new(0.05, 0.08, 0.16),
        Vec3::new(0.14, 0.12, 0.09),
        Vec3::new(0.1, 0.1, 0.1),
    ];
    let umbrellas = [
        Vec3::new(0.02, 0.02, 0.03),
        Vec3::new(0.35, 0.03, 0.03),
        Vec3::new(0.03, 0.08, 0.3),
        Vec3::new(0.5, 0.4, 0.03),
    ];
    let k = i as usize;
    Outfit {
        skin: skins[(k * 3) % skins.len()],
        hair: hairs[(k * 5 + 1) % hairs.len()],
        shirt: shirts[k % shirts.len()],
        pants: pants[(k / 2) % pants.len()],
        umbrella: if k.is_multiple_of(3) {
            Some(umbrellas[(k / 3) % umbrellas.len()])
        } else {
            None
        },
    }
}

fn f32_at(b: &[u8], o: usize) -> f32 {
    f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

fn i16_at(b: &[u8], o: usize) -> f32 {
    f32::from(i16::from_le_bytes([b[o], b[o + 1]])) / 4096.0
}

/// Frames between two baked ones (the baked cycle has 24): 48 frames play smoothly at a stroll.
const SUBFRAMES: usize = 2;

/// Width of an outfit's palette texture: one block of texels per colour zone.
const ZONE_TEXELS: u32 = 16;
const ZONES: u32 = 5;

/// One walk cycle of the human (see `tools/bake_human_blender.py`: the model's Walk action,
/// skinned by Blender), shared by every outfit: each vertex's colour zone is
/// its U coordinate into the outfit's palette ([`outfit_palette`]). The baked frames are
/// interpolated into `SUBFRAMES` times as many, then the standing pose comes last (see
/// [`frame_index`]). Also the ground distance one full cycle covers, so the feet do not slide.
/// With `umbrella` the same walk with the right forearm raised, the hand at [`UMBRELLA_HAND`].
pub fn walk_cycle(umbrella: bool) -> Option<(Vec<MeshData>, f32)> {
    let data: &[u8] = if umbrella {
        asset!("models/quaternius_human_umbrella.bin")?
    } else {
        asset!("models/quaternius_human_walk.bin")?
    };
    let (nv, ni, nf) = (
        u32_at(data, 0) as usize,
        u32_at(data, 4) as usize,
        u32_at(data, 8) as usize,
    );
    let cycle = f32_at(data, 12);
    let zones = 16;
    let idx = zones + nv * 4;
    let pos = idx + ni * 4;
    let nrm = pos + (nf + 1) * nv * 6;
    if nf == 0 || data.len() < nrm + (nf + 1) * nv * 4 {
        return None;
    }
    let vertex = |f: usize, i: usize| {
        let at = pos + (f * nv + i) * 6;
        let na = nrm + (f * nv + i) * 4;
        (
            Vec3::new(i16_at(data, at), i16_at(data, at + 2), i16_at(data, at + 4)),
            Vec3::new(
                f32::from(data[na] as i8),
                f32::from(data[na + 1] as i8),
                f32::from(data[na + 2] as i8),
            )
            .normalize_or_zero(),
        )
    };
    let mut frames = Vec::with_capacity(nf * SUBFRAMES + 1);
    for f in 0..=nf * SUBFRAMES {
        // the walk loop, then the standing frame (stored after the walk frames)
        let (f0, f1, k) = if f == nf * SUBFRAMES {
            (nf, nf, 0.0)
        } else {
            let k = (f % SUBFRAMES) as f32 / SUBFRAMES as f32;
            (f / SUBFRAMES, (f / SUBFRAMES + 1) % nf, k)
        };
        let mut b = MeshBuilder::new();
        for i in 0..nv {
            let ((p0, n0), (p1, n1)) = (vertex(f0, i), vertex(f1, i));
            let zone = u32::from(data[zones + i * 4]).min(ZONES - 1);
            let u = (zone as f32 + 0.5) / ZONES as f32;
            b.push_vertex(p0.lerp(p1, k), n0.lerp(n1, k).normalize_or_zero(), [u, 0.5], Vec4::ONE);
        }
        for t in 0..ni / 3 {
            let ix = |k: usize| u32_at(data, idx + (t * 3 + k) * 4);
            b.m.indices.extend_from_slice(&[ix(0), ix(1), ix(2)]);
        }
        frames.push(b.finish());
    }
    Some((frames, cycle))
}

/// The colours of outfit `o` by zone (skin, pants, shirt, hair, shoes), as the base colour
/// texture the shared walk meshes read through their U coordinate (sRGB).
pub fn outfit_palette(o: &Outfit) -> ImageData {
    let cols = [o.skin * 1.5, o.pants * 1.5, o.shirt * 1.6, o.hair, Vec3::splat(0.012)];
    let enc = |c: f32| {
        let c = c.clamp(0.0, 1.0);
        let s = if c <= 0.003_130_8 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        };
        (s * 255.0).round() as u8
    };
    let w = ZONE_TEXELS * ZONES;
    let mut img = ImageData::new(w, 4);
    for y in 0..4 {
        for x in 0..w {
            let c = cols[(x / ZONE_TEXELS) as usize];
            img.set(x, y, [enc(c.x), enc(c.y), enc(c.z), 255]);
        }
    }
    img
}

/// The umbrella of outfit `o`, if it carries one (in the walker's frame).
pub fn umbrella_mesh(o: &Outfit) -> Option<MeshData> {
    let c = o.umbrella?;
    let mut b = MeshBuilder::new();
    umbrella(&mut b, c);
    Some(b.finish())
}

/// The fist of the umbrella walk's raised right hand, where it holds the shaft (walker space, metres:
/// printed by `tools/bake_human_blender.py ... hold`; it moves about 5 cm over the cycle).
pub const UMBRELLA_HAND: Vec3 = Vec3::new(-0.09, 1.2, 0.32);

/// A canopy (two-sided cone) on a thin shaft, the shaft in the raised right hand.
fn umbrella(b: &mut MeshBuilder, c: Vec3) {
    let (cx, cz) = (UMBRELLA_HAND.x, UMBRELLA_HAND.z);
    let grip = UMBRELLA_HAND.y - 0.12;
    b.cylinder(
        Vec3::new(cx, grip, cz),
        Vec3::Y,
        0.012,
        2.33 - grip,
        4,
        cell::STEEL,
        Vec4::new(0.3, 0.3, 0.3, 1.0),
    );
    // the handle under the hand
    b.cylinder(
        Vec3::new(cx, grip - 0.1, cz),
        Vec3::Y,
        0.02,
        0.12,
        6,
        cell::RUBBER,
        Vec4::ONE * 0.2,
    );
    let n = 12u32;
    let (apex, rim_y, r) = (Vec3::new(cx, 2.33, cz), 2.08f32, 0.62f32);
    let uv = cell_uv(cell::CONCRETE);
    let col = c.extend(1.0);
    for side in [1.0f32, -1.0] {
        let start = b.m.positions.len() as u32;
        b.push_vertex(apex, Vec3::Y * side, uv, col);
        for i in 0..n {
            let a = std::f32::consts::TAU * i as f32 / n as f32;
            let p = Vec3::new(cx + a.cos() * r, rim_y, cz + a.sin() * r);
            let nrm = Vec3::new(a.cos() * 0.4, 0.9, a.sin() * 0.4).normalize() * side;
            b.push_vertex(p, nrm, uv, col);
        }
        for i in 0..n {
            let (p, q) = (start + 1 + i, start + 1 + (i + 1) % n);
            if side > 0.0 {
                b.m.indices.extend_from_slice(&[start, q, p]);
            } else {
                b.m.indices.extend_from_slice(&[start, p, q]);
            }
        }
    }
}

/// The mesh of [`walk_cycle`]'s `frames` for a walk-cycle phase, or the standing one for `None`.
pub fn frame_index(phase: Option<f32>, frames: usize) -> usize {
    let walk = frames.saturating_sub(1).max(1);
    match phase {
        Some(p) => (p * walk as f32) as usize % walk,
        None => frames - 1,
    }
}

/// Position, yaw and the walk-cycle phase (0..1) of a walker at `time` (`None` while it stands
/// waiting); `cycle` is the ground distance of one full cycle.
pub fn pose(w: &Walker, time: f32, cycle: f32) -> (Vec3, f32, Option<f32>) {
    // `u` is the place on the path, `walked` the distance walked so far (the stride follows it,
    // so the legs move forward whichever way the walker heads)
    let (u, sign, walked) = match w.gate {
        None => {
            let s = w.phase + time * w.speed;
            let m = s.rem_euclid(2.0 * w.len);
            if m < w.len {
                (m, 1.0, s)
            } else {
                (2.0 * w.len - m, -1.0, s)
            }
        }
        Some(open) => {
            // one crossing per walk window, starting a moment after it opens, the other way
            // each time
            let since = time - open;
            let window = (since / SIGNAL_CYCLE).floor();
            let n = window as i64 + (w.phase * 7.0) as i64;
            let delay = w.walk_delay();
            let d = ((since.rem_euclid(SIGNAL_CYCLE) - delay) * w.speed).clamp(0.0, w.len);
            let walked = window * w.len + d;
            let (u, sign) = if n.rem_euclid(2) == 0 {
                (d, 1.0)
            } else {
                (w.len - d, -1.0)
            };
            if d <= 0.0 || d >= w.len {
                // waiting at the kerb: standing
                let f = w.axis * sign;
                return (w.origin + w.axis * u, f.x.atan2(f.z), None);
            }
            (u, sign, walked)
        }
    };
    let f = w.axis * sign;
    (
        w.origin + w.axis * u,
        f.x.atan2(f.z),
        Some((walked / cycle.max(0.1) + w.phase * 0.37).rem_euclid(1.0)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walk_cycle_has_the_loop_and_a_standing_frame() {
        let (frames, cycle) = walk_cycle(false).expect("baked walk");
        let (held, _) = walk_cycle(true).expect("baked umbrella walk");
        assert_eq!(held.len(), frames.len());
        assert_eq!(frames.len(), 24 * SUBFRAMES + 1);
        assert!((1.2..2.2).contains(&cycle), "stride {cycle}");
        let n = frames.len();
        assert_eq!(frame_index(None, n), n - 1);
        assert_eq!(frame_index(Some(0.0), n), 0);
        assert!(frame_index(Some(0.999), n) < n - 1);
        // every frame stands on the ground and is about 1.7 m tall
        for f in &frames {
            let (lo, hi) = f
                .positions
                .iter()
                .fold((f32::MAX, f32::MIN), |(lo, hi), p| (lo.min(p[1]), hi.max(p[1])));
            assert!(lo.abs() < 0.01 && (1.6..1.8).contains(&hi), "{lo} {hi}");
        }
    }
}
