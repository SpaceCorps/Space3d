//! The ground: rolling forest floor, a plaza at the temple, a stream and a rim of hills. One
//! height function feeds the meshes, the planting and the collisions.

use crate::collide::{Shape, Solid};
use crate::math::{fbm, smoothstep};
use crate::mesh::Mesh;
use space3d::prelude::*;

pub use jungle_world::terrain::{PADS, PLAY_RADIUS, WATER, height, normal, stream_z, trail_distance};

/// Half the extent of the ground meshes.
pub const EXTENT: f32 = 264.0;

fn ground_color(x: f32, z: f32, h: f32) -> Vec4 {
    let patch = fbm(x * 0.07, z * 0.07, 4, 1321);
    let lush = Vec3::new(0.52, 0.72, 0.34);
    let earth = Vec3::new(0.82, 0.68, 0.52);
    let mut c = earth.lerp(lush, smoothstep(0.38, 0.62, patch));
    // Trodden earth along the trails.
    let trail = 1.0 - smoothstep(0.6, 2.6, trail_distance(x, z));
    c = c.lerp(Vec3::new(0.45, 0.32, 0.215), trail * 0.8);
    // Dark wet mud by the water.
    let wet = 1.0 - smoothstep(WATER + 0.05, WATER + 0.55, h);
    c = c.lerp(Vec3::new(0.25, 0.20, 0.14), wet * 0.85);
    c *= 0.82 + 0.3 * fbm(x * 0.31, z * 0.31, 2, 1323);
    c.clamp(Vec3::ZERO, Vec3::ONE).extend(1.0)
}

/// The ground as a grid of chunks: fine where one walks, coarse beyond.
pub fn chunks(forest: &[Solid]) -> Vec<MeshData> {
    let size = 48.0;
    let n = (EXTENT * 2.0 / size).ceil() as i32;
    let mut out = Vec::new();
    for cz in 0..n {
        for cx in 0..n {
            let x0 = -EXTENT + cx as f32 * size;
            let z0 = -EXTENT + cz as f32 * size;
            let center = Vec2::new(x0 + size * 0.5, z0 + size * 0.5);
            // Bake soft contact shade into the vertex colours. Check only trunks
            // and rocks whose footprints overlap this chunk, including seams.
            let feet: Vec<_> = forest
                .iter()
                .filter_map(|s| {
                    let Shape::Cylinder { base, radius, .. } = s.shape else {
                        return None;
                    };
                    let p = Vec2::new(base.x, base.z);
                    let reach = radius * 1.5 + 1.25;
                    ((center - p).abs().max_element() < size * 0.5 + reach).then_some((p, reach))
                })
                .collect();
            let step = if center.length() < 150.0 { 1.0 } else { 4.0 };
            let cells = (size / step) as u32;
            let mut m = Mesh::new();
            for j in 0..=cells {
                for i in 0..=cells {
                    let x = x0 + i as f32 * step;
                    let z = z0 + j as f32 * step;
                    // Coarse chunks sag a little so no gap shows at their seams.
                    let sag = if step > 1.0 && (i == 0 || j == 0 || i == cells || j == cells) {
                        0.35
                    } else {
                        0.0
                    };
                    let h = height(x, z);
                    let pos = Vec2::new(x, z);
                    let mut shade = 1.0_f32;
                    for &(p, reach) in &feet {
                        let d2 = p.distance_squared(pos);
                        if d2 < reach * reach {
                            shade = shade.min(0.39 + 0.61 * smoothstep(0.0, reach, d2.sqrt()));
                        }
                    }
                    m.vertex(
                        Vec3::new(x, h - sag, z),
                        normal(x, z),
                        pos / 4.1,
                        ground_color(x, z, h) * Vec4::new(shade, shade, shade, 1.0),
                    );
                }
            }
            let row = cells + 1;
            for j in 0..cells {
                for i in 0..cells {
                    let a = j * row + i;
                    m.quad(a, a + row, a + row + 1, a + 1);
                }
            }
            out.push(m.finish());
        }
    }
    out
}

/// The stream's surface.
pub fn water() -> MeshData {
    let mut m = Mesh::new();
    let step = 1.5;
    let n = (EXTENT * 2.0 / step) as i32;
    let across = 6;
    for i in 0..=n {
        let x = -EXTENT + i as f32 * step;
        for k in 0..=across {
            let z = stream_z(x) + (k as f32 / across as f32 - 0.5) * 11.0;
            m.vertex(Vec3::new(x, WATER, z), Vec3::Y, Vec2::new(x, z) / 3.2, Vec4::ONE);
        }
    }
    let row = across as u32 + 1;
    for i in 0..n as u32 {
        for k in 0..across as u32 {
            let a = i * row + k;
            m.quad(a, a + 1, a + row + 1, a + row);
        }
    }
    let mut data = m.finish();
    crate::mesh::fix_winding(&mut data);
    data
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ground_chunks_face_up() {
        let all = chunks(&[]);
        let m = &all[all.len() / 2];
        let p = |i: u32| Vec3::from(m.positions[i as usize]);
        let t = &m.indices[..3];
        assert!((p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).y > 0.0);
    }
}
