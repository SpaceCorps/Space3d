//! Street furniture and vehicles, built from the palette cells (see `procgen::cell`).

use crate::mesh::{MeshBuilder, sec};
use crate::procgen::cell;
use space3d::prelude::*;

const WHITE: Vec4 = Vec4::ONE;

/// A city bus facing +Z at the origin (11 m).
pub fn add_bus(b: &mut MeshBuilder) {
    let c = Vec4::new(0.05, 0.14, 0.38, 1.0);
    b.loft(
        &[
            sec(-5.5, 0.43, 3.05, 1.13, 1.12),
            sec(-5.34, 0.34, 3.26, 1.275, 1.23),
            sec(5.28, 0.34, 3.26, 1.275, 1.23),
            sec(5.5, 0.48, 3.05, 1.15, 1.12),
        ],
        &[cell::CAR_PAINT; 3],
        cell::CAR_PAINT,
        cell::RUBBER,
        c,
    );
    b.box_cell(
        Vec3::new(-1.11, 1.36, -5.52),
        Vec3::new(1.11, 2.88, -5.5),
        cell::GLASS,
        WHITE,
    );
    b.box_cell(
        Vec3::new(-1.16, 0.4, -5.54),
        Vec3::new(1.16, 0.57, -5.3),
        cell::RUBBER,
        WHITE,
    );
    b.box_cell(
        Vec3::new(-0.88, 3.21, -3.15),
        Vec3::new(0.88, 3.49, 1.92),
        cell::STEEL,
        WHITE,
    );
    for i in 0..6 {
        let y = 0.72 + 0.07 * i as f32;
        b.box_cell(
            Vec3::new(-0.72, y, -5.515),
            Vec3::new(0.72, y + 0.035, -5.5),
            cell::RUBBER,
            WHITE,
        );
    }
    // Recessed door glazing, a lit clerestory and rubber surrounds.
    for side in [-1.0, 1.0] {
        let mut strip = |y: f32, h: f32, z: f32, w: f32, x: f32, cell| {
            let x0 = side * x;
            b.box_cell(
                Vec3::new(x0 - 0.014, y, z),
                Vec3::new(x0 + 0.014, y + h, z + w),
                cell,
                WHITE,
            );
        };
        strip(1.32, 1.48, -5.22, 10.42, 1.264, cell::RUBBER);
        strip(1.14, 0.07, -5.18, 10.32, 1.275, cell::STEEL);
        for i in 0..8 {
            let z = -5.1 + i as f32 * 1.28;
            let door = side < 0. && (i == 7 || i == 3);
            if door {
                strip(0.39, 1.03, z, 1.2, 1.273, cell::RUBBER);
            }
            for j in 0..2 {
                let start = z + 0.6 * j as f32;
                strip(
                    if door { 0.56 } else { 1.42 },
                    if door { 2.0 } else { 1.14 },
                    start,
                    0.568,
                    1.28,
                    cell::GLASS,
                );
            }
            strip(2.60, 0.089, z, 1.17, 1.279, cell::BUS_WINDOW);
        }
        let x = side * 1.34;
        b.box_cell(
            Vec3::new(x - 0.18, 2.52, 5.30),
            Vec3::new(x + 0.18, 2.57, 5.41),
            cell::STEEL,
            WHITE,
        );
        b.box_cell(
            Vec3::new(x - 0.07, 2.10, 5.34),
            Vec3::new(x + 0.07, 2.56, 5.47),
            cell::RUBBER,
            WHITE,
        );
    }
    b.box_cell(
        Vec3::new(-1.106, 1.18, 5.495),
        Vec3::new(1.106, 2.99, 5.52),
        cell::RUBBER,
        WHITE,
    );
    for side in [-1.0, 1.0] {
        let (lo, hi) = if side > 0.0 { (0.017, 1.08) } else { (-1.08, -0.017) };
        b.box_cell(
            Vec3::new(lo, 1.25, 5.519),
            Vec3::new(hi, 2.69, 5.537),
            cell::GLASS,
            WHITE,
        );
        let x = side * 0.902;
        b.box_cell(
            Vec3::new(x - 0.22, 0.61, 5.50),
            Vec3::new(x + 0.22, 0.99, 5.53),
            cell::RUBBER,
            WHITE,
        );
        b.box_cell(
            Vec3::new(x - 0.18, 0.81, 5.53),
            Vec3::new(x + 0.18, 0.91, 5.54),
            cell::HEADLIGHT,
            WHITE,
        );
        b.box_cell(
            Vec3::new(x - 0.16, 0.77, -5.53),
            Vec3::new(x + 0.16, 1.16, -5.5),
            cell::RED,
            WHITE,
        );
    }
    b.box_cell(
        Vec3::new(-0.54, 0.60, 5.495),
        Vec3::new(0.54, 0.81, 5.515),
        cell::RUBBER,
        WHITE,
    );
    b.box_cell(
        Vec3::new(-0.24, 0.65, 5.511),
        Vec3::new(0.24, 0.76, 5.524),
        cell::PAINT_WHITE,
        WHITE,
    );
    for i in 0..14 {
        let x = -0.84 + i as f32 * 0.118;
        if i != 3 {
            b.box_cell(
                Vec3::new(x, 2.80, 5.52),
                Vec3::new(x + 0.083, 2.90, 5.53),
                cell::AMBER,
                WHITE,
            );
        }
    }
}
pub fn bus_indicator(side: f32) -> MeshData {
    let mut b = MeshBuilder::new();
    for (x, y, z, w, h, d) in [
        (1.016, 0.727, 5.538, 0.19, 0.086, 0.017),
        (0.902, 1.095, -5.538, 0.27, 0.102, 0.017),
        (1.294, 1.14, 4.78, 0.025, 0.072, 0.16),
        (1.294, 1.14, -4.78, 0.025, 0.072, 0.16),
    ] {
        let p = Vec3::new(x * side, y, z);
        let half = Vec3::new(w, h, d) * 0.5;
        b.box_cell(p - half, p + half, cell::AMBER, WHITE);
    }
    b.finish()
}

pub fn bus_wheel(side: f32) -> MeshData {
    let mut b = MeshBuilder::new();
    b.xform = Mat4::from_translation(Vec3::X * (-side * 1.14));
    let out = Vec3::X * side;
    b.cylinder(out, out, 0.5, 0.28, 28, cell::RUBBER, WHITE);
    b.cylinder(out * 1.28, out, 0.31, 0.02, 24, cell::STEEL, WHITE);
    b.cylinder(out * 1.30, out, 0.115, 0.04, 12, cell::STEEL, WHITE);
    for i in 0..8 {
        let a = i as f32 * std::f32::consts::TAU / 8.;
        let hub = out * 1.301 + Vec3::new(0., a.cos(), a.sin()) * 0.215;
        b.cylinder(hub, out, 0.042, 0.003, 6, cell::RUBBER, WHITE);
    }
    b.finish()
}

/// A street lamp on a sidewalk: pole at `p` (ground), the arm reaching `out` (a unit axis
/// direction, toward the road). Returns the position of the lamp.
pub fn add_street_lamp(b: &mut MeshBuilder, p: Vec3, out: Vec3) -> Vec3 {
    let h = 8.2;
    b.cylinder(p, Vec3::Y, 0.1, h, 8, cell::STEEL, WHITE);
    b.cylinder(p, Vec3::Y, 0.16, 0.5, 8, cell::STEEL, WHITE);
    let reach = 2.6;
    let end = p + out * reach;
    let arm_min = Vec3::new(p.x.min(end.x) - 0.05, h - 0.1, p.z.min(end.z) - 0.05);
    let arm_max = Vec3::new(p.x.max(end.x) + 0.05, h + 0.02, p.z.max(end.z) + 0.05);
    b.box_cell(arm_min, arm_max, cell::STEEL, WHITE);
    // the head: a flat box with the lamp on its underside
    let hc = p + out * (reach - 0.3);
    let half = if out.x.abs() > 0.5 {
        Vec3::new(0.5, 0.08, 0.2)
    } else {
        Vec3::new(0.2, 0.08, 0.5)
    };
    let min = Vec3::new(hc.x - half.x, h - 0.2, hc.z - half.z);
    let max = Vec3::new(hc.x + half.x, h - 0.04, hc.z + half.z);
    b.box_cells(
        min,
        max,
        [
            cell::STEEL,
            cell::STEEL,
            cell::STEEL,
            cell::LAMP_WARM,
            cell::STEEL,
            cell::STEEL,
        ],
        WHITE,
    );
    Vec3::new(hc.x, h - 0.4, hc.z)
}

/// Just the head of a signal (on the pole at `p`).
pub fn add_signal_head(b: &mut MeshBuilder, p: Vec3, face: Vec3, state: u32) -> Vec3 {
    let center = p + face * 0.38 + Vec3::Y * 4.4;
    let half = if face.x.abs() > 0.5 {
        Vec3::new(0.15, 0.55, 0.19)
    } else {
        Vec3::new(0.19, 0.55, 0.15)
    };
    b.box_cell(center - half, center + half, cell::RUBBER, WHITE);
    for k in 0..3u32 {
        let y = center.y + 0.36 - 0.36 * k as f32;
        let on = k == state;
        let cell_id = if !on {
            cell::GLASS
        } else {
            [cell::RED, cell::AMBER, cell::GREEN][k as usize]
        };
        let c = Vec3::new(center.x, y, center.z) + face * (half.x.max(half.z) + 0.01);
        let r = if face.x.abs() > 0.5 {
            Vec3::new(0.012, 0.11, 0.11)
        } else {
            Vec3::new(0.11, 0.11, 0.012)
        };
        b.box_cell(c - r, c + r, cell_id, WHITE);
    }
    Vec3::new(center.x, center.y + 0.36 - 0.36 * state as f32, center.z) + face * 0.3
}
