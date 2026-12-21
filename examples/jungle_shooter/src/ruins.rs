//! What was built here: a stepped temple, the skeletons of five towers the forest has half
//! swallowed, a plaza with pillars and broken walls, a bridge over the stream and the supplies
//! left at the landing site.

use crate::collide::{Solid, Surface};
use crate::flora::{clump, hanging_vine};
use crate::materials::Mat;
use crate::math::{Rng, smoothstep};
use crate::mesh::{Mesh, jitter};
use crate::terrain;
use space3d::prelude::*;

/// The temple's middle.
pub const TEMPLE: Vec3 = Vec3::new(0.0, 0.0, -52.0);
const TIERS: u32 = 7;
const TIER_H: f32 = 3.6;
const FLOOR_H: f32 = 4.0;

/// A tower: middle, half widths, height, and the side its stairs climb (0 = no stairs).
struct Tower {
    x: f32,
    z: f32,
    w: f32,
    d: f32,
    height: f32,
    stairs: f32,
}

const TOWERS: [Tower; 5] = [
    Tower {
        x: -46.0,
        z: -14.0,
        w: 7.0,
        d: 7.0,
        height: 72.0,
        stairs: 1.0,
    },
    Tower {
        x: 47.0,
        z: -24.0,
        w: 7.5,
        d: 6.5,
        height: 96.0,
        stairs: -1.0,
    },
    Tower {
        x: -38.0,
        z: -80.0,
        w: 9.0,
        d: 8.0,
        height: 120.0,
        stairs: 0.0,
    },
    Tower {
        x: 42.0,
        z: -78.0,
        w: 7.0,
        d: 7.5,
        height: 80.0,
        stairs: 0.0,
    },
    Tower {
        x: 58.0,
        z: 40.0,
        w: 6.0,
        d: 6.0,
        height: 56.0,
        stairs: 0.0,
    },
];

/// Whether a building stands within `margin` of a point (nothing grows there).
pub fn occupied(x: f32, z: f32, margin: f32) -> bool {
    let inside =
        |x0: f32, x1: f32, z0: f32, z1: f32| x > x0 - margin && x < x1 + margin && z > z0 - margin && z < z1 + margin;
    let bridge = terrain::stream_z(0.0);
    inside(-22.6, 22.6, TEMPLE.z - 22.6, TEMPLE.z + 22.6)
        || inside(-5.2, 5.2, -30.0, -18.0)
        || inside(-2.2, 2.2, bridge - 6.5, bridge + 6.5)
        || TOWERS.iter().any(|t| {
            let (a, b) = (t.x - t.w - 0.8, t.x + t.w + 0.8);
            let (a, b) = (
                a - if t.stairs < 0.0 { 3.4 } else { 0.0 },
                b + if t.stairs > 0.0 { 3.4 } else { 0.0 },
            );
            inside(a, b, t.z - t.d - 0.8, t.z + t.d + 0.8)
        })
}

#[derive(Clone, Copy)]
pub struct Lamp {
    pub position: Vec3,
    pub color: Vec3,
    pub intensity: f32,
    pub range: f32,
}

pub struct Ruins {
    pub meshes: Vec<(Mat, MeshData)>,
    pub solids: Vec<Solid>,
    pub lamps: Vec<Lamp>,
    /// Where the temple's crystal floats.
    pub crystal: Vec3,
}

/// The meshes of one structure, one per material.
#[derive(Default)]
struct Part {
    stone: Mesh,
    concrete: Mesh,
    metal: Mesh,
    glow: Mesh,
    leaves: Mesh,
    vines: Mesh,
    ferns: Mesh,
}

impl Part {
    /// Weathering baked into the vertex colors: damp and dark near the ground, green on top.
    fn flush(mut self, out: &mut Vec<(Mat, MeshData)>, ground: f32) {
        let weather = |p: Vec3, n: Vec3| {
            let low = 1.0 - smoothstep(0.0, 3.5, p.y - ground);
            let mut k = Vec3::splat(1.0 - 0.3 * low);
            if n.y > 0.7 {
                let patch = crate::math::noise(p.x * 0.6, p.z * 0.6 + p.y * 0.2, 907);
                k *= Vec3::ONE.lerp(Vec3::new(0.55, 0.92, 0.38), smoothstep(0.3, 0.7, patch));
            }
            k
        };
        self.stone.shade(weather);
        self.concrete.shade(weather);
        for (mat, mesh) in [
            (Mat::Stone, self.stone),
            (Mat::Concrete, self.concrete),
            (Mat::Metal, self.metal),
            (Mat::Lamp, self.glow),
            (Mat::LeafB, self.leaves),
            (Mat::Vine, self.vines),
            (Mat::Fern, self.ferns),
        ] {
            if !mesh.is_empty() {
                out.push((mat, mesh.finish()));
            }
        }
    }
}

const WHITE: Vec4 = Vec4::ONE;
const RUST: Vec4 = Vec4::new(0.5, 0.28, 0.16, 1.0);

fn stone(p: &mut Part, solids: &mut Vec<Solid>, center: Vec3, half: Vec3, yaw: f32) {
    p.stone
        .oriented_box(center, half, Quat::from_rotation_y(yaw), 4.0, WHITE);
    solids.push(Solid::block(center, half, yaw, Surface::Stone));
}

fn rubble(p: &mut Part, rng: &mut Rng, around: Vec3, spread: f32, n: u32, size: f32) {
    for _ in 0..n {
        let a = rng.angle();
        let r = rng.f().sqrt() * spread;
        let (x, z) = (around.x + a.cos() * r, around.z + a.sin() * r);
        let s = size * rng.range(0.3, 1.0);
        let y = terrain::height(x, z) + s * 0.2;
        let rot = Quat::from_euler(EulerRot::YXZ, rng.angle(), rng.range(-0.5, 0.5), rng.range(-0.5, 0.5));
        let half = Vec3::new(s, s * rng.range(0.3, 0.7), s * rng.range(0.5, 1.0));
        let tint = Vec4::new(0.85, 0.83, 0.78, 1.0);
        p.stone.oriented_box(Vec3::new(x, y, z), half, rot, 3.0, tint);
    }
}

fn temple(out: &mut Vec<(Mat, MeshData)>, solids: &mut Vec<Solid>, lamps: &mut Vec<Lamp>) -> Vec3 {
    let mut rng = Rng::new(0x7E_4D);
    let mut p = Part::default();
    let c = TEMPLE;
    let tile = 4.0;
    for i in 0..TIERS {
        let h = 22.0 - 2.6 * i as f32;
        let y0 = TIER_H * i as f32;
        let y1 = y0 + TIER_H;
        let shade = 0.92 + 0.08 * (i % 2) as f32;
        let tint = Vec4::new(shade, shade, shade, 1.0);
        p.stone
            .cuboid(c + Vec3::Y * (y0 + 1.6), Vec3::new(h, 1.6, h), tile, tint);
        p.stone.cuboid(
            c + Vec3::Y * (y1 - 0.2),
            Vec3::new(h + 0.35, 0.2, h + 0.35),
            tile,
            WHITE,
        );
        solids.push(Solid::block(
            c + Vec3::Y * (y0 + 1.8),
            Vec3::new(h + 0.2, 1.8, h + 0.2),
            0.0,
            Surface::Stone,
        ));
        for face in 0..4 {
            let q = Quat::from_rotation_y(face as f32 * std::f32::consts::FRAC_PI_2);
            // Face 0 looks south (+z), where the stairs are.
            let mut along = -h + 1.7;
            while along <= h - 1.6 {
                if !(face == 0 && along.abs() < 5.8) {
                    let at = c + q * Vec3::new(along, y0 + 1.55, h + 0.12);
                    p.stone.oriented_box(at, Vec3::new(0.55, 1.55, 0.2), q, tile, WHITE);
                }
                along += 4.3;
            }
            // Creepers spilling over the ledge.
            for _ in 0..(h / 3.0) as u32 {
                let along = rng.range(-h, h);
                if face == 0 && along.abs() < 5.5 {
                    continue;
                }
                let top = c + q * Vec3::new(along, y1, h + 0.45);
                let long = rng.range(2.0, 6.5).min(y1);
                hanging_vine(&mut p.vines, &mut rng, top, long, 1.5);
                hanging_vine(&mut p.vines, &mut rng, top + q * Vec3::X * 0.58, long * 0.64, 1.25);
                if rng.chance(0.55) {
                    let at = c + q * Vec3::new(along + rng.range(-1.0, 1.0), y1 + 0.25, h - 0.3);
                    clump(&mut p.leaves, &mut rng, at, Vec3::new(1.7, 0.85, 1.6), 20, 0.75);
                }
            }
        }
        // Fallen blocks on the ledges.
        for _ in 0..5 {
            let q = Quat::from_rotation_y(rng.int(4) as f32 * std::f32::consts::FRAC_PI_2);
            let along = rng.range(-h + 1.0, h - 1.0);
            if along.abs() < 6.0 {
                continue;
            }
            let at = c + q * Vec3::new(along, y1 + 0.3, h - 1.1);
            let yaw = rng.angle();
            stone(&mut p, solids, at, Vec3::new(0.7, 0.35, 0.45), yaw);
        }
    }

    // The great stair.
    let (rise, run, steps) = (0.36, 0.38, 70u32);
    let top_z = c.z + 22.0 - 2.6 * (TIERS - 1) as f32 + 0.35;
    let bottom_z = top_z + steps as f32 * run;
    for i in 0..steps {
        let top = (i + 1) as f32 * rise;
        let z = bottom_z - (i as f32 + 0.5) * run;
        let tint = if i % 10 == 9 { 0.82 } else { 1.0 };
        let at = Vec3::new(c.x, top * 0.5, z);
        let half = Vec3::new(4.0, top * 0.5, run * 0.5);
        p.stone.cuboid(at, half, tile, Vec4::new(tint, tint, tint, 1.0));
        // Walked on the slope below, except the top step, which is the sill of the terrace.
        let step = Solid::block(at, half, 0.0, Surface::Stone);
        solids.push(if i + 1 < steps { step.unwalked() } else { step });
    }
    let climb = steps as f32 * rise;
    // Through the noses of the steps.
    solids.push(Solid::ramp(
        Vec3::new(c.x, 0.0, bottom_z + run),
        Vec3::new(c.x, climb, top_z + run),
        4.0,
        climb + 1.0,
        Surface::Stone,
    ));
    let length = Vec2::new(climb, steps as f32 * run).length();
    let slope = Quat::from_rotation_x((rise / run).atan());
    for side in [-4.55f32, 4.55] {
        let mid = Vec3::new(c.x + side, climb * 0.5 + 0.3, (top_z + bottom_z) * 0.5);
        p.stone
            .oriented_box(mid, Vec3::new(0.55, 0.5, length * 0.5 + 0.4), slope, tile, WHITE);
        for s in 0..14 {
            let top = (s as f32 + 1.0) * 5.0 * rise + 0.55;
            let z = bottom_z - (s as f32 + 0.5) * 5.0 * run;
            solids.push(Solid::block(
                Vec3::new(c.x + side, top * 0.5, z),
                Vec3::new(0.55, top * 0.5, 2.5 * run),
                0.0,
                Surface::Stone,
            ));
        }
        // Braziers at the foot.
        let at = Vec3::new(c.x + side * 1.35, 0.0, bottom_z + 0.4);
        stone(&mut p, solids, at + Vec3::Y * 1.0, Vec3::new(0.55, 1.0, 0.55), 0.0);
        stone(&mut p, solids, at + Vec3::Y * 2.15, Vec3::new(0.8, 0.15, 0.8), 0.0);
        p.glow.rock(at + Vec3::Y * 2.5, Vec3::splat(0.32), 3, 5, |_| {
            Vec4::new(1.0, 0.45, 0.12, 1.0)
        });
        lamps.push(Lamp {
            position: at + Vec3::Y * 2.9,
            color: Vec3::new(1.0, 0.48, 0.16),
            intensity: 30.0,
            range: 16.0,
        });
    }

    // The shrine on top.
    let top = TIERS as f32 * TIER_H;
    for (x, z) in [(-4.0, -4.0), (4.0, -4.0), (-4.0, 4.0), (4.0, 4.0)] {
        stone(
            &mut p,
            solids,
            c + Vec3::new(x, top + 2.4, z),
            Vec3::new(0.7, 2.4, 0.7),
            0.0,
        );
        stone(
            &mut p,
            solids,
            c + Vec3::new(x, top + 4.7, z),
            Vec3::new(0.95, 0.2, 0.95),
            0.0,
        );
    }
    stone(
        &mut p,
        solids,
        c + Vec3::new(0.0, top + 2.4, -4.4),
        Vec3::new(3.3, 2.4, 0.3),
        0.0,
    );
    for (half, y) in [(5.2, 5.3), (3.8, 6.2), (2.3, 7.3)] {
        stone(
            &mut p,
            solids,
            c + Vec3::Y * (top + y),
            Vec3::new(half, if y > 6.0 { 0.55 } else { 0.4 }, half),
            0.0,
        );
    }
    stone(
        &mut p,
        solids,
        c + Vec3::Y * (top + 0.45),
        Vec3::new(1.1, 0.45, 1.1),
        0.0,
    );
    for _ in 0..16 {
        let at = c + Vec3::new(rng.range(-5.2, 5.2), top + 5.7, rng.range(-5.2, 5.2));
        let long = rng.range(1.0, 4.5);
        hanging_vine(&mut p.vines, &mut rng, at, long, 1.2);
        clump(
            &mut p.leaves,
            &mut rng,
            at + Vec3::Y * 0.2,
            Vec3::new(1.3, 0.8, 1.3),
            9,
            0.6,
        );
    }
    let crystal = c + Vec3::Y * (top + 2.5);
    lamps.push(Lamp {
        position: crystal,
        color: Vec3::new(0.2, 0.95, 0.8),
        intensity: 90.0,
        range: 30.0,
    });

    rubble(&mut p, &mut rng, c + Vec3::new(-23.0, 0.0, 14.0), 4.0, 22, 1.1);
    rubble(&mut p, &mut rng, c + Vec3::new(23.0, 0.0, -2.0), 5.0, 26, 1.2);
    p.flush(out, 0.0);
    crystal
}

fn tower(out: &mut Vec<(Mat, MeshData)>, solids: &mut Vec<Solid>, t: &Tower, seed: u64) {
    let mut rng = Rng::new(seed);
    let mut p = Part::default();
    let base = terrain::height(t.x, t.z);
    let c = Vec3::new(t.x, base, t.z);
    let floors = (t.height / FLOOR_H) as u32;
    let tile = 3.2;
    let concrete = |p: &mut Part, solids: &mut Vec<Solid>, at: Vec3, half: Vec3, tint: f32| {
        p.concrete
            .cuboid(at, half, tile, Vec4::new(tint, tint, tint * 0.97, 1.0));
        solids.push(Solid::block(at, half, 0.0, Surface::Stone));
    };

    // The frame: nine columns, broken off at different heights.
    for i in -1..=1 {
        for j in -1..=1 {
            let x = i as f32 * (t.w - 0.45);
            let z = j as f32 * (t.d - 0.45);
            let corner = i != 0 && j != 0;
            let h = t.height + rng.range(-9.0, if corner { 3.0 } else { 0.0 });
            concrete(
                &mut p,
                solids,
                c + Vec3::new(x, h * 0.5 - 0.5, z),
                Vec3::new(0.38, h * 0.5 + 0.5, 0.38),
                0.95,
            );
            for k in 0..3 {
                let lean = Quat::from_euler(EulerRot::XYZ, rng.range(-0.4, 0.4), 0.0, rng.range(-0.4, 0.4));
                let long = rng.range(0.5, 1.7);
                let at = c + Vec3::new(x + 0.18 * (k as f32 - 1.0), h, z) + lean * (Vec3::Y * long * 0.5);
                p.metal
                    .oriented_box(at, Vec3::new(0.025, long * 0.5, 0.025), lean, 1.0, RUST);
            }
        }
    }

    for k in 1..=floors {
        let y = FLOOR_H * k as f32;
        let damage = smoothstep(0.5, 1.0, k as f32 / floors as f32);
        // The slab, in quarters that may have fallen in.
        for (qx, qz) in [(-0.5, -0.5), (0.5, -0.5), (-0.5, 0.5), (0.5, 0.5)] {
            let gone = k > 4 && (rng.chance(damage * 0.8) || rng.chance(0.08));
            let at = c + Vec3::new(qx * t.w, y, qz * t.d);
            if !gone {
                concrete(&mut p, solids, at, Vec3::new(t.w * 0.5, 0.16, t.d * 0.5), 1.0);
                continue;
            }
            for _ in 0..4 {
                let start = at + Vec3::new(qx.signum() * -t.w * 0.48, 0.0, rng.range(-t.d, t.d) * 0.4);
                let lean = Quat::from_rotation_z(qx.signum() * rng.range(0.1, 0.7));
                let dir = lean * Vec3::new(qx.signum(), 0.0, 0.0);
                let long = rng.range(0.7, 2.2);
                p.metal.oriented_box(
                    start + dir * long * 0.5,
                    Vec3::new(long * 0.5, 0.025, 0.025),
                    lean,
                    1.0,
                    RUST,
                );
            }
        }
        for face in 0..4 {
            let q = Quat::from_rotation_y(face as f32 * std::f32::consts::FRAC_PI_2);
            let (half_w, depth) = if face % 2 == 0 { (t.w, t.d) } else { (t.d, t.w) };
            let normal = q * Vec3::Z;
            // The side with the stairs stays open where they land.
            let stair_side = t.stairs != 0.0 && normal.x * t.stairs > 0.9 && k <= 4;
            if !rng.chance(damage * 0.55) {
                let at = c + q * Vec3::new(0.0, y - 0.32, depth - 0.14);
                p.concrete.oriented_box(
                    at,
                    Vec3::new(half_w, 0.22, 0.16),
                    q,
                    tile,
                    Vec4::new(0.82, 0.82, 0.8, 1.0),
                );
            }
            let bay = half_w * 2.0 / 3.0;
            for b in 0..3 {
                if stair_side {
                    continue;
                }
                let along = (b as f32 - 1.0) * bay;
                // Floor 1 of each tower is mostly open, for cover and a way in.
                let walled = if k == 1 { 0.3 } else { 0.55 * (1.0 - damage) };
                let low = FLOOR_H * (k - 1) as f32 + 0.16;
                let slab = |p: &mut Part, solids: &mut Vec<Solid>, x: f32, y0: f32, y1: f32, hw: f32| {
                    let at = c + q * Vec3::new(along + x, (y0 + y1) * 0.5, depth - 0.2);
                    let half = Vec3::new(hw, (y1 - y0) * 0.5, 0.15);
                    p.concrete
                        .oriented_box(at, half, q, tile, Vec4::new(0.95, 0.93, 0.9, 1.0));
                    let turned = if face % 2 == 0 {
                        half
                    } else {
                        Vec3::new(half.z, half.y, half.x)
                    };
                    solids.push(Solid::block(at, turned, 0.0, Surface::Stone));
                };
                let roll = rng.f();
                if roll < walled {
                    // A wall with a window.
                    slab(&mut p, solids, 0.0, low, low + 1.05, bay * 0.5);
                    slab(&mut p, solids, 0.0, y - 0.95, y - 0.16, bay * 0.5);
                    for side in [-1.0, 1.0] {
                        slab(&mut p, solids, side * (bay * 0.5 - 0.4), low + 1.05, y - 0.95, 0.4);
                    }
                } else if roll < walled + 0.22 * (1.0 - damage) {
                    let h = rng.range(0.6, 1.2);
                    slab(&mut p, solids, 0.0, low, low + h, bay * 0.5);
                }
            }
            if rng.chance(0.42) {
                let top = c + q * Vec3::new(rng.range(-half_w, half_w), y - 0.1, depth + 0.12);
                let long = rng.range(3.0, 15.0).min(y - 0.5);
                hanging_vine(&mut p.vines, &mut rng, top, long, 1.6);
                hanging_vine(&mut p.vines, &mut rng, top + q * Vec3::X * 0.9, long * 0.6, 1.2);
            }
            if !stair_side && rng.chance(0.2) {
                let at = c + q * Vec3::new(rng.range(-half_w, half_w) * 0.8, y + 0.35, depth - 0.3);
                clump(&mut p.leaves, &mut rng, at, Vec3::new(1.5, 0.9, 1.5), 16, 0.65);
                for j in 0..5 {
                    let spread = (j as f32 - 2.0) * 0.5;
                    let dir = q * (Quat::from_rotation_y(spread) * Vec3::Z) + Vec3::Y * 0.5;
                    p.ferns.frond(at, dir, 1.5, 0.65, 2.2, 0.2, 5, Vec3::splat(0.9));
                }
            }
        }
        // A tree that took root on a high floor.
        if k > floors / 3 && rng.chance(0.08) {
            let side = if rng.chance(0.5) { 1.0 } else { -1.0 };
            let at = c + Vec3::new(side * (t.w - 0.5), y, rng.range(-t.d, t.d) * 0.7);
            let end = at + Vec3::new(side * 2.4, 3.2, rng.range(-1.0, 1.0));
            p.vines.tube(
                &[at, at.lerp(end, 0.5) + Vec3::Y * 0.5, end],
                &[0.22, 0.15, 0.06],
                6,
                1.0,
                1.5,
                |_, _| Vec4::new(0.4, 0.3, 0.2, 1.0),
            );
            clump(&mut p.leaves, &mut rng, end, Vec3::new(2.4, 1.6, 2.4), 26, 0.95);
        }
    }

    // A mast on the top.
    let mast = c + Vec3::Y * t.height;
    p.metal.tube(
        &[mast, mast + Vec3::new(0.4, 9.0, 0.0)],
        &[0.18, 0.05],
        5,
        1.0,
        1.0,
        |_, _| RUST,
    );
    for k in 1..4 {
        p.metal.cuboid(
            mast + Vec3::new(0.1 * k as f32, k as f32 * 2.2, 0.0),
            Vec3::new(1.2 - 0.2 * k as f32, 0.04, 0.04),
            1.0,
            RUST,
        );
    }

    // Stairs climbing outside, three floors up.
    if t.stairs != 0.0 {
        let s = t.stairs;
        let face_x = t.x + s * t.w;
        for k in 0..3u32 {
            let dir = if k % 2 == 0 { 1.0 } else { -1.0 };
            let strip = face_x + s * (0.9 + 1.8 * (k % 2) as f32);
            let from = if k == 0 { base } else { base + FLOOR_H * k as f32 + 0.16 };
            let to = base + FLOOR_H * (k + 1) as f32 + 0.16;
            let n = 11;
            for j in 0..n {
                let top = from + (to - from) * (j + 1) as f32 / n as f32;
                let z = t.z + dir * (-2.75 + 0.5 * (j as f32 + 0.5));
                let at = Vec3::new(strip, top - 0.19, z);
                let half = Vec3::new(0.88, 0.19, 0.27);
                p.metal.cuboid(at, half, 1.5, Vec4::new(0.55, 0.52, 0.45, 1.0));
                let step = Solid::block(at, half, 0.0, Surface::Metal);
                solids.push(if j + 1 < n { step.unwalked() } else { step });
                if j % 3 == 0 {
                    let post = Vec3::new(strip + s * 0.85, top + 0.5, z);
                    p.metal.cuboid(post, Vec3::new(0.035, 0.5, 0.035), 1.0, RUST);
                }
            }
            // The slope the flight is walked on, through the noses of its steps.
            solids.push(Solid::ramp(
                Vec3::new(strip, from, t.z - dir * 3.25),
                Vec3::new(strip, to, t.z + dir * 2.25),
                0.88,
                0.4,
                Surface::Metal,
            ));
            let landing = Vec3::new(face_x + s * 1.8, to - 0.16, t.z + dir * 3.75);
            let half = Vec3::new(1.8, 0.16, 1.02);
            p.metal.cuboid(landing, half, 1.5, Vec4::new(0.55, 0.52, 0.45, 1.0));
            solids.push(Solid::block(landing, half, 0.0, Surface::Metal));
        }
    }

    // Rubble at the foot, and growth on the ground floor.
    for corner in [(-1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        let at = c + Vec3::new(corner.0 * (t.w + 1.2), 0.0, corner.1 * (t.d + 0.8));
        rubble(&mut p, &mut rng, at, 2.2, 12, 0.8);
        clump(
            &mut p.leaves,
            &mut rng,
            at + Vec3::Y * 0.5,
            Vec3::new(1.6, 0.8, 1.6),
            18,
            0.6,
        );
    }
    for _ in 0..24 {
        let x = rng.range(-t.w, t.w);
        let h = rng.range(4.0, 14.0);
        let q = Quat::from_rotation_y(rng.int(4) as f32 * std::f32::consts::FRAC_PI_2);
        let depth = if (q * Vec3::Z).x.abs() > 0.5 { t.w } else { t.d };
        let at = c + q * Vec3::new(x.clamp(-depth, depth), h, depth + 0.06);
        if t.stairs != 0.0 && (q * Vec3::Z).x * t.stairs > 0.9 {
            continue;
        }
        let tint = jitter(&mut rng, Vec3::splat(0.85), 0.12);
        p.vines.card(at, q * Vec3::X * 1.1, Vec3::Y * 1.8, q * Vec3::Z, tint);
    }
    p.flush(out, base);
}

fn plaza(out: &mut Vec<(Mat, MeshData)>, solids: &mut Vec<Solid>, lamps: &mut Vec<Lamp>) {
    let mut rng = Rng::new(0x0009_1A2A);
    let mut p = Part::default();

    // Paving, much of it heaved up or gone.
    let step = 2.1;
    for j in 0..14 {
        for i in -10..=10 {
            let x = i as f32 * step;
            let z = -19.0 + j as f32 * step;
            if (x * x + (z + 22.0).powi(2)).sqrt() > 24.5 || rng.chance(0.2) || occupied(x, z, 0.5) {
                continue;
            }
            let y = terrain::height(x, z) + rng.range(-0.07, 0.0);
            let rot = Quat::from_euler(
                EulerRot::YXZ,
                rng.range(-0.04, 0.04),
                rng.range(-0.025, 0.025),
                rng.range(-0.025, 0.025),
            );
            let t = rng.range(0.72, 1.0);
            p.stone.oriented_box(
                Vec3::new(x, y, z),
                Vec3::new(1.0, 0.11, 1.0),
                rot,
                4.0,
                Vec4::new(t, t, t * 0.95, 1.0),
            );
        }
    }

    // Two rows of pillars up to the temple.
    for (k, (x, z)) in [
        (-11.0, -17.0),
        (11.0, -17.0),
        (-11.0, -10.0),
        (11.0, -10.0),
        (-11.0, -3.0),
        (11.0, -3.0),
        (-19.0, -19.0),
        (19.0, -19.0),
        (-19.0, -9.0),
        (19.0, -9.0),
    ]
    .into_iter()
    .enumerate()
    {
        let h: f32 = [8.0, 8.0, 3.1, 8.0, 8.0, 1.8, 5.5, 2.4, 8.0, 6.2][k];
        let y = terrain::height(x, z);
        let at = Vec3::new(x, y, z);
        stone(&mut p, solids, at + Vec3::Y * 0.25, Vec3::new(1.0, 0.3, 1.0), 0.0);
        stone(
            &mut p,
            solids,
            at + Vec3::Y * (h * 0.5),
            Vec3::new(0.65, h * 0.5, 0.65),
            0.0,
        );
        if h >= 8.0 {
            stone(
                &mut p,
                solids,
                at + Vec3::Y * (h + 0.22),
                Vec3::new(0.95, 0.25, 0.95),
                0.0,
            );
        } else {
            rubble(&mut p, &mut rng, at, 2.4, 7, 0.65);
        }
        for _ in 0..2 {
            let a = rng.int(4) as f32 * std::f32::consts::FRAC_PI_2;
            let n = Quat::from_rotation_y(a) * Vec3::Z;
            let tint = jitter(&mut rng, Vec3::splat(0.85), 0.1);
            let half = (h * 0.5).min(1.8);
            p.vines.card(
                at + n * 0.72 + Vec3::Y * (h - half),
                Quat::from_rotation_y(a) * Vec3::X * 0.7,
                Vec3::Y * half,
                n,
                tint,
            );
        }
    }

    // The gate at the end of the plaza.
    let gate_z = 8.0;
    let gy = terrain::height(0.0, gate_z);
    for x in [-4.6, 4.6] {
        stone(
            &mut p,
            solids,
            Vec3::new(x, gy + 3.8, gate_z),
            Vec3::new(1.1, 4.1, 1.1),
            0.0,
        );
        stone(
            &mut p,
            solids,
            Vec3::new(x, gy + 8.1, gate_z),
            Vec3::new(1.35, 0.25, 1.35),
            0.0,
        );
    }
    stone(
        &mut p,
        solids,
        Vec3::new(0.0, gy + 9.05, gate_z),
        Vec3::new(6.4, 0.75, 1.0),
        0.0,
    );
    stone(
        &mut p,
        solids,
        Vec3::new(0.0, gy + 10.2, gate_z),
        Vec3::new(3.2, 0.45, 0.85),
        0.0,
    );
    for _ in 0..14 {
        let at = Vec3::new(rng.range(-6.0, 6.0), gy + 8.3, gate_z + rng.range(-1.0, 1.1));
        let long = if at.x.abs() < 3.0 {
            rng.range(0.8, 3.5)
        } else {
            rng.range(2.0, 7.0)
        };
        hanging_vine(&mut p.vines, &mut rng, at, long, 1.1);
        clump(
            &mut p.leaves,
            &mut rng,
            at + Vec3::Y * 1.8,
            Vec3::new(1.2, 0.7, 1.2),
            10,
            0.55,
        );
    }

    // Broken walls to take cover behind: x, z, turn, length, height.
    for (x, z, yaw, length, height) in [
        (-7.0f32, -8.0f32, 0.2f32, 4.2f32, 1.2f32),
        (8.0, -12.0, -0.3, 3.6, 1.5),
        (-15.5, 0.0, 1.2, 5.0, 2.6),
        (15.0, -1.0, 1.9, 4.0, 1.1),
        (2.5, -1.5, 0.0, 2.6, 1.05),
        (-24.0, -26.0, 0.7, 6.0, 3.2),
        (25.0, -33.0, -0.9, 6.0, 2.8),
        (-10.0, 34.0, 0.4, 4.0, 1.2),
        (10.0, 37.0, -0.5, 4.5, 2.2),
        (-4.0, 43.0, 0.1, 3.0, 1.1),
        (30.0, 2.0, 1.4, 5.0, 2.0),
        (-30.0, 4.0, -1.2, 5.5, 2.4),
    ] {
        let along = Quat::from_rotation_y(yaw) * Vec3::X;
        let blocks = (length / 1.1).round() as i32;
        for b in 0..blocks {
            let o = (b as f32 - (blocks - 1) as f32 * 0.5) * 1.1;
            let at = Vec3::new(x, 0.0, z) + along * o;
            let y = terrain::height(at.x, at.z);
            let end = b == 0 || b == blocks - 1;
            let h = height
                * if end {
                    rng.range(0.55, 0.85)
                } else {
                    rng.range(0.85, 1.12)
                };
            stone(
                &mut p,
                solids,
                Vec3::new(at.x, y + h * 0.5 - 0.2, at.z),
                Vec3::new(0.56, h * 0.5 + 0.2, 0.4),
                yaw,
            );
        }
        rubble(&mut p, &mut rng, Vec3::new(x, 0.0, z), length * 0.6, 8, 0.4);
        let top = Vec3::new(x, terrain::height(x, z) + height, z);
        clump(&mut p.leaves, &mut rng, top, Vec3::new(0.9, 0.35, 0.6), 8, 0.35);
    }

    // The bridge.
    let mid = terrain::stream_z(0.0);
    for i in 0..9 {
        let z = mid + (i as f32 - 4.0) * 1.3;
        let arch = 0.42 * (1.0 - ((i as f32 - 4.0) / 4.5).powi(2));
        let at = Vec3::new(0.0, -0.24 + arch, z);
        stone(&mut p, solids, at, Vec3::new(1.8, 0.22, 0.66), rng.range(-0.03, 0.03));
        for x in [-1.65, 1.65] {
            if rng.chance(0.7) {
                stone(
                    &mut p,
                    solids,
                    at + Vec3::new(x, 0.55, 0.0),
                    Vec3::new(0.18, 0.34, 0.5),
                    0.0,
                );
            }
        }
    }
    for x in [-1.2, 1.2] {
        p.stone
            .cuboid(Vec3::new(x, -1.0, mid), Vec3::new(0.5, 0.8, 0.8), 4.0, WHITE);
    }

    // Supplies left at the landing site and around.
    let crate_at = |p: &mut Part, solids: &mut Vec<Solid>, x: f32, z: f32, level: f32, yaw: f32, size: f32| {
        let y = terrain::height(x, z) + size + level;
        let q = Quat::from_rotation_y(yaw);
        let at = Vec3::new(x, y, z);
        p.metal
            .oriented_box(at, Vec3::splat(size), q, size * 2.0, Vec4::new(0.42, 0.5, 0.32, 1.0));
        for dy in [-0.82, 0.82] {
            p.metal.oriented_box(
                at + Vec3::Y * size * dy,
                Vec3::new(size * 1.03, size * 0.09, size * 1.03),
                q,
                1.0,
                Vec4::new(0.3, 0.3, 0.28, 1.0),
            );
        }
        let strip = at + q * Vec3::new(0.0, size * 0.35, size * 1.01);
        p.glow.oriented_box(
            strip,
            Vec3::new(size * 0.45, size * 0.05, 0.01),
            q,
            1.0,
            Vec4::new(0.15, 0.75, 1.0, 1.0),
        );
        solids.push(Solid::block(at, Vec3::splat(size * 1.02), yaw, Surface::Metal));
    };
    crate_at(&mut p, solids, 4.6, 47.5, 0.0, 0.2, 0.6);
    crate_at(&mut p, solids, 5.9, 47.2, 0.0, -0.15, 0.6);
    crate_at(&mut p, solids, 5.2, 47.4, 1.2, 0.5, 0.45);
    crate_at(&mut p, solids, -5.5, 49.0, 0.0, 0.9, 0.55);
    crate_at(&mut p, solids, 13.0, -6.0, 0.0, 0.4, 0.6);
    crate_at(&mut p, solids, -13.5, -13.0, 0.0, -0.6, 0.55);
    crate_at(&mut p, solids, -12.6, -12.2, 0.0, 0.1, 0.4);
    crate_at(&mut p, solids, 6.0, 2.5, 0.0, 1.1, 0.5);

    // The landing beacon.
    let b = Vec3::new(-3.5, terrain::height(-3.5, 53.0), 53.0);
    p.metal
        .tube(&[b, b + Vec3::Y * 3.2], &[0.09, 0.05], 6, 1.0, 1.0, |_, _| RUST);
    p.glow.ellipsoid(
        b + Vec3::Y * 3.3,
        Vec3::splat(0.14),
        10,
        6,
        Vec4::new(1.0, 0.35, 0.08, 1.0),
    );
    solids.push(Solid::column(b, 0.12, 3.4, Surface::Metal));
    lamps.push(Lamp {
        position: b + Vec3::Y * 3.3,
        color: Vec3::new(1.0, 0.4, 0.1),
        intensity: 14.0,
        range: 10.0,
    });
    for t in &TOWERS[..2] {
        let y = terrain::height(t.x, t.z);
        let at = Vec3::new(t.x, y + 3.55, t.z);
        p.glow
            .cuboid(at, Vec3::new(0.9, 0.05, 0.12), 1.0, Vec4::new(0.55, 0.8, 1.0, 1.0));
        lamps.push(Lamp {
            position: at - Vec3::Y * 0.4,
            color: Vec3::new(0.5, 0.72, 1.0),
            intensity: 16.0,
            range: 12.0,
        });
    }
    p.flush(out, 0.0);
}

/// Everything built.
pub fn build() -> Ruins {
    let mut meshes = Vec::new();
    let mut solids = Vec::new();
    let mut lamps = Vec::new();
    let crystal = temple(&mut meshes, &mut solids, &mut lamps);
    for (i, t) in TOWERS.iter().enumerate() {
        tower(&mut meshes, &mut solids, t, 0x70_0E + i as u64);
    }
    plaza(&mut meshes, &mut solids, &mut lamps);
    Ruins {
        meshes,
        solids,
        lamps,
        crystal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collide::Solids;

    fn solids() -> Solids {
        let mut all = Solids::default();
        for s in build().solids {
            all.add(s);
        }
        all
    }

    /// Walk toward a point a little at a time, standing on whatever is below.
    fn walk(s: &Solids, from: Vec3, to: Vec2) -> Vec3 {
        let mut feet = from;
        for _ in 0..4000 {
            let d = to - Vec2::new(feet.x, feet.z);
            if d.length() < 0.05 {
                break;
            }
            feet = s.walk(feet, d.clamp_length_max(0.08), 0.35, 1.8);
            feet.y = s.floor(Vec2::new(feet.x, feet.z), 0.35, feet.y).0;
        }
        feet
    }

    #[test]
    fn the_temple_stair_can_be_climbed_to_the_top() {
        let s = solids();
        let end = walk(&s, Vec3::new(0.0, 0.0, -14.0), Vec2::new(0.0, -48.0));
        assert!((end.y - 25.2).abs() < 0.4, "{end}");
    }

    #[test]
    fn the_tower_stairs_reach_the_third_floor() {
        let s = solids();
        let t = &TOWERS[0];
        let base = terrain::height(t.x, t.z);
        let face = t.x + t.w;
        let mut feet = Vec3::new(face + 0.9, base, t.z - 4.2);
        feet.y = s.floor(Vec2::new(feet.x, feet.z), 0.35, feet.y + 0.3).0;
        for (x, z) in [(0.9, 3.8), (2.7, 3.8), (2.7, -3.8), (0.9, -3.8), (0.9, 3.8)] {
            feet = walk(&s, feet, Vec2::new(face + x, t.z + z));
        }
        assert!((feet.y - (base + 12.16)).abs() < 0.5, "{feet} base {base}");
    }
}
