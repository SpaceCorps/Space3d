//! Mesh attributes and progressive edge-collapse simplification.

mod collapse;
pub use collapse::{EdgeCollapse, simplify_edges, simplify_edges_steps};

use glam::Vec3;
use space3d_core::MeshData;
pub use space3d_core::data::MeshExtras;
use std::collections::{HashMap, HashSet};

/// A coarser copy of a mesh by vertex clustering: the vertices inside each cube of side `cell`
/// (in the mesh's units) become one, the one nearest their middle, with the normals of all of
/// them averaged; triangles that collapse are dropped, and so are repeats of a triangle (the
/// same three vertices in the same winding). Cheap and robust (it needs no manifold mesh), and
/// good for meshes drawn small.
///
/// Not everything inside a cell is joined:
///
/// - Vertices are only joined where their texture coordinates are close too (within
///   [`UV_REACH`] cells' worth of texture, by how much texture the mesh lays over a unit of
///   space): the two sides of a seam lie at one place in space and far apart in the texture,
///   and a triangle between vertices of two islands would be painted with whatever lies between
///   them in the atlas.
/// - Vertices are only joined where their normals face the same way: along the same axis, in
///   the same direction (the largest component of the normal and its sign, six ways in all).
///   The two sides of a thin sheet (a wing, a fin: a face and a reversed copy of it at the same
///   place) so stay two sheets, each with its own normal and winding, and a hard edge between
///   faces that look along different axes keeps its two normals. A reversed copy of a triangle
///   is a triangle of its own, not a repeat: with back faces culled it is the only one seen
///   from its side.
///
/// So seams, the two sides of a sheet and such hard edges are not welded, however large the
/// cell: a mesh that is mostly these gets less simple than its cell alone would make it, and a
/// closed mesh with normals never gets simpler than one vertex for each way it faces.
///
/// A stream (normals, UVs, colours, tangents, second UVs) counts only when it has a value for
/// every position; one of any other length is left out of the result, as an empty one is.
pub fn simplify(data: &MeshData, extras: &MeshExtras, cell: f32) -> (MeshData, MeshExtras) {
    let n = data.positions.len();
    // A stream shorter than the positions cannot be read by a position's index: it is not there.
    let (has_normals, has_uvs) = (data.normals.len() == n, data.uvs.len() == n);
    let (min, _) = data.aabb();
    let inv = 1.0 / cell.max(1e-9);
    let mut ids: HashMap<[i32; 6], u32> = HashMap::with_capacity(n / 4 + 1);
    // How much texture a unit of space is given, over the whole mesh: a cell of space is that much texture across.
    let uv_inv = {
        let (mut space, mut texture) = (0.0f64, 0.0f64);
        if has_uvs {
            for t in data.indices.as_chunks::<3>().0 {
                for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                    let (a, b) = (a as usize, b as usize);
                    space += f64::from(Vec3::from(data.positions[a]).distance(Vec3::from(data.positions[b])));
                    texture += f64::from(glam::Vec2::from(data.uvs[a]).distance(glam::Vec2::from(data.uvs[b])));
                }
            }
        }
        let density = if space > 0.0 { (texture / space) as f32 } else { 0.0 };
        if density > 0.0 {
            1.0 / (cell.max(1e-9) * density * UV_REACH)
        } else {
            0.0
        }
    };
    let mut cluster = Vec::with_capacity(n);
    // Per cluster: the sum of its positions and normals, and how many they are.
    let mut sums: Vec<(Vec3, Vec3, u32)> = Vec::new();
    for (i, p) in data.positions.iter().enumerate() {
        let p = Vec3::from(*p);
        let [x, y, z] = ((p - min) * inv).floor().as_ivec3().to_array();
        let [u, v] = if has_uvs {
            data.uvs[i].map(|c| (c * uv_inv).floor() as i32)
        } else {
            [0, 0]
        };
        let normal = if has_normals {
            Vec3::from(data.normals[i])
        } else {
            Vec3::ZERO
        };
        let key = [x, y, z, u, v, if has_normals { facing(normal) } else { 0 }];
        let id = *ids.entry(key).or_insert_with(|| {
            sums.push((Vec3::ZERO, Vec3::ZERO, 0));
            sums.len() as u32 - 1
        });
        let s = &mut sums[id as usize];
        s.0 += p;
        s.1 += normal;
        s.2 += 1;
        cluster.push(id);
    }
    // The member nearest each cluster's middle stands for it.
    let mut nearest: Vec<(f32, u32)> = vec![(f32::INFINITY, 0); sums.len()];
    for (i, p) in data.positions.iter().enumerate() {
        let c = cluster[i] as usize;
        let d = Vec3::from(*p).distance_squared(sums[c].0 / sums[c].2 as f32);
        if d < nearest[c].0 {
            nearest[c] = (d, i as u32);
        }
    }
    // Copy a stream that has a value for each of the `n` positions; any other is left out.
    fn pick<T: Copy>(nearest: &[(f32, u32)], n: usize, from: &[T], to: &mut Vec<T>) {
        if from.len() == n {
            to.extend(nearest.iter().map(|(_, i)| from[*i as usize]));
        }
    }
    let mut out = MeshData::default();
    let mut out_extras = MeshExtras::new();
    pick(&nearest, n, &data.positions, &mut out.positions);
    pick(&nearest, n, &data.uvs, &mut out.uvs);
    pick(&nearest, n, &data.colors, &mut out.colors);
    pick(&nearest, n, &extras.tangents, &mut out_extras.tangents);
    pick(&nearest, n, &extras.uvs1, &mut out_extras.uvs1);
    if has_normals {
        out.normals.extend(nearest.iter().zip(&sums).map(|((_, i), s)| {
            let mean = s.1.normalize_or_zero();
            if mean == Vec3::ZERO {
                data.normals[*i as usize]
            } else {
                mean.to_array()
            }
        }));
    }
    let mut seen: HashSet<[u32; 3]> = HashSet::with_capacity(data.indices.len() / 6 + 1);
    for t in data.indices.as_chunks::<3>().0 {
        let (a, b, c) = (cluster[t[0] as usize], cluster[t[1] as usize], cluster[t[2] as usize]);
        if a == b || b == c || a == c {
            continue;
        }
        // The same triangle whichever corner it starts at, and not its reverse: the key keeps the winding.
        let key = if a < b && a < c {
            [a, b, c]
        } else if b < c {
            [b, c, a]
        } else {
            [c, a, b]
        };
        if seen.insert(key) {
            out.indices.extend([a, b, c]);
        }
    }
    (out, out_extras)
}

/// Which way a normal faces, for [`simplify`]'s clusters: its largest component and that
/// component's sign (1..=6 for +x, -x, +y, -y, +z, -z). Opposite normals never share a value.
fn facing(normal: Vec3) -> i32 {
    let a = normal.abs();
    let axis = if a.x >= a.y && a.x >= a.z {
        0
    } else if a.y >= a.z {
        1
    } else {
        2
    };
    1 + axis * 2 + i32::from(normal[axis as usize] < 0.0)
}

/// How far apart in the texture [`simplify`] still joins two vertices of one cell of space:
/// this many times the texture a cell of space is across, on average over the mesh.
pub const UV_REACH: f32 = 3.0;

/// [`simplify`] with the smallest cell that leaves at most `ratio` of the mesh's triangles
/// (0.25: a quarter), found by halving. A mesh that cannot be brought that low without
/// vanishing comes back as coarse as it can be; one with no triangles comes back as it is.
pub fn simplify_to(data: &MeshData, extras: &MeshExtras, ratio: f32) -> (MeshData, MeshExtras) {
    let triangles = data.triangle_count();
    let target = ((triangles as f32 * ratio.clamp(0.0, 1.0)) as usize).max(1);
    if triangles <= target {
        return (data.clone(), extras.clone());
    }
    let (min, max) = data.aabb();
    let extent = (max - min).max_element().max(1e-6);
    // Cells from 1/1024 of the mesh (as good as the mesh itself) to half of it, on a log scale
    let cell_at = |t: f32| extent * 2f32.powf(-10.0 + 9.0 * t);
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    let mut best: Option<(MeshData, MeshExtras)> = None;
    for _ in 0..10 {
        let mid = (lo + hi) * 0.5;
        let made = simplify(data, extras, cell_at(mid));
        let count = made.0.triangle_count();
        if count == 0 {
            // too coarse: nothing is left
            hi = mid;
        } else if count <= target {
            best = Some(made);
            hi = mid;
        } else {
            // the coarsest so far that still has triangles, in case the target is never met
            if best.as_ref().is_none_or(|b| b.0.triangle_count() > target) {
                best = Some(made);
            }
            lo = mid;
        }
    }
    best.unwrap_or_else(|| (data.clone(), extras.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A sphere of `rings` by `2 * rings` quads, radius 1, with normals and UVs.
    fn sphere(rings: u32) -> MeshData {
        let mut m = MeshData::default();
        let cols = rings * 2;
        for r in 0..=rings {
            let phi = std::f32::consts::PI * r as f32 / rings as f32;
            for c in 0..=cols {
                let theta = std::f32::consts::TAU * c as f32 / cols as f32;
                let p = Vec3::new(phi.sin() * theta.cos(), phi.cos(), phi.sin() * theta.sin());
                m.positions.push(p.to_array());
                m.normals.push(p.to_array());
                m.uvs.push([c as f32 / cols as f32, r as f32 / rings as f32]);
            }
        }
        for r in 0..rings {
            for c in 0..cols {
                let a = r * (cols + 1) + c;
                let b = a + cols + 1;
                m.indices.extend([a, b, a + 1, a + 1, b, b + 1]);
            }
        }
        m
    }

    #[test]
    fn a_simplified_mesh_is_smaller_and_whole() {
        let full = sphere(48);
        let extras = MeshExtras::new().with_tangents(vec![[1.0, 0.0, 0.0, 1.0]; full.positions.len()]);
        let (coarse, coarse_extras) = simplify(&full, &extras, 0.25);
        assert!(coarse.triangle_count() > 50, "{}", coarse.triangle_count());
        assert!(coarse.triangle_count() * 4 < full.triangle_count());
        // every stream has a value for every vertex, and every index a vertex
        let n = coarse.positions.len();
        assert_eq!(
            (coarse.normals.len(), coarse.uvs.len(), coarse_extras.tangents.len()),
            (n, n, n)
        );
        assert!(coarse.colors.is_empty() && coarse_extras.uvs1.is_empty());
        assert!(coarse.indices.iter().all(|i| (*i as usize) < n));
        // it is still the sphere: vertices on it, normals pointing out, the same bounds within a cell
        for (p, normal) in coarse.positions.iter().zip(&coarse.normals) {
            let (p, normal) = (Vec3::from(*p), Vec3::from(*normal));
            assert!((p.length() - 1.0).abs() < 1e-4);
            assert!(normal.dot(p) > 0.8 && (normal.length() - 1.0).abs() < 1e-3);
        }
        let ((min, max), (full_min, full_max)) = (coarse.aabb(), full.aabb());
        assert!((min - full_min).abs().max_element() < 0.25 && (max - full_max).abs().max_element() < 0.25);
        // no triangle twice in the same winding (a triangle and its reverse are two), none collapsed
        let mut seen = HashSet::new();
        for t in coarse.indices.as_chunks::<3>().0 {
            assert!(t[0] != t[1] && t[1] != t[2] && t[0] != t[2]);
            let first = (0..3).min_by_key(|i| t[*i]).unwrap();
            assert!(seen.insert([t[first], t[(first + 1) % 3], t[(first + 2) % 3]]));
        }
    }

    /// Two sheets at one place with their own islands of the texture (a hull's two sides, a
    /// seam) are not welded into each other, however large the cell: no triangle of the simpler
    /// mesh reaches from one island to the other.
    #[test]
    fn a_seam_is_not_welded() {
        let mut m = MeshData::default();
        let n = 24u32;
        for (sheet, u0) in [(0u32, 0.0f32), (1, 0.6)] {
            for y in 0..=n {
                for x in 0..=n {
                    let (fx, fy) = (x as f32 / n as f32, y as f32 / n as f32);
                    m.positions.push([fx, fy, 0.0]);
                    m.normals.push([0.0, 0.0, if sheet == 0 { 1.0 } else { -1.0 }]);
                    m.uvs.push([u0 + 0.3 * fx, 0.3 * fy]);
                }
            }
            let base = sheet * (n + 1) * (n + 1);
            for y in 0..n {
                for x in 0..n {
                    let a = base + y * (n + 1) + x;
                    let b = a + n + 1;
                    m.indices.extend([a, b, a + 1, a + 1, b, b + 1]);
                }
            }
        }
        let (coarse, _) = simplify(&m, &MeshExtras::new(), 0.2);
        assert!(coarse.triangle_count() > 20 && coarse.triangle_count() * 4 < m.triangle_count());
        for t in coarse.indices.as_chunks::<3>().0 {
            let u: Vec<f32> = t.iter().map(|i| coarse.uvs[*i as usize][0]).collect();
            let island = |u: f32| u >= 0.45;
            assert!(island(u[0]) == island(u[1]) && island(u[1]) == island(u[2]), "{u:?}");
            // and the two sides keep their own normals
            let z: Vec<f32> = t.iter().map(|i| coarse.normals[*i as usize][2]).collect();
            assert!(
                z.iter().all(|z| z.abs() > 0.99) && z[0] == z[1] && z[1] == z[2],
                "{z:?}"
            );
        }
    }

    /// A thin two-sided part as the game makes it: a face and a reversed copy of it a hair
    /// behind, with the same UVs. Both sides survive, each with its own winding and normal.
    #[test]
    fn both_sides_of_a_thin_sheet_are_kept() {
        let mut m = MeshData::default();
        let n = 24u32;
        for back in [false, true] {
            for y in 0..=n {
                for x in 0..=n {
                    let (fx, fy) = (x as f32 / n as f32, y as f32 / n as f32);
                    m.positions.push([fx, fy, if back { -0.001 } else { 0.0 }]);
                    m.normals.push([0.0, 0.0, if back { -1.0 } else { 1.0 }]);
                    m.uvs.push([fx, fy]);
                }
            }
            let base = u32::from(back) * (n + 1) * (n + 1);
            for y in 0..n {
                for x in 0..n {
                    let a = base + y * (n + 1) + x;
                    let b = a + n + 1;
                    if back {
                        m.indices.extend([a, b, a + 1, a + 1, b, b + 1]);
                    } else {
                        m.indices.extend([a, a + 1, b, a + 1, b + 1, b]);
                    }
                }
            }
        }
        let (coarse, _) = simplify(&m, &MeshExtras::new(), 0.2);
        assert!(coarse.triangle_count() > 20 && coarse.triangle_count() * 4 < m.triangle_count());
        let (mut front, mut back) = (0, 0);
        for t in coarse.indices.as_chunks::<3>().0 {
            let [a, b, c] = t.map(|i| Vec3::from(coarse.positions[i as usize]));
            // the way the triangle faces by its winding is the way its vertices' normals point
            let faces = (b - a).cross(c - a).z;
            assert!(faces != 0.0);
            for i in t {
                let z = coarse.normals[*i as usize][2];
                assert!(
                    z.abs() > 0.99 && (z > 0.0) == (faces > 0.0),
                    "normal {z}, facing {faces}"
                );
            }
            if faces > 0.0 {
                front += 1;
            } else {
                back += 1;
            }
        }
        assert!(front > 10 && back > 10, "{front} front, {back} back");
        assert!(
            front * 4 >= back * 3 && back * 4 >= front * 3,
            "{front} front, {back} back"
        );
    }

    /// A stream with fewer values than there are positions is not read (it would be read past
    /// its end): it is left out, as if it were empty.
    #[test]
    fn a_short_stream_is_left_out() {
        let full = sphere(16);
        let n = full.positions.len();
        let whole = MeshExtras::new()
            .with_tangents(vec![[1.0, 0.0, 0.0, 1.0]; n])
            .with_uvs1(vec![[0.5, 0.5]; n]);
        let short = |len: usize| {
            let mut m = full.clone();
            m.colors = vec![[1.0; 4]; n];
            let mut e = whole.clone();
            m.normals.truncate(len);
            m.uvs.truncate(len);
            m.colors.truncate(len);
            e.tangents.truncate(len);
            e.uvs1.truncate(len);
            simplify(&m, &e, 0.3)
        };
        let (coarse, extras) = short(n);
        let v = coarse.positions.len();
        assert!(coarse.triangle_count() > 20);
        assert_eq!([coarse.normals.len(), coarse.uvs.len(), coarse.colors.len()], [v, v, v]);
        assert_eq!([extras.tangents.len(), extras.uvs1.len()], [v, v]);
        for len in [n - 1, n / 2, 1] {
            let (coarse, extras) = short(len);
            assert!(coarse.triangle_count() > 20 && coarse.positions.len() > 10);
            assert!(coarse.indices.iter().all(|i| (*i as usize) < coarse.positions.len()));
            assert!(coarse.normals.is_empty() && coarse.uvs.is_empty() && coarse.colors.is_empty());
            assert!(extras.tangents.is_empty() && extras.uvs1.is_empty());
        }
        // one short stream alone goes; the others stay
        let mut m = full.clone();
        m.uvs.truncate(3);
        let (coarse, extras) = simplify(&m, &whole, 0.3);
        assert!(coarse.uvs.is_empty());
        assert_eq!(
            [coarse.normals.len(), extras.tangents.len()],
            [coarse.positions.len(); 2]
        );
    }

    #[test]
    fn a_tiny_cell_keeps_the_mesh_and_a_huge_one_next_to_nothing() {
        let full = sphere(12);
        let (same, _) = simplify(&full, &MeshExtras::new(), 1e-5);
        // (nothing welds: the doubled vertices of the seam and the poles lie at one place in
        // space and apart in the texture, so even the slivers at the poles stay)
        assert_eq!(same.triangle_count(), full.triangle_count());
        // One cell for the whole sphere: a vertex for each of the six ways its normals face is
        // all that is not joined, an octahedron
        let (least, _) = simplify(&full, &MeshExtras::new(), 100.0);
        assert_eq!((least.positions.len(), least.triangle_count()), (6, 8));
        // and without normals nothing at all
        let bare = MeshData {
            positions: full.positions.clone(),
            indices: full.indices.clone(),
            ..MeshData::default()
        };
        let (none, _) = simplify(&bare, &MeshExtras::new(), 100.0);
        assert_eq!((none.positions.len(), none.triangle_count()), (1, 0));
    }

    #[test]
    fn simplify_to_meets_its_ratio() {
        let full = sphere(64);
        for ratio in [0.5, 0.25, 0.06] {
            let (coarse, _) = simplify_to(&full, &MeshExtras::new(), ratio);
            let (got, most) = (coarse.triangle_count(), (full.triangle_count() as f32 * ratio) as usize);
            assert!(got <= most && got * 3 > most, "ratio {ratio}: {got} of at most {most}");
        }
        // nothing to do, and nothing to work with
        assert_eq!(simplify_to(&full, &MeshExtras::new(), 1.0).0.indices, full.indices);
        assert_eq!(
            simplify_to(&MeshData::default(), &MeshExtras::new(), 0.1)
                .0
                .triangle_count(),
            0
        );
        // a single triangle cannot get smaller: it stays
        let one = MeshData {
            positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            indices: vec![0, 1, 2],
            ..MeshData::default()
        };
        assert_eq!(simplify_to(&one, &MeshExtras::new(), 0.1).0.triangle_count(), 1);
    }
}
