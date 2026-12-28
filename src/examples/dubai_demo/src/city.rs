//! The plan of the city and its meshes, all in metres: Burj Khalifa stands at the origin, the
//! lake lies south of it (+Z), Sheikh Zayed Road passes to the north. The proportions follow the
//! real place; the plan itself is simplified and made up here, not taken from map data.

use crate::geometry::{MeshBuilder, light, mirrored, random, rectangle, round};
use space3d::prelude::*;
use std::f32::consts::TAU;

/// The middle of the lake (XZ).
pub const LAKE: Vec2 = Vec2::new(0.0, 255.0);
/// The water's height; the shore is at 0.
pub const WATER: f32 = -1.5;
/// Burj Khalifa's height.
pub const BURJ_HEIGHT: f32 = 828.0;

/// Sheikh Zayed Road's distance north of the tower and its width.
const HIGHWAY_Z: f32 = -430.0;
const HIGHWAY_WIDTH: f32 = 56.0;
/// How far the generated blocks reach.
const REACH: f32 = 1500.0;

/// The distance of the shore from [`LAKE`] in the direction `angle`.
pub fn shore(angle: f32) -> f32 {
    let (s, c) = angle.sin_cos();
    let ellipse = 1.0 / ((c / 235.0).powi(2) + (s / 118.0).powi(2)).sqrt();
    ellipse * (1.0 + 0.10 * (angle * 3.0 + 0.6).sin() + 0.05 * (angle * 5.0).sin())
}

/// The shore line pushed `out` metres outward.
fn shore_line(out: f32, points: u32) -> Vec<Vec2> {
    (0..points)
        .map(|i| {
            let a = -(i as f32) / points as f32 * TAU;
            LAKE + Vec2::from_angle(a) * (shore(a) + out)
        })
        .collect()
}

/// Whether `p` is on the lake.
#[cfg(test)]
pub fn on_lake(p: Vec2) -> bool {
    let d = p - LAKE;
    d.length() < shore(d.to_angle())
}

/// The boulevard's width.
const BOULEVARD_WIDTH: f32 = 24.0;

/// The boulevard that loops around the tower and the lake.
fn boulevard() -> Vec<Vec2> {
    (0..72)
        .map(|i| {
            let a = -(i as f32) / 72.0 * TAU;
            Vec2::new(0.0, 120.0) + Vec2::new(a.cos() * 390.0, a.sin() * 420.0)
        })
        .collect()
}

/// The straight streets: a point, whether they run along Z, and their width.
const STREETS: [(f32, bool, f32); 8] = [
    (-1130.0, true, 22.0),
    (-640.0, true, 26.0),
    (640.0, true, 26.0),
    (1130.0, true, 22.0),
    (-960.0, false, 22.0),
    (-690.0, false, 22.0),
    (720.0, false, 26.0),
    (1150.0, false, 22.0),
];

/// Whether a building of half-size `r` can stand at `p`.
fn buildable(p: Vec2, r: f32) -> bool {
    let q = (p - Vec2::new(0.0, 120.0)) / Vec2::new(390.0, 420.0);
    // Everything inside the boulevard is laid out by hand; south of it stays low for the view.
    let outside = q.length() > 1.0 + (r + 18.0) / 390.0;
    let view = p.x.abs() < 170.0 + (p.y - 540.0).max(0.0) * 0.28 && p.y > 300.0;
    let highway = (p.y - HIGHWAY_Z).abs() < HIGHWAY_WIDTH * 0.5 + r + 8.0;
    let street = STREETS.iter().any(|&(at, along_z, width)| {
        let d = if along_z { p.x - at } else { p.y - at };
        d.abs() < width * 0.5 + r + 4.0
    });
    outside && !view && !highway && !street
}

/// What the scene is made of. Each field is one draw call.
pub struct CityMeshes {
    pub burj: MeshData,
    pub towers: MeshData,
    /// Unlit lights: crowns, lamps, beacons.
    pub glow: MeshData,
    pub ground: MeshData,
    pub roads: MeshData,
    pub water: MeshData,
    /// The mirror images of the first three, seen through the lake's surface.
    pub burj_mirror: MeshData,
    pub towers_mirror: MeshData,
    pub glow_mirror: MeshData,
}

/// Generate the city (compute pool).
pub fn generate() -> CityMeshes {
    let mut glow = MeshBuilder::default();
    let burj = burj(&mut glow);
    let mut towers = MeshBuilder::default();
    landmarks(&mut towers, &mut glow);
    blocks(&mut towers, &mut glow);
    promenade(&mut glow);
    let (burj, towers, glow) = (burj.data, towers.data, glow.data);
    CityMeshes {
        burj_mirror: mirrored(&burj, WATER),
        towers_mirror: mirrored(&towers, WATER),
        glow_mirror: mirrored(&glow, WATER),
        burj,
        towers,
        glow,
        ground: ground(),
        roads: roads(),
        water: water(),
    }
}

/// The steps of Burj Khalifa: 27 of them, spiralling up the three wings.
const STEPS: u32 = 27;

/// The height of step `k` (0 the lowest) and how far its wing reaches from the middle.
fn step(k: u32) -> (f32, f32) {
    let t = k as f32 / (STEPS - 1) as f32;
    (95.0 + 495.0 * t.powf(0.92), 52.0 - 37.0 * t)
}

/// Burj Khalifa: three wings around a core, each stepping back in turn, and the spire. The vertex
/// color carries the step's top and foot (kilometres) for the shader's floodlights.
fn burj(glow: &mut MeshBuilder) -> MeshBuilder {
    let mut m = MeshBuilder::default();
    let podium = round(Vec2::ZERO, 74.0, 36);
    m.prism(&podium, Vec2::ZERO, 0.0, 9.0, 0.97, Vec4::new(0.009, 0.0, 0.0, 1.0));
    for k in 0..STEPS {
        let (top, reach) = step(k);
        // The step below on the same wing is where this one comes out into the open.
        let foot = if k >= 3 { step(k - 3).0 } else { 0.0 };
        let wing = (k % 3) as f32 * TAU / 3.0 + TAU / 4.0;
        let half = 8.5 - 2.5 * k as f32 / STEPS as f32;
        // A straight wing with a round nose.
        let mut outline = vec![Vec2::new(0.0, half), Vec2::new(reach - half, half)];
        for i in 1..6 {
            let a = TAU / 4.0 - i as f32 / 6.0 * TAU / 2.0;
            outline.push(Vec2::new(reach - half, 0.0) + Vec2::from_angle(a) * half);
        }
        outline.extend([Vec2::new(reach - half, -half), Vec2::new(0.0, -half)]);
        let turn = Vec2::from_angle(wing);
        let outline: Vec<Vec2> = outline.into_iter().map(|p| turn.rotate(p)).collect();
        let color = Vec4::new(top / 1000.0, foot / 1000.0, k as f32 / STEPS as f32, 1.0);
        m.prism(&outline, turn * reach * 0.5, 0.0, top, 1.0, color);
    }
    let mut foot = 0.0;
    for (radius, top) in [(11.5, 612.0), (8.0, 655.0), (5.2, 705.0), (3.0, 755.0), (1.5, 800.0)] {
        let color = Vec4::new(top / 1000.0, foot / 1000.0, 0.99, 1.0);
        m.prism(&round(Vec2::ZERO, radius, 14), Vec2::ZERO, foot, top, 1.0, color);
        foot = top;
    }
    let needle = light(1.7, 1.8, 2.0);
    glow.prism(&round(Vec2::ZERO, 0.8, 6), Vec2::ZERO, 800.0, BURJ_HEIGHT, 0.4, needle);
    glow.cuboid(Vec3::Y * BURJ_HEIGHT, Vec3::splat(2.2), RED);
    m
}

/// Lights, as [`light`] codes them: aviation beacons (red 9.5) and warm lamps (3.4, 1.9, 0.8).
const RED: Vec4 = Vec4::new(0.975, 0.224, 0.173, 1.0);
const WARM: Vec4 = Vec4::new(0.583, 0.436, 0.283, 1.0);

/// The buildings that make the lake recognisable, in rough proportions: the long mall on the east
/// shore, the sand-colored souk on the west one, and the hotel tower with its lit crown.
fn landmarks(m: &mut MeshBuilder, glow: &mut MeshBuilder) {
    let sand = Vec4::new(0.34, 0.24, 0.14, 0.13);
    let pale = Vec4::new(0.22, 0.21, 0.2, 0.57);
    let mall = Vec2::new(308.0, 150.0);
    m.prism(
        &rectangle(mall, Vec2::new(74.0, 230.0), 0.0),
        mall,
        0.0,
        27.0,
        1.0,
        pale,
    );
    let upper = mall + Vec2::new(8.0, -25.0);
    m.prism(
        &rectangle(upper, Vec2::new(52.0, 140.0), 0.0),
        upper,
        27.0,
        36.0,
        1.0,
        pale,
    );
    for (x, z, w, d, h) in [
        (-262.0, 180.0, 46.0, 60.0, 17.0),
        (-282.0, 240.0, 40.0, 54.0, 22.0),
        (-280.0, 305.0, 44.0, 60.0, 16.0),
        (-258.0, 150.0, 14.0, 14.0, 31.0),
        (-262.0, 272.0, 12.0, 12.0, 35.0),
    ] {
        let c = Vec2::new(x, z);
        m.prism(&rectangle(c, Vec2::new(w, d), -0.15), c, 0.0, h, 1.0, sand);
        glow.cuboid(Vec3::new(x, h + 0.4, z), Vec3::new(w * 0.7, 0.5, 0.5), WARM);
    }
    // The hotel: a slab with rounded ends that steps in twice, under a glowing arch.
    let hotel = Vec2::new(190.0, 400.0);
    let cream = Vec4::new(0.36, 0.31, 0.25, 0.47);
    for (w, d, y0, y1) in [
        (78.0, 34.0, 0.0, 24.0),
        (56.0, 26.0, 24.0, 205.0),
        (44.0, 22.0, 205.0, 262.0),
        (30.0, 16.0, 262.0, 288.0),
    ] {
        let outline: Vec<Vec2> = round(Vec2::ZERO, 0.5, 20)
            .into_iter()
            .map(|p| {
                // A super-ellipse: flat sides, round ends.
                let q = (p * 2.0).abs().powf(0.55) * p.signum() * 0.5;
                hotel + Vec2::from_angle(-0.5).rotate(q * Vec2::new(w, d))
            })
            .collect();
        m.prism(&outline, hotel, y0, y1, 1.0, cream);
        let band: Vec<Vec2> = outline.iter().map(|&p| hotel + (p - hotel) * 1.01).collect();
        glow.walls(&band, hotel, y1 - 1.4, y1 + 0.3, 1.0, WARM);
    }
    glow.prism(&round(hotel, 1.0, 6), hotel, 288.0, 306.0, 0.3, WARM);
    // The old town: sand-colored houses in an arc behind the tower.
    for ring in 0..3 {
        let radius = 130.0 + 52.0 * ring as f32;
        let count = 11 + 4 * ring;
        for i in 0..count {
            let r = |seed: u32| random(i, ring, seed + 40);
            let a = TAU * (0.53 + 0.44 * (i as f32 + 0.3 * r(1)) / count as f32);
            let c = Vec2::from_angle(a) * radius;
            if r(2) < 0.12 {
                continue;
            }
            let size = Vec2::new(26.0 + 12.0 * r(3), 22.0 + 10.0 * r(4));
            let h = 14.0 + 20.0 * r(5) + 45.0 * r(6).powi(4);
            let color = Vec4::new(0.34, 0.25, 0.16, r(7));
            m.prism(&rectangle(c, size, a), c, 0.0, h, 1.0, color);
            let tower = c + Vec2::from_angle(a) * 8.0;
            m.prism(&rectangle(tower, size * 0.35, a), tower, h, h + 6.0, 1.0, color);
        }
    }
    for i in 0..3 {
        // The three towers behind the souk.
        let c = Vec2::new(-300.0 + 8.0 * i as f32, 10.0 - 62.0 * i as f32);
        let h = 150.0 + 24.0 * i as f32;
        m.prism(
            &rectangle(c, Vec2::new(26.0, 30.0), 0.1),
            c,
            0.0,
            h,
            1.0,
            Vec4::new(0.2, 0.2, 0.22, 0.4 + 0.1 * i as f32),
        );
        crown(glow, &rectangle(c, Vec2::new(26.0, 30.0), 0.1), c, h, WARM);
    }
}

/// A lit line around the top of a building.
fn crown(glow: &mut MeshBuilder, outline: &[Vec2], centre: Vec2, top: f32, color: Vec4) {
    let band: Vec<Vec2> = outline.iter().map(|&p| centre + (p - centre) * 1.015).collect();
    glow.walls(&band, centre, top - 1.6, top + 0.4, 1.0, color);
}

/// Everything beyond the boulevard: towers on a loose grid, tallest along the highway.
fn blocks(m: &mut MeshBuilder, glow: &mut MeshBuilder) {
    const GRID: f32 = 82.0;
    let n = (REACH / GRID) as i32;
    for i in -n..=n {
        for j in -n..=n {
            let r = |seed: u32| random(i, j, seed);
            let c = Vec2::new(i as f32 + (r(1) - 0.5) * 0.4, j as f32 + (r(2) - 0.5) * 0.4) * GRID;
            let size = Vec2::new(24.0 + 18.0 * r(3), 24.0 + 18.0 * r(4));
            if c.length() > REACH || r(5) < 0.12 || !buildable(c, size.max_element() * 0.5) {
                continue;
            }
            let near_highway = (1.0 - (c.y - HIGHWAY_Z).abs() / 260.0).max(0.0);
            let centre = (1.0 - c.length() / REACH).max(0.0);
            let height = 22.0 + 75.0 * r(6) + 210.0 * r(7).powi(3) * centre + 170.0 * near_highway * r(8);
            let tint = Vec3::new(0.16, 0.18, 0.21).lerp(Vec3::new(0.32, 0.26, 0.19), r(9));
            let color = tint.extend(r(10));
            let yaw = if r(11) < 0.2 { 0.5 } else { 0.0 };
            let outline = if r(12) < 0.18 {
                round(c, size.x * 0.52, 18)
            } else {
                rectangle(c, size, yaw)
            };
            m.prism(&outline, c, 0.0, height, 1.0, color);
            if r(13) < 0.45 {
                // A set-back top.
                let inner: Vec<Vec2> = outline.iter().map(|&p| c + (p - c) * 0.66).collect();
                m.prism(&inner, c, height, height * 1.16 + 4.0, 1.0, color);
            }
            if height > 95.0 {
                if r(14) < 0.55 {
                    let hue = match (r(15) * 5.0) as u32 {
                        0 => light(0.5, 1.5, 3.4),
                        1 => light(2.0, 2.1, 2.4),
                        2 => light(2.6, 0.6, 2.2),
                        _ => WARM,
                    };
                    crown(glow, &outline, c, height, hue);
                }
                let mast = if r(13) < 0.45 {
                    height * 1.16 + 6.0
                } else {
                    height + 2.0
                };
                glow.cuboid(Vec3::new(c.x, mast, c.y), Vec3::splat(1.6), RED);
            }
        }
    }
}

/// Lamps around the lake, on two heights.
fn promenade(glow: &mut MeshBuilder) {
    for (i, p) in shore_line(4.0, 132).into_iter().enumerate() {
        let size = if i % 4 == 0 { 0.9 } else { 0.42 };
        let y = if i % 4 == 0 { 5.0 } else { 1.0 };
        glow.cuboid(Vec3::new(p.x, y, p.y), Vec3::splat(size), WARM);
    }
    let rows = [(9.0, 60), (17.0, 52)].map(|(out, count)| shore_line(out, count));
    let avenue = boulevard()
        .into_iter()
        .map(|p| p + (p - Vec2::new(0.0, 120.0)).normalize() * 16.0);
    for (i, p) in rows.into_iter().flatten().chain(avenue).enumerate() {
        palm(glow, p, i as i32);
    }
}

/// A date palm lit from its foot (lights, not lit geometry: it costs no extra draw call).
fn palm(m: &mut MeshBuilder, at: Vec2, id: i32) {
    let r = |seed: u32| random(id, 77, seed);
    let height = 8.0 + 4.0 * r(1);
    let foot = Vec3::new(at.x, 0.0, at.y);
    let lean = Vec3::new(r(2) - 0.5, 0.0, r(3) - 0.5) * 1.4;
    let head = foot + lean + Vec3::Y * height;
    let bark = [light(0.75, 0.43, 0.18), light(0.2, 0.12, 0.055)];
    for i in 0..3 {
        let turn = |k: i32| Vec2::from_angle(k as f32 * TAU / 3.0) * 0.32;
        let (a, b) = (turn(i), turn(i + 1));
        let (a, b) = (Vec3::new(a.x, 0.0, a.y), Vec3::new(b.x, 0.0, b.y));
        m.leaf([foot + a, foot + b, head + b * 0.6], [bark[0], bark[0], bark[1]]);
        m.leaf([foot + a, head + b * 0.6, head + a * 0.6], [bark[0], bark[1], bark[1]]);
    }
    let (inner, outer) = (light(0.20, 0.20, 0.055), light(0.03, 0.05, 0.02));
    const FRONDS: i32 = 11;
    for i in 0..FRONDS {
        let a = (i as f32 + r(4)) / FRONDS as f32 * TAU;
        let out = Vec3::new(a.cos(), 0.0, a.sin());
        let side = Vec3::new(-a.sin(), 0.0, a.cos()) * 0.55;
        let rise = 0.6 + 1.3 * random(id, i, 5);
        let bend = head + out * 2.1 + Vec3::Y * rise;
        let tip = head + out * 4.2 - Vec3::Y * (1.9 - rise);
        m.leaf([head, bend - side, bend + side], [inner; 3]);
        m.leaf([bend - side, tip, bend + side], [inner, outer, inner]);
    }
}

/// The land, with a hole where the lake is, and the lake's wall.
fn ground() -> MeshData {
    let mut m = MeshBuilder::default();
    // Color: r how bright the promenade's paving is.
    let mut ring = |a: &[Vec2], b: &[Vec2], ya: f32, yb: f32, inward: bool, paving: f32| {
        let color = Vec4::new(paving, 0.0, 0.0, 1.0);
        for i in 0..a.len() {
            let j = (i + 1) % a.len();
            let p = |q: Vec2, y: f32| Vec3::new(q.x, y, q.y);
            let n = if inward {
                let d = (LAKE - a[i]).normalize();
                Vec3::new(d.x, 0.0, d.y)
            } else {
                Vec3::Y
            };
            m.quad(
                [p(a[i], ya), p(b[i], yb), p(b[j], yb), p(a[j], ya)],
                n,
                [a[i], b[i], b[j], a[j]],
                color,
            );
        }
    };
    let edge = shore_line(0.0, 96);
    ring(&edge, &edge, WALL_FOOT, 0.0, true, 1.0);
    let mut inner = edge;
    for (out, paving) in [(24.0, 1.0), (60.0, 0.0), (260.0, 0.0), (900.0, 0.0), (5500.0, 0.0)] {
        let outer = shore_line(out, 96);
        ring(&inner, &outer, 0.0, 0.0, false, paving);
        inner = outer;
    }
    m.data
}

/// The lake's wall ends just under the surface.
const WALL_FOOT: f32 = WATER - 0.4;

fn roads() -> MeshData {
    let mut m = MeshBuilder::default();
    // Color: r the half width (100 m), g how busy (b is the direction, set by the ribbon).
    let look = |width: f32, busy: f32| Vec4::new(width * 0.005, busy, 0.0, 1.0);
    for (at, along_z, width) in STREETS {
        // Streets that cross lie at different heights, or they would flicker.
        let y = if along_z { 0.35 } else { 0.6 };
        let ends = [-2600.0f32, 2600.0].map(|t| if along_z { Vec2::new(at, t) } else { Vec2::new(t, at) });
        m.ribbon(&ends, false, width, y, look(width, 0.45));
    }
    m.ribbon(&boulevard(), true, BOULEVARD_WIDTH, 0.55, look(BOULEVARD_WIDTH, 0.6));
    let highway = [Vec2::new(-4500.0, HIGHWAY_Z), Vec2::new(4500.0, HIGHWAY_Z)];
    m.ribbon(&highway, false, HIGHWAY_WIDTH, 0.8, look(HIGHWAY_WIDTH, 1.0));
    m.data
}

fn water() -> MeshData {
    let mut m = MeshBuilder::default();
    m.prism(&shore_line(0.5, 96), LAKE, WATER - 0.1, WATER, 1.0, Vec4::ONE);
    m.data
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tower_is_as_tall_as_the_real_one_and_steps_back_all_the_way_up() {
        let city = generate();
        let top = |m: &MeshData| m.positions.iter().fold(0.0f32, |h, p| h.max(p[1]));
        assert_eq!(top(&city.burj), 800.0);
        assert!((top(&city.glow) - BURJ_HEIGHT).abs() < 2.0);
        for k in 1..STEPS {
            assert!(step(k).0 > step(k - 1).0 && step(k).1 < step(k - 1).1, "step {k}");
        }
    }

    #[test]
    fn nothing_generated_stands_on_the_lake_or_a_road() {
        assert!(!buildable(LAKE, 10.0) && !buildable(Vec2::ZERO, 10.0));
        assert!(!buildable(Vec2::new(900.0, HIGHWAY_Z), 10.0));
        assert!(buildable(Vec2::new(880.0, 200.0), 20.0));
        assert!(on_lake(LAKE) && !on_lake(Vec2::ZERO));
    }

    #[test]
    fn the_ground_and_the_lake_wall_face_the_viewer() {
        crate::geometry::tests::faces_outward(&ground());
    }

    /// The distance from `p` to the segment `a`..`b`.
    fn distance(p: Vec2, a: Vec2, b: Vec2) -> f32 {
        let t = ((p - a).dot(b - a) / (b - a).length_squared()).clamp(0.0, 1.0);
        p.distance(a + (b - a) * t)
    }

    #[test]
    fn no_building_stands_on_the_boulevard() {
        let (path, towers) = (boulevard(), generate().towers);
        let foot = |i: u32| Some(Vec3::from_array(towers.positions[i as usize])).filter(|p| p.y == 0.0);
        for t in towers.indices.as_chunks::<3>().0 {
            for (i, j) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                let (Some(a), Some(b)) = (foot(i), foot(j)) else {
                    continue;
                };
                for k in 0..=8 {
                    let p = a.lerp(b, k as f32 / 8.0);
                    let p = Vec2::new(p.x, p.z);
                    let near = (0..path.len()).map(|n| distance(p, path[n], path[(n + 1) % path.len()]));
                    let gap = near.fold(f32::MAX, f32::min) - BOULEVARD_WIDTH * 0.5;
                    assert!(gap > 1.0, "{gap} m from the kerb at {p}");
                }
            }
        }
    }

    #[test]
    fn the_flight_stays_clear_of_the_buildings() {
        let c = generate();
        let mut boxes = Vec::new();
        for m in [&c.burj, &c.towers] {
            for t in m.indices.as_chunks::<3>().0 {
                let p = t.map(|i| Vec3::from_array(m.positions[i as usize]));
                boxes.push((p[0].min(p[1]).min(p[2]), p[0].max(p[1]).max(p[2])));
            }
        }
        let mut near = Vec::new();
        for i in 0..(crate::flight::LAP * 10.0) as u32 {
            let time = i as f32 / 10.0;
            let at = crate::flight::sample(time).0;
            let gap = boxes
                .iter()
                .map(|&(lo, hi)| at.distance(at.clamp(lo, hi)))
                .fold(f32::MAX, f32::min);
            if gap < 12.0 {
                near.push((time, gap));
            }
        }
        assert!(near.is_empty(), "(seconds, metres to a building): {near:?}");
    }

    #[test]
    fn the_whole_city_stays_light() {
        let c = generate();
        let all = [&c.burj, &c.towers, &c.glow, &c.ground, &c.roads, &c.water];
        let triangles: usize = all.iter().map(|m| m.triangle_count()).sum();
        assert!(triangles < 120_000, "{triangles}");
    }
}
