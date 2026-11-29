//! Pedestrians: the CC0 "Animated Human" by Quaternius (rigged mesh), its skeleton posed with a
//! walk cycle and skinned into 12 baked frames (`assets/models/quaternius_human_walk.bin`, made
//! by `tools/bake_human.py`; a colour zone per vertex), recoloured per outfit. Each walker swaps
//! between the frames by the distance it has walked, so legs and arms swing in step with the
//! ground. Umbrellas are procedural.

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

/// One walk cycle of the human in outfit `o`: the baked frames (see `tools/bake_human.py`:
/// the CC0 skeleton posed with a procedural walk, skinned on the CPU) and the ground distance
/// one full cycle covers, so the feet do not slide.
pub fn walk_cycle(o: &Outfit) -> Option<(Vec<MeshData>, f32)> {
    let data: &[u8] = asset!("models/quaternius_human_walk.bin")?;
    let (nv, ni, nf) = (
        u32_at(data, 0) as usize,
        u32_at(data, 4) as usize,
        u32_at(data, 8) as usize,
    );
    let cycle = f32_at(data, 12);
    let zones = 16;
    let idx = zones + nv * 4;
    let pos = idx + ni * 4;
    let nrm = pos + nf * nv * 6;
    let uv = cell_uv(cell::CONCRETE);
    let mut frames = Vec::with_capacity(nf);
    for f in 0..nf {
        let mut b = MeshBuilder::new();
        for i in 0..nv {
            let at = pos + (f * nv + i) * 6;
            let na = nrm + (f * nv + i) * 4;
            let n = Vec3::new(
                f32::from(data[na] as i8),
                f32::from(data[na + 1] as i8),
                f32::from(data[na + 2] as i8),
            )
            .normalize_or_zero();
            let col = match data[zones + i * 4] {
                0 => o.skin * 1.5,
                1 => o.pants * 1.5,
                2 => o.shirt * 1.6,
                3 => o.hair,
                _ => Vec3::splat(0.012),
            };
            b.push_vertex(
                Vec3::new(i16_at(data, at), i16_at(data, at + 2), i16_at(data, at + 4)),
                n,
                uv,
                col.extend(1.0),
            );
        }
        for t in 0..ni / 3 {
            let ix = |k: usize| u32_at(data, idx + (t * 3 + k) * 4);
            b.m.indices.extend_from_slice(&[ix(0), ix(1), ix(2)]);
        }
        if let Some(c) = o.umbrella {
            umbrella(&mut b, c);
        }
        frames.push(b.finish());
    }
    Some((frames, cycle))
}

/// A canopy (two-sided cone) on a thin shaft, held over the right shoulder.
fn umbrella(b: &mut MeshBuilder, c: Vec3) {
    let (cx, cz) = (0.28f32, 0.05f32);
    b.cylinder(
        Vec3::new(cx, 1.0, cz),
        Vec3::Y,
        0.012,
        1.25,
        4,
        cell::STEEL,
        Vec4::new(0.3, 0.3, 0.3, 1.0),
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

/// Position, yaw and the walk-cycle phase (0..1) of a walker at `time`; `cycle` is the ground
/// distance of one full cycle.
pub fn pose(w: &Walker, time: f32, cycle: f32) -> (Vec3, f32, f32) {
    let s = (w.phase + time * w.speed).rem_euclid(2.0 * w.len);
    let (u, sign) = if s < w.len { (s, 1.0) } else { (2.0 * w.len - s, -1.0) };
    let f = w.axis * sign;
    (
        w.origin + w.axis * u,
        f.x.atan2(f.z),
        (u / cycle.max(0.1) + w.phase * 0.37).rem_euclid(1.0),
    )
}
