//! Solid voxelization by oriented crossings followed by surface nets.
use crate::{projection::Triangles, recalculate_smooth_normals, validate_geometry};
use glam::Vec3;
use space3d_core::MeshData;

/// Remesh the union of closed, consistently wound shells. Resolution (4..=192) is
/// the voxel count on the longest axis. Thin features below a voxel can disappear.
/// Produces a new indexed surface with smooth normals. UVs and colours do not transfer.
pub fn voxel_remesh(mesh: &MeshData, resolution: u32) -> Result<MeshData, &'static str> {
    validate_geometry(mesh)?;
    if !(4..=192).contains(&resolution) {
        return Err("voxel resolution must be 4..=192");
    }
    let (lo, hi) = mesh.aabb();
    let span = hi - lo;
    if span.min_element() <= 0. {
        return Err("expected closed volume");
    }
    let step = span.max_element() / resolution as f32;
    if !step.is_normal() {
        return Err("unsupported voxel scale");
    }
    let [nx, ny, nz] = (span / step).ceil().to_array().map(|n| n as usize + 4);
    let at = |x: usize, y: usize, z: usize| x + nx * (y + ny * z);
    let mut inside = vec![false; nx * ny * nz];
    let tree = Triangles::new(mesh);
    let origin = lo - Vec3::splat(1.5 * step);
    let mut crossings = Vec::new();
    for z in 1..nz - 1 {
        for y in 1..ny - 1 {
            crossings.clear();
            // Tiny offsets keep coplanar face diagonals from double-counting crossings.
            let p = origin + Vec3::new(0., y as f32 + 0.0013, z as f32 + 0.0027) * step;
            tree.hits(p, Vec3::X, 0., nx as f32 * step, |h| {
                crossings.push((h.distance, h.normal.x.signum() as i32));
                true
            });
            crossings.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
            let mut winding = 0;
            let mut next = 0;
            for x in 1..nx - 1 {
                while next < crossings.len() && crossings[next].0 <= x as f32 * step {
                    winding += crossings[next].1;
                    next += 1;
                }
                inside[at(x, y, z)] = winding != 0;
            }
        }
    }
    // A vertex at the mean of a mixed cell's edge crossings. Each crossing
    // joins four such cells, all already visited in this traversal.
    let mut out = MeshData::default();
    let mut ids = vec![u32::MAX; inside.len()];
    let stride = [1, nx, nx * ny];
    for z in 0..nz - 1 {
        for y in 0..ny - 1 {
            for x in 0..nx - 1 {
                let i = at(x, y, z);
                let mut sum = Vec3::ZERO;
                let mut count = 0;
                for axis in 0..3 {
                    let u = (axis + 1) % 3;
                    let v = (axis + 2) % 3;
                    for k in 0..4 {
                        let j = i + (k & 1) * stride[u] + (k >> 1) * stride[v];
                        if inside[j] != inside[j + stride[axis]] {
                            let mut mid = Vec3::ZERO;
                            mid[axis] = 0.5;
                            mid[u] = (k & 1) as f32;
                            mid[v] = (k >> 1) as f32;
                            sum += mid;
                            count += 1;
                        }
                    }
                }
                if count == 0 {
                    continue;
                }
                let pos = origin + (Vec3::new(x as f32, y as f32, z as f32) + sum / count as f32) * step;
                ids[i] = out.positions.len() as u32;
                out.positions.push(pos.into());
                for axis in 0..3 {
                    if inside[i] == inside[i + stride[axis]] {
                        continue;
                    }
                    let (u, v) = (stride[(axis + 1) % 3], stride[(axis + 2) % 3]);
                    let (u, v) = if inside[i] { (u, v) } else { (v, u) };
                    let [a, b, c, d] = [i, i - u, i - u - v, i - v].map(|j| ids[j]);
                    out.indices.extend([a, b, c, a, c, d]);
                }
            }
        }
    }
    if out.indices.is_empty() {
        return Err("empty voxel grid: check winding and resolution");
    }
    recalculate_smooth_normals(&mut out);
    Ok(out)
}
