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
    pub ground: MeshData,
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

fn ground_mesh() -> (MeshData, MeshData) {
    use crate::procgen::ASPHALT_TILE_M;
    let mut b = MeshBuilder::new();
    let half = (street(GRID) + 40.0).max(660.0);
    let step = crate::road::TILE;
    let n = (2.0 * half / step) as i32;
    let up = Vec3::Y;
    for j in 0..n {
        for i in 0..n {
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
            let tile = crate::road::Tile::at((x0 + x1) * 0.5, (z0 + z1) * 0.5);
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
    // far ground out to the horizon (its own rough mesh: a mirror out there reads as a lake)
    let inner = b.finish();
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
            b.m.normals.push(up.to_array());
            b.m.uvs.push([x / 6.0, z / 6.0]);
            b.m.colors.push([0.5, 0.5, 0.5, 1.0]);
        }
        b.m.indices
            .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    (inner, b.finish())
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

// ----------------------------------------------------------------------------------------------
// Blocks and buildings
// ----------------------------------------------------------------------------------------------

struct Lot {
    bx0: i32,
    bz0: i32,
    bx1: i32,
    bz1: i32,
}

fn split(lot: Lot, depth: u32, rng: &mut Rng, out: &mut Vec<Lot>) {
    let (w, d) = (lot.bx1 - lot.bx0, lot.bz1 - lot.bz0);
    let p = if depth == 0 { 0.8 } else { 0.5 };
    if depth < 3 && (w >= 7 || d >= 7) && rng.chance(p) {
        if w >= d && w >= 7 {
            let at = lot.bx0 + 3 + rng.int((w - 5) as u32) as i32;
            split(Lot { bx1: at, ..lot }, depth + 1, rng, out);
            split(
                Lot {
                    bx0: at,
                    bx1: lot.bx1,
                    bz0: lot.bz0,
                    bz1: lot.bz1,
                },
                depth + 1,
                rng,
                out,
            );
            return;
        } else if d >= 7 {
            let at = lot.bz0 + 3 + rng.int((d - 5) as u32) as i32;
            split(Lot { bz1: at, ..lot }, depth + 1, rng, out);
            split(
                Lot {
                    bz0: at,
                    bz1: lot.bz1,
                    bx0: lot.bx0,
                    bx1: lot.bx1,
                },
                depth + 1,
                rng,
                out,
            );
            return;
        }
    }
    out.push(lot);
}

fn block(ch: &mut ChunkBuild, lights: &mut Vec<LightSpot>, steam: &mut Vec<Vec3>, i: i32, j: i32, c: Vec2) {
    let mut rng = Rng::new((i * 977 + j * 31337) as u32 + 3);
    paving(&mut ch.paving, c);
    street_furniture(ch, lights, &mut rng, c);

    let lots_bays = 13;
    let mut lots = Vec::new();
    // a few blocks are one big lot
    let whole = Lot {
        bx0: 0,
        bz0: 0,
        bx1: lots_bays,
        bz1: lots_bays,
    };
    split(whole, 0, &mut rng, &mut lots);
    let dist = c.length();
    let downtown = (-(dist / 300.0).powi(2)).exp();
    let origin = Vec2::new(
        c.x - lots_bays as f32 * BAY_M * 0.5,
        c.y - lots_bays as f32 * BAY_M * 0.5,
    );
    let mut planned = Vec::new();
    for (k, lot) in lots.iter().enumerate() {
        let (w, d) = (lot.bx1 - lot.bx0, lot.bz1 - lot.bz0);
        if w < 3 || d < 3 {
            continue;
        }
        let mut r = Rng::new(hash(i as u32 * 3 + 1, j as u32 * 5 + 2, k as u32 + 11));
        // empty lots and parking in the low-rise ring
        if r.chance(0.04 + 0.1 * (1.0 - downtown)) {
            continue;
        }
        let x0 = origin.x + lot.bx0 as f32 * BAY_M;
        let z0 = origin.y + lot.bz0 as f32 * BAY_M;
        let x1 = origin.x + lot.bx1 as f32 * BAY_M;
        let z1 = origin.y + lot.bz1 as f32 * BAY_M;
        let area = (w * d) as f32;
        let mut floors = 3.0 + downtown.powf(1.1) * 62.0 * (0.25 + 0.75 * r.f()) * (0.6 + 0.4 * (area / 90.0).min(1.5));
        floors += 9.0 * r.f() * r.f();
        if downtown > 0.5 && r.chance(0.07) {
            floors += 22.0;
        }
        let floors = floors.round().max(3.0) as u32;
        let kind = pick_facade(floors, &mut r);
        let perimeter = [
            (z0 - (c.y - 25.0)).abs() < 2.5,
            (z1 - (c.y + 25.0)).abs() < 2.5,
            (x0 - (c.x - 25.0)).abs() < 2.5,
            (x1 - (c.x + 25.0)).abs() < 2.5,
        ];
        let parts = plan_parts(&mut r, [x0, z0, x1, z1], floors);
        planned.push((r, parts, floors, kind, perimeter));
    }
    // Every building knows its neighbours: the walls they stand against are never seen.
    for (k, (r, parts, floors, kind, perimeter)) in planned.iter().enumerate() {
        let others: Vec<&Part> = planned
            .iter()
            .enumerate()
            .filter(|(o, _)| *o != k)
            .flat_map(|(_, p)| p.1.iter())
            .collect();
        let mut r = r.clone();
        building(ch, lights, steam, &mut r, parts, &others, *floors, *kind, *perimeter);
    }
}

fn pick_facade(floors: u32, r: &mut Rng) -> Facade {
    let p = r.f();
    if floors > 30 {
        if p < 0.55 {
            Facade::Glass
        } else if p < 0.78 {
            Facade::Stone
        } else {
            Facade::Concrete
        }
    } else if floors > 10 {
        if p < 0.3 {
            Facade::Concrete
        } else if p < 0.55 {
            Facade::Glass
        } else if p < 0.78 {
            Facade::Stone
        } else {
            Facade::Brick
        }
    } else if p < 0.5 {
        Facade::Brick
    } else if p < 0.78 {
        Facade::Stone
    } else {
        Facade::Concrete
    }
}

fn facade_slot(k: Facade) -> usize {
    match k {
        Facade::Concrete => 0,
        Facade::Brick => 1,
        Facade::Glass => 2,
        Facade::Stone => 3,
    }
}

struct Part {
    x0: f32,
    z0: f32,
    x1: f32,
    z1: f32,
    fs: u32,
    nf: u32,
}

/// The masses of one building: a podium, the tower on it and its crown (or one block).
fn plan_parts(rng: &mut Rng, rect: [f32; 4], floors: u32) -> Vec<Part> {
    let [x0, z0, x1, z1] = rect;
    let (wb, db) = (((x1 - x0) / BAY_M).round() as i32, ((z1 - z0) / BAY_M).round() as i32);
    let mut parts = Vec::new();
    if floors >= 14 && wb >= 8 && db >= 8 && rng.chance(0.65) {
        let n_pod = ((floors as f32 * rng.range(0.14, 0.3)).round() as u32).max(3);
        let mut ins = [0i32; 4]; // x0, x1, z0, z1 in bays
        for v in &mut ins {
            *v = rng.int(3) as i32;
        }
        if ins.iter().all(|&v| v == 0) {
            ins[rng.int(4) as usize] = 2;
        }
        // keep the tower at least 5 bays each way
        while wb - ins[0] - ins[1] < 5 {
            ins[0] = (ins[0] - 1).max(0);
            ins[1] = (ins[1] - 1).max(0);
        }
        while db - ins[2] - ins[3] < 5 {
            ins[2] = (ins[2] - 1).max(0);
            ins[3] = (ins[3] - 1).max(0);
        }
        let (tx0, tx1) = (x0 + ins[0] as f32 * BAY_M, x1 - ins[1] as f32 * BAY_M);
        let (tz0, tz1) = (z0 + ins[2] as f32 * BAY_M, z1 - ins[3] as f32 * BAY_M);
        let mut tower_floors = floors - n_pod;
        parts.push(Part {
            x0,
            z0,
            x1,
            z1,
            fs: 0,
            nf: n_pod,
        });
        let crown = floors >= 40 && rng.chance(0.55) && (tx1 - tx0) / BAY_M >= 7.0 && (tz1 - tz0) / BAY_M >= 7.0;
        if crown {
            let n_crown = ((floors as f32 * 0.12).round() as u32).max(3);
            tower_floors -= n_crown;
            parts.push(Part {
                x0: tx0,
                z0: tz0,
                x1: tx1,
                z1: tz1,
                fs: n_pod,
                nf: tower_floors,
            });
            parts.push(Part {
                x0: tx0 + BAY_M,
                z0: tz0 + BAY_M,
                x1: tx1 - BAY_M,
                z1: tz1 - BAY_M,
                fs: n_pod + tower_floors,
                nf: n_crown,
            });
        } else {
            parts.push(Part {
                x0: tx0,
                z0: tz0,
                x1: tx1,
                z1: tz1,
                fs: n_pod,
                nf: tower_floors,
            });
        }
    } else {
        parts.push(Part {
            x0,
            z0,
            x1,
            z1,
            fs: 0,
            nf: floors,
        });
    }
    parts
}

impl Part {
    /// Bottom and top of its walls (the ground for a podium: the shop floor is under it).
    fn span(&self) -> (f32, f32) {
        let y0 = if self.fs == 0 {
            0.0
        } else {
            SHOP_M + self.fs as f32 * FLOOR_M
        };
        (y0, SHOP_M + (self.fs + self.nf) as f32 * FLOOR_M)
    }
}

/// How high from the ground the neighbouring buildings hide a wall (its bottom corner `a`,
/// running along `right` for `len` meters, facing `n`): the lowest cover over its length,
/// sampled once per bay. Lots tile the block on the bay grid, so walls that touch share a plane.
fn hidden_height(others: &[&Part], a: Vec3, right: Vec3, n: Vec3, len: f32) -> f32 {
    let mut lowest = f32::MAX;
    let mut t = BAY_M * 0.5;
    let mut spans: Vec<(f32, f32)> = Vec::new();
    while t < len {
        let p = a + right * t;
        spans.clear();
        for q in others {
            let touches = if n.z < -0.5 {
                (q.z1 - p.z).abs() < 0.01 && q.x0 < p.x && p.x < q.x1
            } else if n.z > 0.5 {
                (q.z0 - p.z).abs() < 0.01 && q.x0 < p.x && p.x < q.x1
            } else if n.x < -0.5 {
                (q.x1 - p.x).abs() < 0.01 && q.z0 < p.z && p.z < q.z1
            } else {
                (q.x0 - p.x).abs() < 0.01 && q.z0 < p.z && p.z < q.z1
            };
            if touches {
                spans.push(q.span());
            }
        }
        spans.sort_by(|u, v| u.0.total_cmp(&v.0));
        let mut cover = 0.0f32;
        for (y0, y1) in &spans {
            if *y0 > cover + 0.01 {
                break;
            }
            cover = cover.max(*y1);
        }
        lowest = lowest.min(cover);
        if lowest <= 0.0 {
            return 0.0;
        }
        t += BAY_M;
    }
    if lowest == f32::MAX { 0.0 } else { lowest }
}

/// One building: its parts' walls (with the window atlas), shop fronts, details and roofs.
/// Walls (or their lower parts) that the buildings in `others` stand against are not built.
#[allow(clippy::too_many_arguments)]
fn building(
    ch: &mut ChunkBuild,
    lights: &mut Vec<LightSpot>,
    steam: &mut Vec<Vec3>,
    rng: &mut Rng,
    parts: &[Part],
    others: &[&Part],
    floors: u32,
    kind: Facade,
    perimeter: [bool; 4],
) {
    let slot = facade_slot(kind);
    let tint = {
        let v = rng.range(0.55, 1.17);
        Vec4::new(v * rng.range(0.85, 1.12), v, v * rng.range(0.8, 1.15), 1.0)
    };
    let n_parts = parts.len();
    for part in parts.iter().filter(|p| p.fs == 0) {
        ch.solids.push(([part.x0, part.z0, part.x1, part.z1], "building"));
    }
    for (pi, part) in parts.iter().enumerate() {
        let y0 = SHOP_M + part.fs as f32 * FLOOR_M;
        let y1 = SHOP_M + (part.fs + part.nf) as f32 * FLOOR_M;
        let top_ref = y1;
        let voff = rng.int(FLOORS) as f32;
        let (px0, pz0, px1, pz1) = (part.x0, part.z0, part.x1, part.z1);
        // (bottom-left corner seen from outside, right axis, normal, length)
        let sides = [
            (Vec3::new(px1, 0.0, pz0), Vec3::NEG_X, Vec3::NEG_Z, px1 - px0),
            (Vec3::new(px0, 0.0, pz1), Vec3::X, Vec3::Z, px1 - px0),
            (Vec3::new(px0, 0.0, pz0), Vec3::Z, Vec3::NEG_X, pz1 - pz0),
            (Vec3::new(px1, 0.0, pz1), Vec3::NEG_Z, Vec3::X, pz1 - pz0),
        ];
        for (si, (corner, right, n, len)) in sides.into_iter().enumerate() {
            let hidden = hidden_height(others, corner, right, n, len);
            if hidden >= y1 - 0.01 {
                continue;
            }
            let uoff = rng.int(BAYS) as f32;
            let u0 = uoff / BAYS as f32;
            let u1 = u0 + (len / BAY_M) / BAYS as f32;
            let v = |y: f32| (voff + (top_ref - y) / FLOOR_M) / FLOORS as f32;
            let wall_y0 = if part.fs == 0 { SHOP_M } else { y0 }.max(hidden);
            let bl = Vec3::new(corner.x, wall_y0, corner.z);
            let uvs = |ya: f32, yb: f32| [[u0, v(ya)], [u1, v(ya)], [u1, v(yb)], [u0, v(yb)]];
            // Two layers: the real wall texture tiled at world scale, and the window atlas just
            // in front of it (alpha-masked). Glass towers are the atlas alone.
            let has_wall = kind != Facade::Glass;
            let off = if has_wall { n * 0.07 } else { Vec3::ZERO };
            let uo = rng.f() * 12.0;
            let band = |ch: &mut ChunkBuild, ya: f32, yb: f32, ca: Vec4, cb: Vec4| {
                let a = Vec3::new(bl.x, ya, bl.z);
                let b2 = a + right * len;
                let up = Vec3::Y * (yb - ya);
                ch.facade[slot].quad_colors(
                    [a + off, b2 + off, b2 + off + up, a + off + up],
                    n,
                    uvs(ya, yb),
                    [ca, ca, cb, cb],
                );
                if has_wall {
                    let (u0m, u1m) = (uo / 4.0, (uo + len) / 4.0);
                    ch.wall[slot].quad_colors(
                        [a, b2, b2 + up, a + up],
                        n,
                        [[u0m, -ya / 4.0], [u1m, -ya / 4.0], [u1m, -yb / 4.0], [u0m, -yb / 4.0]],
                        [ca, ca, cb, cb],
                    );
                }
            };
            if part.fs == 0 && wall_y0 < SHOP_M + 9.0 {
                // baked ambient occlusion: the wall darkens toward the street
                let ym = wall_y0 + (y1 - wall_y0).min(9.0);
                let dark = tint * Vec4::new(0.45, 0.45, 0.45, 1.0);
                band(ch, wall_y0, ym, dark, tint);
                if y1 > ym + 0.01 {
                    band(ch, ym, y1, tint, tint);
                }
            } else {
                band(ch, wall_y0, y1, tint, tint);
            }
            wall_details(
                ch,
                rng,
                kind,
                [bl, right, n],
                len,
                wall_y0,
                y1,
                part.fs == 0 && perimeter[si],
            );
            if part.fs == 0 && hidden < SHOP_M {
                let bl = Vec3::new(corner.x, 0.0, corner.z);
                let br = bl + right * len;
                let up = Vec3::Y * SHOP_M;
                let su = rng.int(BAYS) as f32 / BAYS as f32;
                let su1 = su + (len / BAY_M) / BAYS as f32;
                ch.shop.quad(
                    [bl, br, br + up, bl + up],
                    n,
                    [[su, 1.0], [su1, 1.0], [su1, 0.0], [su, 0.0]],
                    Vec4::ONE,
                );
                // light spilling from the shops onto the pavement
                if pi == 0 && perimeter[si] {
                    let warm = rng.chance(0.7);
                    let col = if warm {
                        Vec4::new(1.0, 0.66, 0.32, 1.0) * 0.34
                    } else {
                        Vec4::new(0.55, 0.75, 1.0, 1.0) * 0.3
                    };
                    let mid = (bl + br) * 0.5 + Vec3::Y * (KERB_H + 0.02);
                    glow_rect(
                        &mut ch.glow,
                        mid,
                        right * (len * 0.5 + 2.5),
                        n * 4.2,
                        Vec4::new(col.x, col.y, col.z, 1.0),
                    );
                }
            }
        }
        // roof
        let ty = y1;
        let q = [
            Vec3::new(px0, ty, pz1),
            Vec3::new(px1, ty, pz1),
            Vec3::new(px1, ty, pz0),
            Vec3::new(px0, ty, pz0),
        ];
        let uv = |p: Vec3| [p.x / ROOF_TILE_M, p.z / ROOF_TILE_M];
        ch.roof
            .quad(q, Vec3::Y, [uv(q[0]), uv(q[1]), uv(q[2]), uv(q[3])], Vec4::ONE);
        cornice(ch, [px0, pz0, px1, pz1], y1, kind);
        if pi == n_parts - 1 {
            roof_details(ch, steam, rng, [px0, pz0, px1, pz1], ty, floors);
        }
        // a blade sign on a street side of the podium
        if pi == 0 && rng.chance(0.55) {
            let candidates: Vec<usize> = (0..4).filter(|&s| perimeter[s]).collect();
            if !candidates.is_empty() {
                let s = candidates[rng.int(candidates.len() as u32) as usize];
                let neon = [
                    cell::NEON_CYAN,
                    cell::NEON_MAGENTA,
                    cell::NEON_ORANGE,
                    cell::LAMP_WARM,
                    cell::GREEN,
                ][rng.int(5) as usize];
                blade_sign(ch, lights, rng, [px0, pz0, px1, pz1], s, neon);
            }
        }
    }
}

fn blade_sign(ch: &mut ChunkBuild, lights: &mut Vec<LightSpot>, rng: &mut Rng, r: [f32; 4], side: usize, neon: u32) {
    let [x0, z0, x1, z1] = r;
    let (along_x, normal, fixed) = match side {
        0 => (true, -1.0f32, z0),
        1 => (true, 1.0, z1),
        2 => (false, -1.0, x0),
        _ => (false, 1.0, x1),
    };
    let len = if along_x { x1 - x0 } else { z1 - z0 };
    let t = rng.range(2.5, (len - 2.5).max(2.6));
    let (y0, y1) = (3.4, 5.6);
    let depth = 1.3;
    let (min, max, cells) = if along_x {
        let x = x0 + t;
        let (za, zb) = if normal < 0.0 {
            (fixed - depth, fixed)
        } else {
            (fixed, fixed + depth)
        };
        (
            Vec3::new(x - 0.15, y0, za),
            Vec3::new(x + 0.15, y1, zb),
            [neon, neon, cell::STEEL, cell::STEEL, cell::STEEL, cell::STEEL],
        )
    } else {
        let z = z0 + t;
        let (xa, xb) = if normal < 0.0 {
            (fixed - depth, fixed)
        } else {
            (fixed, fixed + depth)
        };
        (
            Vec3::new(xa, y0, z - 0.15),
            Vec3::new(xb, y1, z + 0.15),
            [cell::STEEL, cell::STEEL, cell::STEEL, cell::STEEL, neon, neon],
        )
    };
    ch.props_hot.box_cells(min, max, cells, Vec4::ONE);
    let color = match neon {
        cell::NEON_CYAN => Vec3::new(0.1, 0.8, 1.0),
        cell::NEON_MAGENTA => Vec3::new(1.0, 0.12, 0.55),
        cell::NEON_ORANGE => Vec3::new(1.0, 0.45, 0.08),
        cell::GREEN => Vec3::new(0.1, 1.0, 0.4),
        _ => Vec3::new(1.0, 0.72, 0.4),
    };
    let c = (min + max) * 0.5;
    let axis = if along_x { Vec3::X } else { Vec3::Z };
    let out = if along_x {
        Vec3::new(0.0, 0.0, normal)
    } else {
        Vec3::new(normal, 0.0, 0.0)
    };
    let sc = Vec3::new(c.x, KERB_H + 0.02, c.z) + out * 3.5;
    streak(&mut ch.streaks, sc, axis, 7.0, 0.6, color * 0.7);
    lights.push(LightSpot {
        pos: c + Vec3::new(0.0, 0.0, 0.0),
        color,
        intensity: 4.0,
        range: 11.0,
    });
}

fn roof_details(ch: &mut ChunkBuild, steam: &mut Vec<Vec3>, rng: &mut Rng, r: [f32; 4], y: f32, floors: u32) {
    let [x0, z0, x1, z1] = r;
    let c = Vec4::new(0.9, 0.9, 0.92, 1.0);
    let t = 0.35;
    let h = 0.9;
    let b = &mut ch.props_cold;
    // parapet
    b.box_cell(Vec3::new(x0, y, z0), Vec3::new(x1, y + h, z0 + t), cell::CONCRETE, c);
    b.box_cell(Vec3::new(x0, y, z1 - t), Vec3::new(x1, y + h, z1), cell::CONCRETE, c);
    b.box_cell(
        Vec3::new(x0, y, z0 + t),
        Vec3::new(x0 + t, y + h, z1 - t),
        cell::CONCRETE,
        c,
    );
    b.box_cell(
        Vec3::new(x1 - t, y, z0 + t),
        Vec3::new(x1, y + h, z1 - t),
        cell::CONCRETE,
        c,
    );
    let (w, d) = (x1 - x0, z1 - z0);
    if w < 6.0 || d < 6.0 {
        return;
    }
    let n = 2 + rng.int(5);
    for _ in 0..n {
        let sx = rng.range(1.2, 3.8).min(w * 0.3);
        let sz = rng.range(1.2, 3.2).min(d * 0.3);
        let sy = rng.range(0.7, 2.2);
        let px = rng.range(x0 + 1.0, x1 - 1.0 - sx);
        let pz = rng.range(z0 + 1.0, z1 - 1.0 - sz);
        b.box_cell(
            Vec3::new(px, y, pz),
            Vec3::new(px + sx, y + sy, pz + sz),
            cell::CONCRETE,
            c,
        );
        // fan grille on top of some
        if rng.chance(0.4) {
            b.box_cell(
                Vec3::new(px + 0.2, y + sy, pz + 0.2),
                Vec3::new(px + sx - 0.2, y + sy + 0.12, pz + sz - 0.2),
                cell::STEEL,
                Vec4::ONE,
            );
        }
        if rng.chance(0.1) {
            steam.push(Vec3::new(px + sx * 0.5, y + sy + 0.2, pz + sz * 0.5));
        }
    }
    if floors > 8 && rng.chance(0.3) {
        let px = rng.range(x0 + 2.5, x1 - 2.5);
        let pz = rng.range(z0 + 2.5, z1 - 2.5);
        b.cylinder(
            Vec3::new(px, y + 1.2, pz),
            Vec3::Y,
            1.3,
            2.6,
            12,
            cell::RUBBER,
            Vec4::new(0.6, 0.4, 0.3, 1.0),
        );
        for (dx, dz) in [(-0.8, -0.8), (0.8, -0.8), (-0.8, 0.8), (0.8, 0.8)] {
            b.box_cell(
                Vec3::new(px + dx - 0.08, y, pz + dz - 0.08),
                Vec3::new(px + dx + 0.08, y + 1.2, pz + dz + 0.08),
                cell::STEEL,
                Vec4::ONE,
            );
        }
    }
    if floors >= 22 && rng.chance(0.85) {
        let px = (x0 + x1) * 0.5 + rng.range(-w * 0.2, w * 0.2);
        let pz = (z0 + z1) * 0.5 + rng.range(-d * 0.2, d * 0.2);
        let hh = rng.range(10.0, 26.0);
        b.cylinder(Vec3::new(px, y, pz), Vec3::Y, 0.14, hh, 6, cell::STEEL, Vec4::ONE);
        ch.props_hot.box_cell(
            Vec3::new(px - 0.22, y + hh, pz - 0.22),
            Vec3::new(px + 0.22, y + hh + 0.5, pz + 0.22),
            cell::RED,
            Vec4::ONE,
        );
    } else if (6..20).contains(&floors) && rng.chance(0.14) {
        // a rooftop billboard
        let neon = [cell::NEON_CYAN, cell::NEON_MAGENTA, cell::NEON_ORANGE][rng.int(3) as usize];
        let wsign = (w * 0.6).min(12.0);
        let cx = (x0 + x1) * 0.5;
        let cz = (z0 + z1) * 0.5;
        ch.props_hot.box_cells(
            Vec3::new(cx - wsign * 0.5, y + 2.0, cz - 0.25),
            Vec3::new(cx + wsign * 0.5, y + 6.0, cz + 0.25),
            [cell::STEEL, cell::STEEL, cell::STEEL, cell::STEEL, neon, neon],
            Vec4::ONE,
        );
        for dx in [-wsign * 0.4, wsign * 0.4] {
            ch.props_cold.box_cell(
                Vec3::new(cx + dx - 0.15, y, cz - 0.15),
                Vec3::new(cx + dx + 0.15, y + 2.0, cz + 0.15),
                cell::STEEL,
                Vec4::ONE,
            );
        }
    }
}

/// Box on a wall: `along` meters from the wall's left end, `w` wide, projecting `depth`.
#[allow(clippy::too_many_arguments)]
fn wall_box(
    b: &mut MeshBuilder,
    frame: [Vec3; 3],
    along: f32,
    w: f32,
    depth: f32,
    y0: f32,
    y1: f32,
    cell: u32,
    c: Vec4,
) {
    let [bl, right, n] = frame;
    let a = bl + right * along;
    let e = bl + right * (along + w) + n * depth;
    let min = Vec3::new(a.x.min(e.x), y0, a.z.min(e.z));
    let max = Vec3::new(a.x.max(e.x), y1, a.z.max(e.z));
    // the back stands against the wall
    b.box_against(min, max, cell, c, -n);
}

/// Pilasters, string courses, balconies and wall-mounted air conditioners on one wall.
#[allow(clippy::too_many_arguments)]
fn wall_details(
    ch: &mut ChunkBuild,
    rng: &mut Rng,
    kind: Facade,
    frame: [Vec3; 3],
    len: f32,
    y0: f32,
    y1: f32,
    street: bool,
) {
    let c = Vec4::new(0.85, 0.83, 0.8, 1.0);
    let floors = ((y1 - y0) / FLOOR_M) as u32;
    // Deep fins catch the low sun along curtain walls. A projecting mechanical
    // band every few floors breaks up the tower silhouette.
    if kind == Facade::Glass {
        let finish = Vec4::new(0.64, 0.71, 0.76, 1.0);
        let bays = (len / BAY_M).round() as usize;
        let step = if floors > 24 { 1 } else { 2 };
        for bay in (0..=bays).step_by(step) {
            let at = (bay as f32 * BAY_M - 0.09).clamp(0.0, len - 0.18);
            wall_box(&mut ch.props_cold, frame, at, 0.18, 0.38, y0, y1, cell::STEEL, finish);
        }
        for f in (0..floors).step_by(7) {
            let y = y1 - f as f32 * FLOOR_M;
            wall_box(
                &mut ch.props_cold,
                frame,
                0.0,
                len,
                0.46,
                y - 0.42,
                y,
                cell::STEEL,
                finish,
            );
        }
    }
    if matches!(kind, Facade::Brick | Facade::Stone) {
        for along in [0.0, len - 0.5] {
            wall_box(
                &mut ch.props_cold,
                frame,
                along,
                0.5,
                0.22,
                y0 - 0.2,
                y1,
                cell::CONCRETE,
                c,
            );
        }
    }
    if matches!(kind, Facade::Stone | Facade::Concrete) && floors > 4 {
        let mut f = 4;
        while f < floors {
            let y = y0 + f as f32 * FLOOR_M;
            wall_box(
                &mut ch.props_cold,
                frame,
                0.0,
                len,
                0.3,
                y - 0.15,
                y + 0.15,
                cell::CONCRETE,
                c,
            );
            f += 5;
        }
    }
    if street && floors <= 14 && !matches!(kind, Facade::Glass) && rng.chance(0.4) {
        let w = (len * 0.55).max(3.0);
        let along = (len - w) * 0.5;
        let mut f = 1;
        while f < floors.min(10) {
            let y = y0 + f as f32 * FLOOR_M;
            wall_box(&mut ch.props_cold, frame, along, w, 1.3, y - 0.2, y, cell::CONCRETE, c);
            wall_box(
                &mut ch.props_cold,
                frame,
                along,
                w,
                1.3,
                y,
                y + 0.45,
                cell::STEEL,
                Vec4::ONE,
            );
            f += 2;
        }
    }
    if !matches!(kind, Facade::Glass) && rng.chance(0.6) {
        for _ in 0..(1 + rng.int(4)) {
            let along = rng.range(1.0, (len - 2.0).max(1.1));
            let y = y0 + (1 + rng.int(floors.max(2) - 1)) as f32 * FLOOR_M - 1.1;
            wall_box(
                &mut ch.props_cold,
                frame,
                along,
                0.9,
                0.5,
                y,
                y + 0.6,
                cell::CONCRETE,
                Vec4::new(0.9, 0.9, 0.95, 1.0),
            );
        }
    }
}

/// A projecting cornice ring around a roof edge.
fn cornice(ch: &mut ChunkBuild, r: [f32; 4], y: f32, kind: Facade) {
    let [x0, z0, x1, z1] = r;
    let o = if kind == Facade::Glass { 0.15 } else { 0.5 };
    let c = Vec4::new(0.8, 0.78, 0.76, 1.0);
    let (lo, hi) = (y - 0.55, y + 0.05);
    let b = &mut ch.props_cold;
    // each strip's back stands against the wall
    b.box_against(
        Vec3::new(x0 - o, lo, z0 - o),
        Vec3::new(x1 + o, hi, z0),
        cell::CONCRETE,
        c,
        Vec3::Z,
    );
    b.box_against(
        Vec3::new(x0 - o, lo, z1),
        Vec3::new(x1 + o, hi, z1 + o),
        cell::CONCRETE,
        c,
        Vec3::NEG_Z,
    );
    b.box_against(
        Vec3::new(x0 - o, lo, z0),
        Vec3::new(x0, hi, z1),
        cell::CONCRETE,
        c,
        Vec3::X,
    );
    b.box_against(
        Vec3::new(x1, lo, z0),
        Vec3::new(x1 + o, hi, z1),
        cell::CONCRETE,
        c,
        Vec3::NEG_X,
    );
}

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

    /// A wall another building stands against is not built: two lots sharing a wall, the lower
    /// one's wall is gone, the taller one keeps only the part above its neighbour's roof.
    #[test]
    fn walls_against_neighbours_are_not_built() {
        let low = Part {
            x0: 0.0,
            z0: 0.0,
            x1: 3.6 * 4.0,
            z1: 3.6 * 4.0,
            fs: 0,
            nf: 3,
        };
        let tall = Part {
            x0: 3.6 * 4.0,
            z0: 0.0,
            x1: 3.6 * 8.0,
            z1: 3.6 * 4.0,
            fs: 0,
            nf: 10,
        };
        let len = 3.6 * 4.0;
        // the low building's +X wall (facing the tall one): hidden all the way up
        let h = hidden_height(&[&tall], Vec3::new(low.x1, 0.0, low.z1), Vec3::NEG_Z, Vec3::X, len);
        assert!(h >= low.span().1);
        // the tall one's −X wall: hidden up to the low roof only
        let h = hidden_height(&[&low], Vec3::new(tall.x0, 0.0, tall.z0), Vec3::Z, Vec3::NEG_X, len);
        assert!((h - low.span().1).abs() < 1e-3, "{h}");
        // a street wall: nothing hides it
        let h = hidden_height(&[&tall], Vec3::new(low.x0, 0.0, low.z0), Vec3::Z, Vec3::NEG_X, len);
        assert_eq!(h, 0.0);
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
