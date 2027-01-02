//! Offline extended position-based dynamics. One particle per welded position,
//! one distance constraint per edge and one across each interior hinge.
use crate::{position_ids, recalculate_smooth_normals, validate_geometry};
use glam::Vec3;
use space3d_core::MeshData;
use std::collections::BTreeMap;

/// Cloth parameters in metres, seconds and kilograms.
#[derive(Clone, Copy, Debug)]
pub struct ClothConfig {
    /// Surface density in kg/m².
    pub density: f32,
    /// Stretch compliance in m/N. Zero makes an inextensible constraint.
    pub stretch: f32,
    /// Compliance of the opposite-vertex distance across each hinge.
    pub bend: f32,
    /// Velocity decay rate per second.
    pub damping: f32,
    /// Fraction of tangential slip removed at contact (0..=1).
    pub friction: f32,
    /// Clearance between particles and colliders.
    pub thickness: f32,
    /// Uniform acceleration.
    pub gravity: Vec3,
    /// Time subdivisions per step.
    pub substeps: u32,
    /// Gauss-Seidel sweeps per substep.
    pub iterations: u32,
}
impl Default for ClothConfig {
    fn default() -> Self {
        Self {
            density: 0.25,
            stretch: 1e-7,
            bend: 0.005,
            damping: 3.0,
            friction: 0.2,
            thickness: 0.003,
            gravity: Vec3::new(0., -9.81, 0.),
            substeps: 4,
            iterations: 8,
        }
    }
}

/// A moving capsule proxy for one body part. Equal endpoints define a sphere.
/// Each call to [Cloth::step] interpolates the endpoints from start to end.
#[derive(Debug, Clone, Copy)]
pub struct ClothCollider {
    /// Capsule axis at the beginning of the step.
    pub start: [Vec3; 2],
    /// Capsule axis at the end of the step.
    pub end: [Vec3; 2],
    /// Radius in mesh units.
    pub radius: f32,
}
impl ClothCollider {
    fn contact(&self, p: Vec3, old: Vec3, t: f32, prev: f32, cfg: ClothConfig) -> Vec3 {
        let axis = |u| [self.start[0].lerp(self.end[0], u), self.start[1].lerp(self.end[1], u)];
        let [a, b] = axis(t);
        let [a0, b0] = axis(prev);
        let u = ((p - a).dot(b - a) / (b - a).length_squared().max(1e-20)).clamp(0., 1.);
        let center = a.lerp(b, u);
        let radius = self.radius + cfg.thickness;
        let delta = p - center;
        if delta.length_squared() >= radius * radius {
            return p;
        }
        let before = old - a0.lerp(b0, u);
        let n = delta
            .try_normalize()
            .or_else(|| before.try_normalize())
            .unwrap_or(Vec3::Y);
        let slip = delta - before;
        // Project after friction so the correction never pushes a point inside the sphere.
        center + n * radius - (slip - n * slip.dot(n)) * cfg.friction
    }
}

/// Reusable acceleration structure for a translating triangle-mesh collider.
/// Orient faces outwards and start cloth outside the body. Contact is one-sided.
pub struct ClothSurface<'a>(crate::projection::Triangles<'a>);

impl<'a> ClothSurface<'a> {
    /// Build once from a body in the garment's coordinate system.
    pub fn new(mesh: &'a MeshData) -> Result<Self, &'static str> {
        validate_geometry(mesh)?;
        Ok(Self(crate::projection::Triangles::new(mesh)))
    }

    fn contact(&self, old: Vec3, p: Vec3, cfg: ClothConfig) -> Vec3 {
        // Sweep in the body's local space to catch even a thin moving surface.
        let delta = p - old;
        let length = delta.length();
        let Some(dir) = delta.try_normalize() else { return p };
        let mut nearest = f32::INFINITY;
        let mut result = p;
        self.0.hits(old, dir, 0., length + cfg.thickness, |h| {
            let n = h.normal;
            if dir.dot(n) < 0. && h.distance < nearest {
                nearest = h.distance;
                let offset = (h.distance - length) * dir.dot(n) + cfg.thickness;
                let tangent = delta - n * delta.dot(n);
                result = p + n * offset.max(0.) - tangent * cfg.friction;
            }
            true
        });
        result
    }
}

struct Link {
    a: usize,
    b: usize,
    length: f32,
    compliance: f32,
    lambda: f32,
}

/// Stateful CPU drape. Use on a compute worker for large meshes. No renderer or world required.
pub struct Cloth {
    mesh: MeshData,
    config: ClothConfig,
    ids: Vec<u32>,
    points: Vec<Vec3>,
    old: Vec<Vec3>,
    velocity: Vec<Vec3>,
    inv_mass: Vec<f32>,
    links: Vec<Link>,
}
impl Cloth {
    /// Build in rest pose. Coincident UV seams are stitched. Keep separate garments separate.
    pub fn new(mesh: &MeshData, config: ClothConfig) -> Result<Self, &'static str> {
        validate_geometry(mesh)?;
        if !config.gravity.is_finite()
            || !(1..=256).contains(&config.substeps)
            || !(1..=256).contains(&config.iterations)
            || !(0.0..=1.0).contains(&config.friction)
            || config.density <= 0.0
            || [
                config.density,
                config.stretch,
                config.bend,
                config.thickness,
                config.damping,
            ]
            .iter()
            .any(|v| !v.is_finite() || *v < 0.)
        {
            return Err("invalid cloth settings");
        }
        let ids = position_ids(mesh);
        let mut points = Vec::new();
        for (&id, &p) in ids.iter().zip(&mesh.positions) {
            if id as usize == points.len() {
                points.push(Vec3::from(p));
            }
        }
        let mut mass = vec![0.; points.len()];
        let mut edges = BTreeMap::new();
        let mut links = Vec::new();
        let mut link = |a: usize, b: usize, compliance| {
            links.push(Link {
                a,
                b,
                length: points[a].distance(points[b]),
                compliance,
                lambda: 0.,
            })
        };
        for tri in mesh.indices.as_chunks::<3>().0 {
            let [a, b, c] = tri.map(|i| ids[i as usize] as usize);
            let weight = (points[b] - points[a]).cross(points[c] - points[a]).length() * config.density / 6.;
            if weight <= 0. {
                continue;
            }
            for (i, j, k) in [(a, b, c), (b, c, a), (c, a, b)] {
                mass[i] += weight;
                if let Some(other) = edges.insert((i.min(j), i.max(j)), k) {
                    link(other, k, config.bend);
                } else {
                    link(i, j, config.stretch);
                }
            }
        }
        if links.is_empty() {
            return Err("cloth requires nondegenerate faces");
        }
        let inv_mass = mass.into_iter().map(|m| if m > 0. { m.recip() } else { 0. }).collect();
        Ok(Self {
            mesh: mesh.clone(),
            config,
            ids,
            old: points.clone(),
            velocity: vec![Vec3::ZERO; points.len()],
            points,
            inv_mass,
            links,
        })
    }
    /// Pin (or reposition) a mesh vertex and its seam copies in mesh coordinates.
    pub fn pin(&mut self, vertex: u32, at: Vec3) -> Result<(), &'static str> {
        let id = *self.ids.get(vertex as usize).ok_or("pin index out of bounds")? as usize;
        if !at.is_finite() {
            return Err("non-finite pin");
        }
        self.inv_mass[id] = 0.;
        self.points[id] = at;
        self.velocity[id] = Vec3::ZERO;
        Ok(())
    }
    /// Advance by a positive time interval. Use a fixed step and enough subdivisions
    /// that neither a collider nor a particle crosses its radius in a substep.
    pub fn step(&mut self, seconds: f32, body: &[ClothCollider]) -> Result<(), &'static str> {
        self.advance(seconds, body, None)
    }

    /// As [Self::step], also sweeping against a triangle mesh translated between
    /// the two supplied offsets. Capsule proxies can move independently of the surface.
    pub fn step_with_surface(
        &mut self,
        seconds: f32,
        body: &[ClothCollider],
        surface: &ClothSurface<'_>,
        offsets: [Vec3; 2],
    ) -> Result<(), &'static str> {
        if offsets.iter().any(|v| !v.is_finite()) {
            return Err("invalid surface motion");
        }
        self.advance(seconds, body, Some((surface, offsets)))
    }

    fn advance(
        &mut self,
        seconds: f32,
        body: &[ClothCollider],
        surface: Option<(&ClothSurface<'_>, [Vec3; 2])>,
    ) -> Result<(), &'static str> {
        let cfg = self.config;
        let dt = seconds / cfg.substeps as f32;
        if !(1e-7..=1.).contains(&dt)
            || body.iter().any(|c| {
                !c.radius.is_finite() || c.radius <= 0. || c.start.iter().chain(&c.end).any(|p| !p.is_finite())
            })
        {
            return Err("invalid interval or collider");
        }
        let damping = (-cfg.damping * dt).exp();
        for s in 0..cfg.substeps {
            let start = s as f32 / cfg.substeps as f32;
            let end = (s + 1) as f32 / cfg.substeps as f32;
            self.old.copy_from_slice(&self.points);
            for (i, p) in self.points.iter_mut().enumerate() {
                if self.inv_mass[i] > 0. {
                    *p += (self.velocity[i] * damping + cfg.gravity * dt) * dt;
                }
            }
            for link in &mut self.links {
                link.lambda = 0.;
            }
            for _ in 0..cfg.iterations {
                for link in &mut self.links {
                    let (a, b) = (link.a, link.b);
                    let d = self.points[a] - self.points[b];
                    let length = d.length();
                    let w = self.inv_mass[a] + self.inv_mass[b];
                    if length < 1e-10 || w == 0. {
                        continue;
                    }
                    let alpha = link.compliance / (dt * dt);
                    let dl = (link.length - length - alpha * link.lambda) / (w + alpha);
                    link.lambda += dl;
                    let delta = d * (dl / length);
                    self.points[a] += delta * self.inv_mass[a];
                    self.points[b] -= delta * self.inv_mass[b];
                }
                if let Some((surface, [a, b])) = surface {
                    let from = a.lerp(b, start);
                    let to = a.lerp(b, end);
                    for (i, p) in self.points.iter_mut().enumerate() {
                        if self.inv_mass[i] > 0. {
                            *p = to + surface.contact(self.old[i] - from, *p - to, cfg);
                        }
                    }
                }
                for c in body {
                    for (i, p) in self.points.iter_mut().enumerate() {
                        if self.inv_mass[i] > 0. {
                            *p = c.contact(*p, self.old[i], end, start, cfg);
                        }
                    }
                }
            }
            for (i, p) in self.points.iter().enumerate() {
                self.velocity[i] = (*p - self.old[i]) / dt;
                if !self.velocity[i].is_finite() {
                    return Err("non-finite simulation state");
                }
            }
        }
        Ok(())
    }
    /// Snapshot the original topology, UVs and vertex colours with new positions and normals.
    pub fn bake(&self) -> MeshData {
        let mut m = self.mesh.clone();
        for (p, &id) in m.positions.iter_mut().zip(&self.ids) {
            *p = self.points[id as usize].into();
        }
        recalculate_smooth_normals(&mut m);
        m
    }
}
