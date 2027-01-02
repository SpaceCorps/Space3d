//! Deterministic UV-space detail transfer.
use crate::{
    compute_mikktspace_tangents, has_normals, has_uvs,
    projection::{Triangles, interp, raster},
    recalculate_smooth_normals, validate_geometry,
};
use glam::{Vec2, Vec3, Vec4};
use space3d_core::{ImageData, MeshData};

/// Settings for [bake_detail]. Distances are in the common mesh coordinate system.
#[derive(Clone, Copy, Debug)]
pub struct BakeSettings {
    /// Width and height in texels, 1..=4096.
    pub size: u32,
    /// Maximum distance from the low surface along either side of its normal.
    pub distance: f32,
    /// Maximum occluder distance from a high surface hit.
    pub ao_radius: f32,
    /// Cosine-weighted hemisphere rays per hit, 0 to skip AO.
    pub ao_samples: u32,
}
impl Default for BakeSettings {
    fn default() -> Self {
        Self {
            size: 512,
            distance: 0.1,
            ao_radius: 0.2,
            ao_samples: 16,
        }
    }
}
/// Linear RGBA8 data maps. Uncovered texels have zero alpha.
pub struct BakedDetail {
    /// Tangent-space normals (+Y green up).
    pub normal: ImageData,
    /// Visibility in RGB (white = open).
    pub occlusion: ImageData,
}

/// Project high-detail faces onto the low mesh's non-overlapping UV0 islands.
/// Both meshes must share a coordinate system. Hits use the nearest surface along
/// either direction of the interpolated low normal. Run large bakes on a compute worker.
pub fn bake_detail(high: &MeshData, low: &MeshData, cfg: BakeSettings) -> Result<BakedDetail, &'static str> {
    validate_geometry(high)?;
    validate_geometry(low)?;
    if !has_uvs(low) || low.uvs.iter().flatten().any(|x| !x.is_finite()) {
        return Err("low mesh needs finite UVs");
    }
    if !(1..=4096).contains(&cfg.size)
        || cfg.ao_samples > 1024
        || [cfg.distance, cfg.ao_radius].iter().any(|d| *d <= 0. || !d.is_finite())
    {
        return Err("invalid bake settings");
    }
    let mut m = low.clone();
    if !has_normals(&m) || m.normals.iter().any(|n| Vec3::from(*n).try_normalize().is_none()) {
        recalculate_smooth_normals(&mut m);
    }
    let (m, tangents) = compute_mikktspace_tangents(&m);
    if tangents.len() != m.vertex_count() {
        return Err("invalid tangent frame");
    }
    let tree = Triangles::new(high);
    let mut normal = ImageData::filled(cfg.size, cfg.size, [128, 128, 255, 0]);
    let mut occlusion = ImageData::filled(cfg.size, cfg.size, [255, 255, 255, 0]);
    let bias = cfg.ao_radius * 1e-4;
    let mut covered = false;
    for tri in m.indices.as_chunks::<3>().0 {
        let ids = tri.map(|i| i as usize);
        raster(ids.map(|i| Vec2::from(m.uvs[i])), cfg.size, |x, y, w| {
            let p = interp(&m.positions, ids, w);
            let Some(n) = interp(&m.normals, ids, w).try_normalize() else {
                return;
            };
            let mut nearest = None;
            let mut best = f32::MAX;
            tree.hits(p, n, -cfg.distance, cfg.distance, |h| {
                if h.distance.abs() < best {
                    best = h.distance.abs();
                    nearest = Some(h);
                }
                true
            });
            let Some(h) = nearest else { return };
            let hn = if has_normals(high) {
                interp(&high.normals, h.ids, h.weights)
                    .try_normalize()
                    .unwrap_or(h.normal)
            } else {
                h.normal
            };
            let [a, b, c] = ids.map(|i| Vec4::from(tangents[i]));
            let t = a * w.x + b * w.y + c * w.z;
            let Some(tan) = (t.truncate() - n * t.truncate().dot(n)).try_normalize() else {
                return;
            };
            let bitan = n.cross(tan) * t.w.signum();
            let encode = |v: f32| ((v * 0.5 + 0.5) * 255.).round() as u8;
            normal.set(
                x,
                y,
                [encode(hn.dot(tan)), encode(hn.dot(bitan)), encode(hn.dot(n)), 255],
            );
            covered = true;
            let start = p + n * h.distance + hn * bias;
            let (u, v) = hn.any_orthonormal_pair();
            let mut blocked = 0;
            for i in 0..cfg.ao_samples {
                let r2 = (i as f32 + 0.5) / cfg.ao_samples as f32;
                let (s, c) = (i as f32 * 2.3999631).sin_cos();
                let ray = (u * c + v * s) * r2.sqrt() + hn * (1. - r2).sqrt();
                tree.hits(start, ray, bias, cfg.ao_radius, |_| {
                    blocked += 1;
                    false
                });
            }
            let vis = (255. * (1. - blocked as f32 / cfg.ao_samples.max(1) as f32)).round() as u8;
            occlusion.set(x, y, [vis, vis, vis, 255]);
        });
    }
    if !covered {
        return Err("no projection hits: check UVs, alignment and bake distance");
    }
    Ok(BakedDetail { normal, occlusion })
}
