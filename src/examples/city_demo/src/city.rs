//! The city layout and its meshes: a grid of blocks split into lots, buildings with setbacks
//! and rooftop details, pavements, road markings, street lamps, traffic signals, signs, parked
//! cars and the soft light pools under the lamps. Everything is built into a few meshes per
//! chunk of blocks (so the renderer draws a few hundred meshes, not tens of thousands) and
//! returned as plain data for the main thread to upload.

use crate::mesh::MeshBuilder;
use crate::procgen::{BAY_M, BAYS, FLOOR_M, FLOORS, Facade, PAVING_TILE_M, ROOF_TILE_M, SHOP_M, cell, hash, unit};
use crate::props;
use space3d::prelude::*;

/// Street pitch (block + pavements + road), meters.
pub const PITCH: f32 = 75.0;
/// Half the distance from a block's center to its curb.
pub const CURB: f32 = 30.0;
/// Blocks per side.
pub const GRID: i32 = 16;
/// Blocks per chunk side.
pub const CHUNK: i32 = 4;
/// The dashed line between the two driving lanes (meters from the street's center line).
pub const LANE_LINE: f32 = 2.85;
/// The driving lanes' centers (meters from the street's center line): clear of the parked cars.
pub const LANES: [f32; 2] = [1.6, 4.1];
/// Height of the pavement above the road.
pub const KERB_H: f32 = 0.16;

pub fn block_center(i: i32, j: i32) -> Vec2 {
    Vec2::new((i as f32 - 7.5) * PITCH, (j as f32 - 7.5) * PITCH)
}

/// Coordinate of street line `s` (0..=GRID).
pub fn street(s: i32) -> f32 {
    (s as f32 - 8.0) * PITCH
}

fn chunk_index(x: f32, z: f32) -> usize {
    let c = |v: f32| (((v / PITCH + 7.5).floor() as i32).clamp(0, GRID - 1) / CHUNK) as usize;
    c(z) * (GRID / CHUNK) as usize + c(x)
}

#[derive(Clone)]
pub struct Rng(u32);

impl Rng {
    pub fn new(seed: u32) -> Self {
        Self(hash(seed, 0x51ed, 7) | 1)
    }
    pub fn f(&mut self) -> f32 {
        self.0 = hash(self.0, 0x1234, 99).wrapping_add(0x9e37_79b9);
        unit(self.0)
    }
    pub fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.f()
    }
    pub fn int(&mut self, n: u32) -> u32 {
        ((self.f() * n as f32) as u32).min(n - 1)
    }
    pub fn chance(&mut self, p: f32) -> bool {
        self.f() < p
    }
}

/// A light the scene can switch on near the camera.
#[derive(Clone, Copy)]
pub struct LightSpot {
    pub pos: Vec3,
    pub color: Vec3,
    pub intensity: f32,
    pub range: f32,
}

/// The traffic signals' cycle (every intersection in step), in seconds.
pub const SIGNAL_CYCLE: f32 = 34.0;

/// The phases of the cycle: (signal for traffic along Z, along X), 0 red, 1 amber, 2 green.
pub const SIGNAL_PHASES: [(u32, u32); 5] = [(2, 0), (1, 0), (0, 0), (0, 2), (0, 1)];

/// The phase showing at `time`: Z green 12 s, amber 3 s, all red 2 s, then the same for X.
pub fn signal_phase(time: f32) -> usize {
    match time.rem_euclid(SIGNAL_CYCLE) {
        t if t < 12.0 => 0,
        t if t < 15.0 => 1,
        t if t < 17.0 => 2,
        t if t < 29.0 => 3,
        t if t < 32.0 => 4,
        _ => 2,
    }
}

/// A signal lamp's colour in `state` (0 red, 1 amber, 2 green).
pub fn signal_color(state: u32) -> Vec3 {
    match state {
        2 => Vec3::new(0.15, 1.0, 0.35),
        1 => Vec3::new(1.0, 0.55, 0.05),
        _ => Vec3::new(1.0, 0.08, 0.04),
    }
}

/// What one chunk draws.
pub struct ChunkMeshes {
    pub facade: [MeshData; 4],
    /// Tiled real wall textures under the windows (empty for glass).
    pub wall: [MeshData; 4],
    pub shop: MeshData,
    pub roof: MeshData,
    pub paving: MeshData,
    pub props_hot: MeshData,
    pub props_cold: MeshData,
    pub glow: MeshData,
    /// The signal heads and their reflections, one mesh per phase of [`SIGNAL_PHASES`].
    pub signals: [MeshData; 5],
    pub signal_glow: [MeshData; 5],
    /// Long light reflections on the wet road (street lamps, signs): they only read from street
    /// level, so the demo fades them out as the camera climbs.
    pub streaks: MeshData,
    pub paint: MeshData,
    pub puddle: MeshData,
    /// Rotated and scaled jacarandas in this chunk.
    pub trees: Vec<space3d::render::InstancePacked>,
    /// Parked cars: position, yaw, seed.
    pub parked: Vec<(Vec3, f32, u32)>,
    /// Street props (0 hydrant, 1 bin, 2 bench): kind, position, yaw.
    pub props: Vec<(u8, Vec3, f32)>,
    pub walkers: Vec<crate::people::Walker>,
    /// Footprints of what stands on the ground (buildings, trees, poles, street furniture,
    /// parked cars): `[x0, z0, x1, z1]` and what it is. Walkers keep clear of them.
    #[allow(dead_code)]
    pub solids: Vec<([f32; 4], &'static str)>,
}

#[derive(Default)]
struct ChunkBuild {
    facade: [MeshBuilder; 4],
    wall: [MeshBuilder; 4],
    shop: MeshBuilder,
    roof: MeshBuilder,
    paving: MeshBuilder,
    props_hot: MeshBuilder,
    props_cold: MeshBuilder,
    glow: MeshBuilder,
    signals: [MeshBuilder; 5],
    signal_glow: [MeshBuilder; 5],
    streaks: MeshBuilder,
    paint: MeshBuilder,
    puddle: MeshBuilder,
    trees: Vec<space3d::render::InstancePacked>,
    parked: Vec<(Vec3, f32, u32)>,
    props: Vec<(u8, Vec3, f32)>,
    walkers: Vec<crate::people::Walker>,
    solids: Vec<([f32; 4], &'static str)>,
}

impl ChunkBuild {
    /// Something `half` wide each way around `p` stands on the ground.
    fn solid(&mut self, p: Vec3, half: f32, what: &'static str) {
        self.solids
            .push(([p.x - half, p.z - half, p.x + half, p.z + half], what));
    }
}

impl ChunkBuild {
    fn finish(self) -> ChunkMeshes {
        let [a, b, c, d] = self.facade;
        let [wa, wb, wc, wd] = self.wall;
        ChunkMeshes {
            facade: [a.finish(), b.finish(), c.finish(), d.finish()],
            wall: [wa.finish(), wb.finish(), wc.finish(), wd.finish()],
            shop: self.shop.finish(),
            roof: self.roof.finish(),
            paving: self.paving.finish(),
            props_hot: self.props_hot.finish(),
            props_cold: self.props_cold.finish(),
            glow: self.glow.finish(),
            signals: self.signals.map(MeshBuilder::finish),
            signal_glow: self.signal_glow.map(MeshBuilder::finish),
            streaks: self.streaks.finish(),
            paint: self.paint.finish(),
            puddle: self.puddle.finish(),
            trees: self.trees,
            parked: self.parked,
            props: self.props,
            walkers: self.walkers,
            solids: self.solids,
        }
    }
}

pub struct CityData {
    pub chunks: Vec<ChunkMeshes>,
    pub ground: Vec<GroundPiece>,
    pub far_ground: MeshData,
    /// Dark boxes on rings beyond the city: the distant skyline.
    pub far_city: MeshData,
    pub lights: Vec<LightSpot>,
    /// The signal lamps: where each lamp is when red and whether it faces traffic along Z.
    pub signals: Vec<(Vec3, bool)>,
    /// Places that steam: manholes and roof vents.
    pub steam: Vec<Vec3>,
    pub bus: MeshData,
    /// Intersections' centers (for traffic).
    #[allow(dead_code)]
    pub extent: f32,
}

pub fn generate() -> CityData {
    let n_chunks = (GRID / CHUNK) as usize;
    let mut chunks: Vec<ChunkBuild> = (0..n_chunks * n_chunks).map(|_| ChunkBuild::default()).collect();
    let mut lights = Vec::new();
    let mut signals = Vec::new();
    let mut steam = Vec::new();

    for j in 0..GRID {
        for i in 0..GRID {
            let c = block_center(i, j);
            let ch = &mut chunks[chunk_index(c.x, c.y)];
            block(ch, &mut lights, &mut steam, i, j, c);
        }
    }
    for sz in 0..=GRID {
        for sx in 0..=GRID {
            let (x, z) = (street(sx), street(sz));
            let ch = &mut chunks[chunk_index(x, z)];
            intersection(ch, &mut signals, &mut steam, sx, sz, x, z);
        }
    }
    // road markings along every street segment
    for s in 0..=GRID {
        for t in 0..GRID {
            let a = street(t) + 14.0;
            let b = street(t + 1) - 14.0;
            let mid = (a + b) * 0.5;
            // a street along Z at x = street(s)
            let ch = &mut chunks[chunk_index(street(s), mid)];
            lane_marks(&mut ch.paint, true, street(s), a, b);
            puddles(&mut ch.puddle, true, street(s), a, b, (s * 64 + t) as u32);
            // a street along X at z = street(s)
            let ch = &mut chunks[chunk_index(mid, street(s))];
            lane_marks(&mut ch.paint, false, street(s), a, b);
            puddles(&mut ch.puddle, false, street(s), a, b, (s * 64 + t + 5000) as u32);
        }
    }

    let mut b = MeshBuilder::new();
    props::add_bus(&mut b);
    let bus = b.finish();

    let (ground, far_ground) = ground_mesh();
    CityData {
        chunks: chunks.into_iter().map(ChunkBuild::finish).collect(),
        ground,
        far_ground,
        far_city: far_city(),
        lights,
        signals,
        steam,
        bus,
        extent: street(GRID) - street(0),
    }
}

// ----------------------------------------------------------------------------------------------
// Ground
// ----------------------------------------------------------------------------------------------

/// A square of the street surface.
pub struct GroundPiece {
    /// With the relief of the central roads, and flat (for when it is far away). Every tile of
    /// the relief is at grade along its edges, so the two meet without a gap.
    pub meshes: [MeshData; 2],
    pub min: Vec2,
    pub max: Vec2,
}

fn ground_mesh() -> (Vec<GroundPiece>, MeshData) {
    let half = (street(GRID) + 40.0).max(660.0);
    let step = crate::road::TILE;
    let n = (2.0 * half / step) as i32;
    let per_piece = (crate::lod::SQUARE / step) as i32;
    let mut pieces = Vec::new();
    for j in (0..n).step_by(per_piece as usize) {
        for i in (0..n).step_by(per_piece as usize) {
            let (i1, j1) = ((i + per_piece).min(n), (j + per_piece).min(n));
            pieces.push(GroundPiece {
                meshes: [true, false].map(|relief| ground_piece(half, i..i1, j..j1, relief)),
                min: Vec2::new(i as f32, j as f32) * step - half,
                max: Vec2::new(i1 as f32, j1 as f32) * step - half,
            });
        }
    }
    // far ground out to the horizon (its own rough mesh: a mirror out there reads as a lake)
    let mut b = MeshBuilder::new();
    let far = 6000.0;
    for (a, bb) in [
        ((-far, -far), (far, -half)),
        ((-far, half), (far, far)),
        ((-far, -half), (-half, half)),
        ((half, -half), (far, half)),
    ] {
        let ((x0, z0), (x1, z1)) = (a, bb);
        let base = b.m.positions.len() as u32;
        for (x, z) in [(x0, z1), (x1, z1), (x1, z0), (x0, z0)] {
            b.m.positions.push([x, -0.02, z]);
            b.m.normals.push(Vec3::Y.to_array());
            b.m.uvs.push([x / 6.0, z / 6.0]);
            b.m.colors.push([0.5, 0.5, 0.5, 1.0]);
        }
        b.m.indices
            .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    (pieces, b.finish())
}

/// The tiles `columns` × `rows` of the street surface, which starts at `-half`.
fn ground_piece(half: f32, columns: std::ops::Range<i32>, rows: std::ops::Range<i32>, relief: bool) -> MeshData {
    use crate::procgen::ASPHALT_TILE_M;
    let mut b = MeshBuilder::new();
    let step = crate::road::TILE;
    let up = Vec3::Y;
    for j in rows {
        for i in columns.clone() {
            let (x0, z0) = (-half + i as f32 * step, -half + j as f32 * step);
            let (x1, z1) = (x0 + step, z0 + step);
            // slow tonal variation hides the tile repetition
            let t = |x: f32, z: f32| {
                let a = crate::procgen::fbm_t(x / 40.0 + 100.0, z / 40.0 + 100.0, 64, 3, 5);
                0.78 + 0.45 * a
            };
            let col = |x: f32, z: f32| {
                let v = t(x, z);
                Vec4::new(v, v, v * 1.02, 1.0)
            };
            // The scan stays at full resolution near the camera. Keep shared vertices aligned.
            let uv = |x: f32, z: f32| {
                let offset = |seed| crate::procgen::fbm_t(x / 8.0, z / 8.0, 256, 2, seed);
                [
                    x / ASPHALT_TILE_M + offset(51) * 0.38,
                    z / ASPHALT_TILE_M + offset(87) * 0.38,
                ]
            };
            let base = b.m.positions.len() as u32;
            let tile = crate::road::Tile::at((x0 + x1) * 0.5, (z0 + z1) * 0.5).filter(|_| relief);
            let count = if tile.is_some() { crate::road::N } else { 1 };
            let stride = count as u32 + 1;
            // Interpolate the scan warp from the original four corners.
            // Refining the surface must not introduce UV seams at tile edges.
            let corners = [(x0, z0), (x1, z0), (x0, z1), (x1, z1)].map(|(x, z)| (Vec2::from(uv(x, z)), col(x, z)));
            for j in 0..=count {
                for i in 0..=count {
                    let (u, v) = (i as f32 / count as f32, j as f32 / count as f32);
                    let x = x0 + step * u;
                    let z = z0 + step * v;
                    let (y, normal) = tile.as_ref().map_or((0., up), |t| (t.h(i, j), t.normal(i, j)));
                    let [a, c, d, e] = corners;
                    let tex = a.0.lerp(c.0, u).lerp(d.0.lerp(e.0, u), v);
                    let color = a.1.lerp(c.1, u).lerp(d.1.lerp(e.1, u), v);
                    b.push_vertex(Vec3::new(x, y, z), normal, tex.to_array(), color);
                    if i < count && j < count {
                        let k = base + j as u32 * stride + i as u32;
                        b.m.indices
                            .extend_from_slice(&[k, k + stride, k + stride + 1, k, k + stride + 1, k + 1]);
                    }
                }
            }
        }
    }
    b.finish()
}

/// The distant skyline: dark boxes of every height on rings around the city, out to the haze,
/// so the silhouettes read against the sunset and fade with distance.
fn far_city() -> MeshData {
    let mut b = MeshBuilder::new();
    let mut rng = Rng::new(9001);
    let inner = (street(GRID) + 40.0).max(660.0) + 60.0;
    for _ in 0..2600 {
        let ang = rng.range(0.0, std::f32::consts::TAU);
        let r = inner + 30.0 + rng.f().powf(1.6) * 2600.0;
        let (x, z) = (ang.cos() * r, ang.sin() * r);
        // taller toward the middle distance, cut by the hash of the position
        let h = rng.range(12.0, 44.0) * (1.0 + 2.0 * rng.f().powi(3)) * (1.4 - r / 3800.0);
        let (w, d) = (rng.range(12.0, 34.0), rng.range(12.0, 34.0));
        let shade = rng.range(0.55, 1.0);
        // aerial perspective baked in (the WebGL2 path has no fog): the far towers fade to the
        // horizon's warm haze, the near ones stay dark against it
        let k = ((r - inner) / 2800.0).clamp(0.0, 1.0);
        let k = k * k * (3.0 - 2.0 * k);
        let near = Vec3::new(0.3, 0.28, 0.3) * shade;
        let haze = Vec3::new(0.55, 0.42, 0.42);
        let col = near.lerp(haze, k * 0.85);
        b.box_cell(
            Vec3::new(x - w * 0.5, -0.5, z - d * 0.5),
            Vec3::new(x + w * 0.5, h, z + d * 0.5),
            cell::CONCRETE,
            col.extend(1.0),
        );
    }
    b.finish()
}
// ----------------------------------------------------------------------------------------------
// Road markings
// ----------------------------------------------------------------------------------------------

fn flat_quad(b: &mut MeshBuilder, x0: f32, z0: f32, x1: f32, z1: f32, y: f32, cell_id: u32) {
    let points = [
        Vec3::new(x0, y, z1),
        Vec3::new(x1, y, z1),
        Vec3::new(x1, y, z0),
        Vec3::new(x0, y, z0),
    ];
    let uv = points.map(|p| [p.x / 2.6, p.z / 2.6]);
    let tint = if cell_id == cell::PAINT_YELLOW {
        Vec4::new(1.0, 0.57, 0.06, 1.0)
    } else {
        Vec4::new(0.85, 0.84, 0.78, 1.0)
    };
    b.quad(points, Vec3::Y, uv, tint);
}

/// Center double line and dashed lane lines of a street segment `a..b` (along Z when `along_z`).
fn lane_marks(b: &mut MeshBuilder, along_z: bool, at: f32, a: f32, c: f32) {
    let y = 0.014;
    let rect = |b: &mut MeshBuilder, w0: f32, w1: f32, l0: f32, l1: f32, cell_id: u32| {
        if along_z {
            flat_quad(b, at + w0, l0, at + w1, l1, y, cell_id);
        } else {
            flat_quad(b, l0, at + w0, l1, at + w1, y, cell_id);
        }
    };
    for w in [-0.3, 0.15] {
        rect(b, w - 0.0, w + 0.15, a, c, cell::PAINT_YELLOW);
    }
    // lanes 0.3..2.85 and 2.85..5.35 each way; the parking lane runs along the kerb
    for off in [-LANE_LINE, LANE_LINE] {
        let mut l = a + 2.0;
        while l + 3.0 < c - 2.0 {
            rect(b, off - 0.08, off + 0.08, l, l + 3.0, cell::PAINT_WHITE);
            l += 9.0;
        }
    }
}

/// Standing water on a street segment: mirror-smooth irregular patches, mostly along the lanes.
fn puddles(b: &mut MeshBuilder, along_z: bool, at: f32, a: f32, c: f32, seed: u32) {
    let mut rng = Rng::new(seed + 90_001);
    // puddles never overlap: each reads the ripple tile its own way, so two drawn over each
    // other at one height would z-fight and cut each other's rings into pieces
    let mut taken: Vec<(f32, f32, f32, f32)> = Vec::new();
    // Water collects along the camber, with smaller isolated depressions
    // between wheel paths. Keep the centre of each lane mostly exposed.
    for _ in 0..14 {
        let along = rng.range(a + 3.3, c - 3.3);
        let edge = rng.chance(0.73);
        let radius = if edge {
            rng.range(5.68, 6.65)
        } else {
            rng.range(1.1, 4.8)
        };
        let across = if rng.chance(0.5) { radius } else { -radius };
        let rl = rng.range(0.63, 2.52);
        let rw = if edge {
            rng.range(0.19, 0.58)
        } else {
            rng.range(0.12, 0.39)
        };
        // the outline reaches 1.15x the radii; keep 0.3 m of dry road between puddles
        let (hl, hw) = (rl * 1.15 + 0.15, rw * 1.15 + 0.15);
        if taken
            .iter()
            .any(|&(ta, tc, tl, tw)| (ta - along).abs() < tl + hl && (tc - across).abs() < tw + hw)
        {
            continue;
        }
        taken.push((along, across, hl, hw));
        let n = 24;
        let center = if along_z {
            Vec3::new(at + across, 0.009, along)
        } else {
            Vec3::new(along, 0.009, at + across)
        };
        let ring: Vec<Vec3> = (0..n)
            .map(|i| {
                let ang = std::f32::consts::TAU * i as f32 / n as f32;
                let j = 0.54 + 0.61 * rng.f();
                let (u, v) = (ang.cos() * rl * j, -ang.sin() * rw * j);
                center
                    + if along_z {
                        Vec3::new(v, 0.0, u)
                    } else {
                        Vec3::new(u, 0.0, v)
                    }
            })
            .collect();
        let base = b.m.positions.len() as u32;
        // each puddle reads the ripple tile at its own offset and angle, so neighbours do not
        // show the same rings in step (the cotangent frame follows the turned UVs)
        let (ou, ov) = (rng.f(), rng.f());
        let (rs, rc) = (std::f32::consts::TAU * rng.f()).sin_cos();
        let uv = |p: Vec3| {
            let (x, z) = (p.x / crate::foliage::RIPPLE_TILE_M, p.z / crate::foliage::RIPPLE_TILE_M);
            [rc * x - rs * z + ou, rs * x + rc * z + ov]
        };
        b.push_vertex(center, Vec3::Y, uv(center), Vec4::ONE);
        for p in &ring {
            b.push_vertex(*p, Vec3::Y, uv(*p), Vec4::ONE);
        }
        for i in 0..n as u32 {
            b.m.indices
                .extend_from_slice(&[base, base + 1 + i, base + 1 + (i + 1) % n as u32]);
        }
    }
}

/// A long soft light streak on the wet ground (the reflection of a light) along `axis`.
pub fn streak(b: &mut MeshBuilder, center: Vec3, axis: Vec3, half_len: f32, half_w: f32, color: Vec3) {
    let perp = Vec3::Y.cross(axis).normalize();
    glow_rect(b, center, axis * half_len, perp * half_w, color.extend(1.0));
}

/// A thin wire from `a` to `b` sagging by `sag` meters in the middle.
fn wire(b: &mut MeshBuilder, a: Vec3, c: Vec3, sag: f32) {
    let n = 6;
    let at = |i: i32| {
        let t = i as f32 / n as f32;
        a.lerp(c, t) - Vec3::Y * sag * 4.0 * t * (1.0 - t)
    };
    for i in 0..n {
        let (p, q) = (at(i), at(i + 1));
        let d = q - p;
        b.cylinder(p, d.normalize(), 0.02, d.length(), 4, cell::RUBBER, Vec4::ONE);
    }
}

#[allow(clippy::too_many_arguments)]
fn intersection(
    ch: &mut ChunkBuild,
    signals: &mut Vec<(Vec3, bool)>,
    steam: &mut Vec<Vec3>,
    sx: i32,
    sz: i32,
    x: f32,
    z: f32,
) {
    let mut rng = Rng::new((sx * 131 + sz * 7919) as u32 + 17);
    let b = &mut ch.paint;
    let y = 0.014;
    // crosswalks and stop bars on the four arms
    for dir in [Vec3::Z, Vec3::NEG_Z, Vec3::X, Vec3::NEG_X] {
        let (ax, az) = (dir.x, dir.z);
        let mut k = -6.5f32;
        while k <= 6.6 {
            let (c0, c1) = (k - 0.25, k + 0.25);
            if ax == 0.0 {
                let (z0, z1) = (z + az * 8.5, z + az * 11.5);
                flat_quad(b, x + c0, z0.min(z1), x + c1, z0.max(z1), y, cell::PAINT_WHITE);
            } else {
                let (x0, x1) = (x + ax * 8.5, x + ax * 11.5);
                flat_quad(b, x0.min(x1), z + c0, x0.max(x1), z + c1, y, cell::PAINT_WHITE);
            }
            k += 1.0;
        }
        // pedestrians cross on the zebra
        if rng.chance(0.9) {
            let across = Vec3::new(az.abs(), 0.0, ax.abs());
            let mid = Vec3::new(x + ax * 10.0, y, z + az * 10.0);
            let (len, speed) = (13.0, rng.range(1.25, 1.5));
            // they cross the street running along the arm: while its traffic has red
            let gate = if ax == 0.0 { 17.0 } else { 0.0 };
            for k in 0..1 + rng.int(3) {
                ch.walkers.push(crate::people::Walker {
                    origin: mid - across * 6.5 + Vec3::new(ax, 0.0, az) * (k as f32 * 0.8 - 0.8),
                    axis: across,
                    len,
                    speed,
                    phase: rng.range(0.0, 2.0 * len),
                    outfit: rng.int(crate::people::OUTFITS as u32),
                    gate: Some(gate),
                });
            }
        }
        // stop bar across the incoming half of the road
        let side = |s: f32| (0.5 * s, 7.0 * s);
        if ax == 0.0 {
            let zc = z + az * 12.6;
            let (w0, w1) = if az > 0.0 { side(1.0) } else { side(-1.0) };
            flat_quad(
                b,
                x + w0.min(w1),
                zc - 0.25,
                x + w0.max(w1),
                zc + 0.25,
                y,
                cell::PAINT_WHITE,
            );
        } else {
            let xc = x + ax * 12.6;
            let (w0, w1) = if ax > 0.0 { side(-1.0) } else { side(1.0) };
            flat_quad(
                b,
                xc - 0.25,
                z + w0.min(w1),
                xc + 0.25,
                z + w0.max(w1),
                y,
                cell::PAINT_WHITE,
            );
        }
    }
    // signals on the four corners: each pole shows the two approaches that pass it; every
    // phase of the cycle has its own heads and road reflections (shown in turn)
    let _ = rng.chance(0.5);
    for (cx, cz) in [(1.0f32, 1.0f32), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
        let p = Vec3::new(x + cx * 8.8, 0.0, z + cz * 8.8);
        ch.props_hot.cylinder(p, Vec3::Y, 0.09, 5.2, 8, cell::STEEL, Vec4::ONE);
        ch.solid(p, 0.15, "signal pole");
        let (face_z, face_x) = (Vec3::new(0.0, 0.0, cz), Vec3::new(cx, 0.0, 0.0));
        for (phase, &(state_z, state_x)) in SIGNAL_PHASES.iter().enumerate() {
            let h1 = props::add_signal_head(&mut ch.signals[phase], p, face_z, state_z);
            let h2 = props::add_signal_head(&mut ch.signals[phase], p, face_x, state_x);
            if phase == 0 {
                // the lamp's place when red (it moves down a lamp per state)
                signals.push((h1 + Vec3::Y * 0.72, true));
                signals.push((h2, false));
            }
            // their light on the wet road in front of the stop bar: soft round pools (a long
            // reflection streak only reads from a driver's eye; from above it is a painted line)
            pool(
                &mut ch.signal_glow[phase],
                Vec3::new(x + cx * 4.0, 0.05, z + cz * 11.0),
                3.2,
                (signal_color(state_z) * 0.55).extend(1.0),
            );
            pool(
                &mut ch.signal_glow[phase],
                Vec3::new(x + cx * 11.0, 0.05, z + cz * 4.0),
                3.2,
                (signal_color(state_x) * 0.55).extend(1.0),
            );
        }
    }
    // overhead wires between the signal poles (sagging catenaries)
    if x.abs() < 330.0 && z.abs() < 330.0 {
        for (p0, p1) in [
            (Vec3::new(x - 8.8, 5.0, z - 8.8), Vec3::new(x + 8.8, 5.0, z - 8.8)),
            (Vec3::new(x - 8.8, 5.0, z + 8.8), Vec3::new(x + 8.8, 5.0, z + 8.8)),
            (Vec3::new(x - 8.8, 5.0, z - 8.8), Vec3::new(x - 8.8, 5.0, z + 8.8)),
            (Vec3::new(x + 8.8, 5.0, z - 8.8), Vec3::new(x + 8.8, 5.0, z + 8.8)),
        ] {
            wire(&mut ch.props_cold, p0, p1, 0.55);
        }
    }
    if rng.chance(0.3) {
        steam.push(Vec3::new(x + rng.range(2.0, 5.0), 0.03, z + rng.range(-5.0, -2.0)));
    }
}

mod buildings;
use buildings::block;
// ----------------------------------------------------------------------------------------------
// Pavements, lamps, parked cars
// ----------------------------------------------------------------------------------------------

fn paving(b: &mut MeshBuilder, c: Vec2) {
    let h = CURB;
    let (x0, x1, z0, z1) = (c.x - h, c.x + h, c.y - h, c.y + h);
    let y = KERB_H;
    let uv = |x: f32, z: f32| [x / PAVING_TILE_M, z / PAVING_TILE_M];
    b.quad(
        [
            Vec3::new(x0, y, z1),
            Vec3::new(x1, y, z1),
            Vec3::new(x1, y, z0),
            Vec3::new(x0, y, z0),
        ],
        Vec3::Y,
        [uv(x0, z1), uv(x1, z1), uv(x1, z0), uv(x0, z0)],
        Vec4::ONE,
    );
    // curb faces
    let sides = [
        (Vec3::new(x1, 0.0, z0), Vec3::NEG_X, Vec3::NEG_Z, x1 - x0),
        (Vec3::new(x0, 0.0, z1), Vec3::X, Vec3::Z, x1 - x0),
        (Vec3::new(x0, 0.0, z0), Vec3::Z, Vec3::NEG_X, z1 - z0),
        (Vec3::new(x1, 0.0, z1), Vec3::NEG_Z, Vec3::X, z1 - z0),
    ];
    for (bl, right, n, len) in sides {
        // A stone nosing with a sloping bevel, a stained riser and a
        // narrow channel of two courses of granite setts. Mitre the ends.
        let point = |end: bool, out: f32, height: f32| {
            bl + right * (if end { len + out } else { -out }) + n * out + Vec3::Y * height
        };
        let mut strip = |a: f32, ya: f32, b_out: f32, yb: f32, normal: Vec3, shades: [f32; 2]| {
            let ps = [
                point(false, a, ya),
                point(true, a, ya),
                point(true, b_out, yb),
                point(false, b_out, yb),
            ];
            let tex = ps.map(|p| [p.dot(right) / PAVING_TILE_M, (p.dot(n) - p.y) / PAVING_TILE_M]);
            let [lo, hi] = shades.map(|v| Vec4::new(v, v * 0.98, v * 0.93, 1.));
            b.quad_colors(ps, normal, tex, [lo, lo, hi, hi]);
        };
        strip(0.43, 0.002, 0.045, 0.012, Vec3::Y, [0.65, 0.28]);
        strip(0.045, 0.012, 0.045, y - 0.02, n, [0.17, 0.88]);
        strip(
            0.045,
            y - 0.02,
            0.023,
            y + 0.006,
            (n + Vec3::Y).normalize(),
            [0.96, 1.26],
        );
        strip(0.023, y + 0.006, -0.19, y + 0.006, Vec3::Y, [1.17, 0.82]);
    }
}

fn street_furniture(ch: &mut ChunkBuild, lights: &mut Vec<LightSpot>, rng: &mut Rng, c: Vec2) {
    // lamps on every side, two per side, staggered; the arms reach over the road
    let inset = CURB - 1.3;
    for (si, (dir, along)) in [
        (Vec3::NEG_Z, Vec3::X),
        (Vec3::Z, Vec3::X),
        (Vec3::NEG_X, Vec3::Z),
        (Vec3::X, Vec3::Z),
    ]
    .into_iter()
    .enumerate()
    {
        // Cast-iron grates sit proud of the gutter, batched with the
        // existing cold metal props. Leave the far city to its stone strips.
        if c.abs().max_element() < 300. {
            for at in [-22.0, 12.0] {
                let centre = Vec3::new(c.x, 0., c.y) + dir * (CURB + 0.25) + along * at;
                let mut plate = |offset: f32, w: f32, depth: f32, y: f32, shade: f32| {
                    let p = centre + along * offset + Vec3::Y * y;
                    let a = along * w;
                    let b = along.cross(Vec3::Y) * depth;
                    ch.props_cold.quad_cell(
                        [p - a + b, p + a + b, p + a - b, p - a - b],
                        Vec3::Y,
                        cell::STEEL,
                        Vec4::new(shade, shade * 0.88, shade * 0.73, 1.),
                    );
                };
                plate(0., 0.38, 0.2, 0.014, 0.62);
                plate(0., 0.34, 0.165, 0.016, 0.028);
                for k in -6..=6 {
                    plate(k as f32 * 0.051, 0.011, 0.166, 0.019, 0.77);
                }
            }
        }
        for (k, off) in [-13.0f32, 12.0].into_iter().enumerate() {
            let off = off + if (si + k) % 2 == 0 { 2.0 } else { -2.0 };
            let p = Vec3::new(c.x, 0.0, c.y) + dir * inset + along * off + Vec3::Y * KERB_H;
            let head = props::add_street_lamp(&mut ch.props_hot, p, dir);
            ch.solid(p, 0.15, "lamp post");
            lights.push(LightSpot {
                pos: head,
                color: Vec3::new(1.0, 0.66, 0.34),
                intensity: 11.0,
                range: 26.0,
            });
            // a pool on the road beyond the curb and one on the pavement under the lamp
            let road_c = Vec3::new(head.x, 0.04, head.z) + dir * 0.5;
            pool(&mut ch.glow, road_c, 8.5, Vec4::new(1.0, 0.58, 0.26, 1.0) * 0.5);
            let pave_c = Vec3::new(p.x, KERB_H + 0.02, p.z);
            pool(&mut ch.glow, pave_c, 4.8, Vec4::new(1.0, 0.62, 0.3, 1.0) * 0.55);
            // the lamp's long reflection on the wet road, stretched along the street
            let streak_c = Vec3::new(head.x, 0.045, head.z) + dir * 3.0;
            glow_rect(
                &mut ch.streaks,
                streak_c,
                along * 14.0,
                dir * 0.9,
                Vec4::new(1.0, 0.6, 0.28, 1.0) * 0.9,
            );
        }
        // hydrants, bins and benches face the road
        let yaw = dir.x.atan2(dir.z);
        let spot = |rng: &mut Rng, lo: f32| {
            Vec3::new(c.x, KERB_H, c.y) + dir * rng.range(CURB - 2.2, CURB - 1.0) + along * rng.range(lo, lo + 8.0)
        };
        if rng.chance(0.5) {
            let p = spot(rng, -22.0);
            ch.props.push((0, p, yaw));
            ch.solid(p, 0.35, "hydrant");
        }
        if rng.chance(0.6) {
            let p = spot(rng, 0.0);
            ch.props.push((1, p, yaw));
            ch.solid(p, 0.35, "bin");
        }
        if rng.chance(0.35) {
            let p = spot(rng, 8.0);
            ch.props.push((2, p, yaw));
            ch.solid(p, 1.0, "bench");
        }
        // street trees and pedestrians on the pavement
        for off in [-21.0f32, -4.0, 3.0, 20.0] {
            if rng.chance(0.75) {
                let p = Vec3::new(c.x, KERB_H, c.y) + dir * (CURB - 1.6) + along * off;
                let yaw = rng.range(0.0, std::f32::consts::TAU);
                let tint = Vec4::new(rng.range(0.86, 1.18), rng.range(0.8, 1.14), rng.range(0.74, 1.16), 1.0);
                ch.trees.push(space3d::render::InstancePacked::new(
                    p,
                    Quat::from_rotation_y(yaw),
                    rng.range(0.79, 1.13),
                    tint,
                    0,
                ));
                ch.solid(p, 0.3, "tree");
            }
        }
        // they walk in the clear lane between the shop fronts and the furniture strip by the
        // kerb (trees, lamps, benches), and turn back before the corner
        for _ in 0..2 + rng.int(4) {
            let group = if rng.chance(0.35) { 2 + rng.int(2) } else { 1 };
            let len = rng.range(5.0, 16.0);
            let (lane0, lane1) = (CURB - 5.9, CURB - 3.6 - 0.5 * (group - 1) as f32);
            let end = CURB - 1.0 - len;
            let p = Vec3::new(c.x, KERB_H, c.y) + dir * rng.range(lane0, lane1) + along * rng.range(-(CURB - 1.0), end);
            let speed = rng.range(1.0, 1.6);
            let outfit = rng.int(crate::people::OUTFITS as u32);
            for k in 0..group {
                ch.walkers.push(crate::people::Walker {
                    origin: p + dir * (k as f32 * 0.5),
                    axis: along,
                    len,
                    speed,
                    phase: rng.range(0.0, 2.0 * len) + k as f32 * 0.9,
                    outfit: if k == 0 {
                        outfit
                    } else {
                        rng.int(crate::people::OUTFITS as u32)
                    },
                    gate: None,
                });
            }
        }
        // parked cars along this curb
        let n = rng.int(5);
        for k in 0..n {
            let t = -22.0 + k as f32 * 9.5 + rng.range(-1.0, 1.0);
            let pos = Vec3::new(c.x, 0.0, c.y) + dir * (CURB + 1.05) + along * t;
            // cars face along the curb, a random way
            let fwd = if rng.chance(0.5) { along } else { -along };
            ch.parked.push((pos, fwd.x.atan2(fwd.z), rng.int(1000)));
            let (a, b) = (along * 2.4, dir * 1.0);
            ch.solids.push((
                [
                    pos.x - a.x.abs() - b.x.abs(),
                    pos.z - a.z.abs() - b.z.abs(),
                    pos.x + a.x.abs() + b.x.abs(),
                    pos.z + a.z.abs() + b.z.abs(),
                ],
                "parked car",
            ));
        }
    }
}

/// A soft round light pool of `radius` meters at `center` (a horizontal quad with the glow
/// texture, additive).
pub fn pool(b: &mut MeshBuilder, center: Vec3, radius: f32, color: Vec4) {
    glow_rect(b, center, Vec3::X * radius, Vec3::Z * radius, color);
}

/// A horizontal glow quad around `center` with half extents `e1` and `e2`.
pub fn glow_rect(b: &mut MeshBuilder, center: Vec3, e1: Vec3, e2: Vec3, color: Vec4) {
    let mut p = [center - e1 - e2, center + e1 - e2, center + e1 + e2, center - e1 + e2];
    let mut uv = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    if (p[1] - p[0]).cross(p[3] - p[0]).y < 0.0 {
        p.reverse();
        uv.reverse();
    }
    b.quad(p, Vec3::Y, uv, Vec4::new(color.x, color.y, color.z, 1.0));
}

#[allow(dead_code)]
const _: (u32, u32) = (BAYS, FLOORS);

#[cfg(test)]
mod tests {
    use super::*;

    /// No walker's path runs through a building, a pole, a tree, a bench or a parked car, and
    /// pavement walkers stay on their pavement.
    #[test]
    fn walkers_keep_clear_of_solids() {
        let city = generate();
        let solids: Vec<_> = city.chunks.iter().flat_map(|c| c.solids.iter()).collect();
        let mut hits = std::collections::BTreeMap::<&str, usize>::new();
        let mut off_pavement = 0;
        let mut first = Vec::new();
        let mut n = 0;
        for w in city.chunks.iter().flat_map(|c| c.walkers.iter()) {
            n += 1;
            let steps = (w.len / 0.25).ceil() as usize;
            let mut hit = None;
            for k in 0..=steps {
                let p = w.origin + w.axis * (w.len * k as f32 / steps as f32);
                if let Some((_, what)) = solids
                    .iter()
                    .find(|(r, _)| p.x > r[0] - 0.25 && p.x < r[2] + 0.25 && p.z > r[1] - 0.25 && p.z < r[3] + 0.25)
                {
                    hit = Some((*what, p));
                    break;
                }
                if w.gate.is_none() {
                    // on the block's pavement: within CURB of some block's center
                    let on = (0..GRID).any(|i| {
                        (0..GRID).any(|j| {
                            let c = block_center(i, j);
                            (p.x - c.x).abs() < CURB - 0.3 && (p.z - c.y).abs() < CURB - 0.3
                        })
                    });
                    if !on {
                        off_pavement += 1;
                        break;
                    }
                }
            }
            if let Some((what, p)) = hit {
                *hits.entry(what).or_default() += 1;
                if first.len() < 6 {
                    first.push((what, p));
                }
            }
        }
        println!("walkers {n}, hits {hits:?}, off pavement {off_pavement}, e.g. {first:?}");
        assert!(hits.is_empty() && off_pavement == 0);
    }

    /// The whole city: how many triangles the buildings take (printed for comparisons).
    #[test]
    fn city_triangles() {
        let c = generate();
        let tris = |m: &MeshData| m.indices.len() / 3;
        let (mut walls, mut props) = (0, 0);
        for ch in &c.chunks {
            walls += ch.facade.iter().chain(&ch.wall).map(tris).sum::<usize>() + tris(&ch.shop);
            props += tris(&ch.props_cold);
        }
        println!("building walls {walls} triangles, cold props {props} triangles");
        assert!(walls > 0);
    }
}
