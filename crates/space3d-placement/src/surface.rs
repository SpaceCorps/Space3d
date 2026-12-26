//! What a ray meets, and putting things there.

use space3d_core::MeshData;
use space3d_core::glam::Vec3;

/// The nearest triangle of `mesh` that a ray meets, from either side: how far along `dir` (in
/// lengths of `dir`), and the triangle's normal, turned to where the ray comes from. Triangles of
/// points that do not exist are passed over.
pub fn ray_mesh(mesh: &MeshData, origin: Vec3, dir: Vec3) -> Option<(f32, Vec3)> {
    let mut nearest: Option<(f32, Vec3)> = None;
    for corners in mesh.indices.as_chunks::<3>().0 {
        let point = |i: usize| mesh.positions.get(corners[i] as usize).copied().map(Vec3::from);
        let (Some(a), Some(b), Some(c)) = (point(0), point(1), point(2)) else {
            continue;
        };
        if let Some(along) = ray_triangle(origin, dir, a, b, c)
            && nearest.is_none_or(|(best, _)| along < best)
        {
            nearest = Some((along, (b - a).cross(c - a)));
        }
    }
    let (along, normal) = nearest?;
    let normal = normal.try_normalize()?;
    Some((along, if normal.dot(dir) > 0.0 { -normal } else { normal }))
}

/// Möller and Trumbore's test.
fn ray_triangle(origin: Vec3, dir: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    let (ab, ac) = (b - a, c - a);
    // The triangles at the poles of a ball have next to no area, and the sums below would find
    // them anywhere.
    let longest = ab.length_squared().max(ac.length_squared());
    if ab.cross(ac).length() <= longest * 1e-6 {
        return None;
    }
    let p = dir.cross(ac);
    let det = ab.dot(p);
    if det == 0.0 || !det.is_finite() {
        return None;
    }
    // A little over the edges, so that no ray slips through between two triangles.
    let over = 1e-5;
    let from = origin - a;
    let u = from.dot(p) / det;
    let q = from.cross(ab);
    let v = dir.dot(q) / det;
    let along = ac.dot(q) / det;
    let inside = u >= -over && v >= -over && u + v <= 1.0 + over;
    if !inside || along < 0.0 || !along.is_finite() {
        return None;
    }
    // Seen along its edge, or from very far away, the same: is that point at the triangle at all?
    let point = origin + dir * along;
    let room = Vec3::splat((from.abs().max_element() + a.abs().max_element()) * 1e-3);
    let near = point.cmpge(a.min(b).min(c) - room).all() && point.cmple(a.max(b).max(c) + room).all();
    near.then_some(along)
}

/// Where a ray meets the ground (`y = 0`), from above or below, at most `most` away. `dir` has a
/// length of 1.
pub fn ray_ground(origin: Vec3, dir: Vec3, most: f32) -> Option<Vec3> {
    let along = -origin.y / dir.y;
    (along.is_finite() && along >= 0.0 && along <= most).then(|| {
        let mut point = origin + dir * along;
        point.y = 0.0;
        point
    })
}

/// The middle of a box with the half extents `half` that lies on a surface at `point`, on the side
/// that `normal` (of length 1) points to.
pub fn resting_on(point: Vec3, normal: Vec3, half: Vec3) -> Vec3 {
    point + normal * normal.abs().dot(half)
}
