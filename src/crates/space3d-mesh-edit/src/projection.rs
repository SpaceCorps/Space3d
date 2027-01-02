//! Shared triangle rasterization and ray queries for offline asset tools.
use glam::{Vec2, Vec3};
use space3d_core::MeshData;

pub(crate) fn raster(uv: [Vec2; 3], size: u32, mut pixel: impl FnMut(u32, u32, Vec3)) {
    let [a, b, c] = uv.map(|v| v * size as f32);
    let lo = a.min(b).min(c).floor().max(Vec2::ZERO).as_uvec2();
    let hi = a.max(b).max(c).ceil().min(Vec2::splat(size as f32)).as_uvec2();
    let det = (b - a).perp_dot(c - a);
    if det.abs() < 1e-10 || !det.is_finite() {
        return;
    }
    for y in lo.y..hi.y {
        for x in lo.x..hi.x {
            let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - a;
            let u = p.perp_dot(c - a) / det;
            let v = (b - a).perp_dot(p) / det;
            let weights = Vec3::new(1. - u - v, u, v);
            if weights.min_element() >= -1e-6 {
                pixel(x, y, weights);
            }
        }
    }
}

pub(crate) fn interp(data: &[[f32; 3]], ids: [usize; 3], w: Vec3) -> Vec3 {
    let [a, b, c] = ids.map(|i| Vec3::from(data[i]));
    a * w.x + b * w.y + c * w.z
}

pub(crate) struct Hit {
    pub distance: f32,
    pub ids: [usize; 3],
    pub weights: Vec3,
    pub normal: Vec3,
}

struct Node {
    lo: Vec3,
    hi: Vec3,
    range: std::ops::Range<usize>,
    // Flattened depth-first tree: skip the entire subtree on a box miss.
    skip: usize,
}
pub(crate) struct Triangles<'a> {
    mesh: &'a MeshData,
    faces: Vec<[usize; 3]>,
    nodes: Vec<Node>,
}
impl<'a> Triangles<'a> {
    pub fn new(mesh: &'a MeshData) -> Self {
        let mut tree = Self {
            mesh,
            faces: mesh
                .indices
                .as_chunks::<3>()
                .0
                .iter()
                .map(|t| t.map(|i| i as usize))
                .collect(),
            nodes: Vec::new(),
        };
        tree.split(0, tree.faces.len());
        tree
    }
    fn split(&mut self, start: usize, end: usize) {
        let positions = &self.mesh.positions;
        let mut lo = Vec3::splat(f32::MAX);
        let mut hi = -lo;
        for &idx in self.faces[start..end].iter().flatten() {
            let p = Vec3::from(positions[idx]);
            lo = lo.min(p);
            hi = hi.max(p);
        }
        let node = self.nodes.len();
        self.nodes.push(Node {
            lo,
            hi,
            range: start..end,
            skip: 0,
        });
        if end - start > 8 {
            let axis = (hi - lo).max_position();
            let center = |ids: &[usize; 3]| ids.iter().map(|&i| positions[i][axis]).sum::<f32>();
            let mid = (end + start) / 2;
            self.faces[start..end].select_nth_unstable_by(mid - start, |a, b| center(a).total_cmp(&center(b)));
            self.nodes[node].range = 0..0;
            self.split(start, mid);
            self.split(mid, end);
        }
        self.nodes[node].skip = self.nodes.len();
    }
    /// Signed distance along the ray. Callback returns false to stop traversal.
    pub fn hits(&self, origin: Vec3, dir: Vec3, min: f32, max: f32, mut visit: impl FnMut(Hit) -> bool) {
        // A ray on the boundary of a parallel slab is inside for its entire length.
        let parallel = dir.cmpeq(Vec3::ZERO);
        let inv = Vec3::select(parallel, Vec3::ONE, dir).recip();
        let mut i = 0;
        while i < self.nodes.len() {
            let node = &self.nodes[i];
            let t0 = (node.lo - origin) * inv;
            let t1 = (node.hi - origin) * inv;
            let near = Vec3::select(parallel, Vec3::splat(min), t0.min(t1));
            let far = Vec3::select(parallel, Vec3::splat(max), t0.max(t1));
            if (parallel & (origin.cmplt(node.lo) | origin.cmpgt(node.hi))).any()
                || near.max_element().max(min) > far.min_element().min(max)
            {
                i = node.skip;
                continue;
            }
            i += 1;
            for &ids in &self.faces[node.range.clone()] {
                let [a, b, c] = ids.map(|j| Vec3::from(self.mesh.positions[j]));
                let e = b - a;
                let f = c - a;
                let p = dir.cross(f);
                let det = e.dot(p);
                if det.abs() < 1e-20 {
                    continue;
                }
                let s = origin - a;
                let u = s.dot(p) / det;
                if !(-1e-6..=1.000001).contains(&u) {
                    continue;
                }
                let q = s.cross(e);
                let v = dir.dot(q) / det;
                let distance = f.dot(q) / det;
                if v >= -1e-6
                    && u + v <= 1.000001
                    && (min..=max).contains(&distance)
                    && !visit(Hit {
                        distance,
                        ids,
                        weights: Vec3::new(1. - u - v, u, v),
                        normal: e.cross(f).normalize_or_zero(),
                    })
                {
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parallel_rays_include_both_edges_of_a_slab() {
        let mesh = MeshData::plane(2.);
        let tree = Triangles::new(&mesh);
        for x in [-1., 1., 1.01] {
            let mut found = false;
            tree.hits(Vec3::new(x, 1., 0.), -Vec3::Y, 0., 2., |_| {
                found = true;
                false
            });
            assert_eq!(found, x <= 1.);
        }
    }
}
