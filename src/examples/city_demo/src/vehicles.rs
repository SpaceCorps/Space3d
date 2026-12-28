//! Road cars in metres, nose toward +Z. One shared palette material per lighting
//! state. Distant cars stay a single draw. Nearby cars steer and roll four independent wheels.
use crate::mesh::MeshBuilder;
use crate::procgen::{cell::*, cell_uv};
use space3d::prelude::*;
use space3d::render::InstanceTransform;
use std::f32::consts::TAU;

pub struct Model {
    pub far: MeshData,
    /// `far` for cars a few pixels wide.
    pub distant: MeshData,
    pub near: Rolling<MeshData>,
    pub half: f32,
    pub mid: Option<(usize, MeshData)>,
}

/// Hub-local meshes, ordered rear −X, rear +X, front −X, front +X.
#[derive(Clone, Copy)]
pub struct Rolling<T> {
    pub body: T,
    pub wheels: [T; 4],
    pub indicators: [T; 2],
    pub z: [f32; 2],
    pub track_half: f32,
    pub radius: f32,
}

impl Rolling<MeshData> {
    pub fn upload(self, assets: &mut RenderAssets) -> Rolling<MeshHandle> {
        Rolling {
            body: assets.add_mesh(self.body),
            indicators: self.indicators.map(|m| assets.add_mesh(m)),
            wheels: self.wheels.map(|m| assets.add_mesh(m)),
            z: self.z,
            track_half: self.track_half,
            radius: self.radius,
        }
    }
}

impl<T> Rolling<T> {
    pub fn wheel(&self, car: &Transform, index: usize, distance: f32, curvature: f32, height: f32) -> Transform {
        let x = if index.is_multiple_of(2) {
            -self.track_half
        } else {
            self.track_half
        };
        // Ackermann geometry: both steering axes point to the same turn
        // centre on the extended rear axle. Spin about the steered local X.
        let steer = if index >= 2 {
            ((self.z[1] - self.z[0]) * curvature).atan2(1. - x * curvature)
        } else {
            0.
        };
        let hub = Vec3::new(x, self.radius - 0.008 + height, self.z[index / 2]);
        Transform {
            translation: car.translation + car.rotation * hub,
            rotation: car.rotation * Quat::from_rotation_y(steer) * Quat::from_rotation_x(distance / self.radius),
            ..Transform::IDENTITY
        }
    }

    pub fn footprint(&self, car: &Transform) -> InstanceTransform {
        let [rear, front] = self.z;
        let mid = car.rotation * Vec3::Z * ((front + rear) * 0.5);
        // The four dark patches in coachwork::footprint are at (±0.60, ±0.51).
        let scale = Vec3::new(self.track_half / 0.60, 1., (front - rear) * 0.5 / 0.51);
        InstanceTransform::from_trs(car.translation + mid, car.rotation, scale)
    }
}

#[derive(Clone, Copy)]
struct Shape {
    length: f32,
    width: f32,
    sill: f32,
    height: f32,
    rear: f32,
    front: f32,
    rake: f32,
    wheel: f32,
    tint: Vec4,
}

pub fn fleet(shells: &[Option<crate::coachwork::Shell>; 4]) -> Vec<Model> {
    // Half-length and half-width, shoulder and roof heights, front and
    // rear extents of the glasshouse, backlight rake, tyre radius.
    let coupe = (2.29, 0.93, 0.88, 1.34, -1.69, 1.00, 0.91, 0.338);
    let sedan = (2.38, 0.915, 0.94, 1.46, -1.76, 1.17, 0.78, 0.335);
    let estate = (2.40, 0.94, 1.00, 1.55, -2.16, 1.12, 0.41, 0.35);
    let hatch = (2.03, 0.886, 0.95, 1.48, -1.85, 1.01, 0.32, 0.319);
    let suv = (2.33, 0.965, 1.09, 1.72, -2.07, 1.17, 0.38, 0.394);
    let slate = [0.105, 0.141, 0.185];
    let ivory = [0.83, 0.83, 0.78];
    let silver = [0.41, 0.43, 0.46];
    let black = [0.018, 0.023, 0.032];
    [
        (sedan, silver),
        (hatch, [0.037, 0.15, 0.14]),
        (coupe, [0.42, 0.024, 0.02]),
        (estate, slate),
        (suv, ivory),
        (sedan, black),
        (hatch, ivory),
        (suv, black),
        (sedan, [0.93, 0.47, 0.022]),
        (coupe, [0.024, 0.085, 0.31]),
        (estate, silver),
        (suv, [0.17, 0.099, 0.054]),
        (sedan, ivory),
        (hatch, slate),
    ]
    .into_iter()
    .enumerate()
    .map(
        |(index, ((length, width, sill, height, rear, front, rake, wheel), rgb))| {
            let car = Shape {
                length,
                width,
                sill,
                height,
                rear,
                front,
                rake,
                wheel,
                tint: Vec3::from_array(rgb).extend(1.0),
            };
            let body = [0, 1, 2, 1, 3, 0, 1, 3, 0, 2, 1, 3, 0, 1][index];
            let size = Vec3::new(width + 0.065, height, length);
            if let Some(shell) = &shells[body] {
                let (near, [mid, far]) = shell.painted(body, size, Vec3::from_array(rgb));
                return Model {
                    near,
                    mid: Some((body, mid)),
                    distant: crate::lod::distant_car(&far),
                    far,
                    half: length,
                };
            }
            Model {
                mid: None,
                distant: crate::lod::distant_car(&car.build(false)),
                far: car.build(false),
                near: {
                    let [left, right] = [-1., 1.].map(|side| {
                        let mut b = MeshBuilder::new();
                        b.xform = Mat4::from_translation(Vec3::X * (-side * (width - 0.109)));
                        car.tyre(&mut b, side, -wheel, 0., true);
                        b.finish()
                    });
                    Rolling {
                        body: car.build(true),
                        wheels: [left.clone(), right.clone(), left, right],
                        indicators: [-1., 1.].map(|side| car.indicator(side)),
                        z: [-length * 0.603, length * 0.603],
                        track_half: width - 0.109,
                        radius: wheel,
                    }
                },
                half: length,
            }
        },
    )
    .collect()
}

// Join two rings of a parametric surface. Use the supplied shading normals
// to set winding on both the left and the mirrored right side.
fn panel(b: &mut MeshBuilder, points: [Vec3; 4], normals: [Vec3; 4], cell: u32, tint: Vec4) {
    let base = b.m.positions.len() as u32;
    for (p, n) in points.into_iter().zip(normals) {
        b.push_vertex(p, n, cell_uv(cell), tint);
    }
    let [a, c, d, e] = points;
    let flip = (d - a).cross(e - c).dot(normals.iter().sum()) < 0.0;
    for i in if flip { [0, 2, 1, 0, 3, 2] } else { [0, 1, 2, 0, 2, 3] } {
        b.m.indices.push(base + i);
    }
}

fn flat(b: &mut MeshBuilder, p: [Vec3; 4], normal: Vec3, cell: u32, tint: Vec4) {
    panel(b, p, [normal; 4], cell, tint);
}

fn block(b: &mut MeshBuilder, center: Vec3, size: Vec3, cell: u32, tint: Vec4) {
    b.box_cell(center - size * 0.5, center + size * 0.5, cell, tint);
}

impl Shape {
    fn span(self, z: f32) -> f32 {
        let end = ((z.abs() - self.length + 0.38) / 0.38).max(0.0);
        self.width - 0.18 * end * end - 0.023 * (1.0 - (z / 1.35).powi(2)).max(0.0)
    }
    fn shoulder(self, z: f32) -> f32 {
        self.sill - 0.024 * z - 0.117 * ((z - self.front) / (self.length - self.front)).max(0.0).powi(2)
    }
    fn build(self, detail: bool) -> MeshData {
        let mut b = MeshBuilder::new();
        let l = self.length;
        let r = self.wheel;
        let axle = l * 0.603;
        let mut stations = vec![-l, -l + 0.10, -l + 0.26];
        let count = if detail { 14 } else { 6 };
        for center in [-axle, axle] {
            let arch = r + 0.042;
            stations.push(center - arch - 0.012);
            for k in 0..=count {
                stations.push(center - arch * (k as f32 * TAU * 0.5 / count as f32).cos());
            }
            stations.push(center + arch + 0.012);
        }
        stations.extend([l - 0.26, l - 0.10, l, 0.0, self.rear, self.front]);
        stations.sort_by(f32::total_cmp);
        stations.dedup_by(|a, b| (*a - *b).abs() < 0.001);
        for side in [-1.0, 1.0] {
            let out = Vec3::X * side;
            // Shoulder, light-catching crease, recessed door skin and the
            // rolled lip around a true semicircular wheel opening.
            let section = |z: f32| {
                let x = self.span(z);
                let h = self.shoulder(z);
                let d = (z.abs() - axle).abs();
                let arch = r + 0.042;
                let bottom = if d <= arch + 0.001 {
                    r + (arch * arch - d * d).max(0.0).sqrt()
                } else {
                    0.148
                };
                let rim = if bottom > 0.2 { 0.016 } else { -0.025 };
                let p = |w: f32, y: f32| Vec3::new(side * w, y, z);
                [
                    p(x + rim - 0.075, bottom),
                    p(x + rim, bottom),
                    p(x + rim, bottom + 0.027),
                    p(x - 0.016, bottom * 0.4 + h * 0.60),
                    p(x, h - 0.094),
                    p(x - 0.023, h - 0.042),
                    p(x - 0.105, h),
                ]
            };
            for pair in stations.windows(2) {
                let (u, v) = (pair[0], pair[1]);
                let (a, c) = (section(u), section(v));
                let side_normal =
                    |z: f32| (out + Vec3::Z * ((self.span(z - 0.01) - self.span(z + 0.01)) * 50.0)).normalize();
                let (na, nc) = (side_normal(u), side_normal(v));
                let rise = [-0.6, -0.36, 0.0, 0.06, 0.16, 0.78, 2.2];
                let contour: &[usize] = if detail { &[0, 1, 2, 3, 4, 5, 6] } else { &[1, 4, 6] };
                for segment in contour.windows(2) {
                    let (i, j) = (segment[0], segment[1]);
                    let n = |normal: Vec3, k: usize| (normal + Vec3::Y * rise[k]).normalize();
                    let mat = if i == 0 { RUBBER } else { CAR_PAINT };
                    panel(
                        &mut b,
                        [a[i], c[i], c[j], a[j]],
                        [n(na, i), n(nc, i), n(nc, j), n(na, j)],
                        mat,
                        if i == 0 { Vec4::ONE } else { self.tint },
                    );
                }
                let crown = |p: Vec3| Vec3::new(0.0, p.y + 0.037, p.z);
                let up = |z: f32| Vec3::new(0.0, 1.0, 0.024 + 0.2 * (z - self.front).max(0.0)).normalize();
                panel(
                    &mut b,
                    [a[6], c[6], crown(c[6]), crown(a[6])],
                    [up(u) + out * 0.16, up(v) + out * 0.16, up(v), up(u)],
                    CAR_PAINT,
                    self.tint,
                );
            }
            if !detail {
                for z in [-axle, axle] {
                    self.tyre(&mut b, side, 0., z, false);
                }
            }
            if detail {
                for z in [-1.00, 0.25] {
                    block(
                        &mut b,
                        Vec3::new(side * self.span(z), self.shoulder(z) - 0.141, z),
                        Vec3::new(0.033, 0.028, 0.18),
                        STEEL,
                        Vec4::ONE,
                    );
                }
                let mirror = Vec3::new(side * (self.width + 0.045), self.sill + 0.076, self.front - 0.255);
                block(
                    &mut b,
                    mirror - out * 0.103,
                    Vec3::new(0.18, 0.045, 0.064),
                    RUBBER,
                    Vec4::ONE,
                );
                block(&mut b, mirror, Vec3::new(0.159, 0.095, 0.119), CAR_PAINT, self.tint);
                block(
                    &mut b,
                    mirror - Vec3::Z * 0.061,
                    Vec3::new(0.146, 0.079, 0.012),
                    GLASS,
                    Vec4::ONE,
                );
                block(
                    &mut b,
                    Vec3::new(side * (self.width - 0.045), 0.15, 0.0),
                    Vec3::new(0.05, 0.056, 2.0 * (axle - r - 0.055)),
                    RUBBER,
                    Vec4::ONE,
                );
            }
        }
        block(
            &mut b,
            Vec3::new(0.0, 0.36, 0.0),
            Vec3::new(2.0 * (self.width - 0.25), 0.42, 2.0 * l - 0.12),
            RUBBER,
            Vec4::ONE,
        );
        self.cabin(&mut b, detail);
        self.ends(&mut b, detail);
        b.finish()
    }

    fn cabin(self, b: &mut MeshBuilder, detail: bool) {
        // Tumblehome and rake vary per body style. The side glass, chrome belt,
        // pillars, windscreen and roof share their boundary curves.
        let (back, front) = (self.rear + self.rake, self.front - 0.78);
        let edge = |side: f32, t: f32, k: f32| {
            let a = self.rear + (self.front - self.rear) * t;
            let z = a + (back + (front - back) * t - a) * k;
            let x = (self.span(a) - 0.098) * (1.0 - 0.184 * k * k);
            let low = self.shoulder(a) - 0.022;
            let high = self.height - 0.062 - 0.068 * (2.0 * t - 1.0).powi(2);
            Vec3::new(side * x, low + (high - low) * k, z)
        };
        let cols = [0.0, 0.062, 0.491, 0.529, 0.955, 1.0];
        let rows = [0.0, 0.091, 0.123, 0.919, 1.0];
        let roof = |s: f32, t: f32, k: f32| {
            let e = edge(1.0, t, k);
            let bow = 1.0 - s * s;
            Vec3::new(s * e.x, e.y + bow * 0.069, e.z + bow * 0.038 * (2.0 * t - 1.0))
        };
        for side in [-1.0, 1.0] {
            for (i, p) in cols.windows(2).enumerate() {
                let (u, v) = (p[0], p[1]);
                for (j, h) in rows.windows(2).enumerate() {
                    let (lo, hi) = (h[0], h[1]);
                    let mat = match (i, j) {
                        (_, 1) => STEEL,
                        (1 | 3, 2) => GLASS,
                        (2, 2) => RUBBER,
                        _ => CAR_PAINT,
                    };
                    let n = |k: f32| Vec3::new(side, 0.10 + 0.52 * k, 0.0).normalize();
                    panel(
                        b,
                        [
                            edge(side, u, lo),
                            edge(side, v, lo),
                            edge(side, v, hi),
                            edge(side, u, hi),
                        ],
                        [n(lo), n(lo), n(hi), n(hi)],
                        mat,
                        if mat == CAR_PAINT { self.tint } else { Vec4::ONE },
                    );
                }
                let up = |s: f32, t: f32| Vec3::new(0.23 * s, 1.0, (t - 0.5) * 0.37).normalize();
                panel(
                    b,
                    [roof(side, u, 1.), roof(side, v, 1.), roof(0., v, 1.), roof(0., u, 1.)],
                    [up(side, u), up(side, v), up(0., v), up(0., u)],
                    CAR_PAINT,
                    self.tint,
                );
            }
        }
        let steps = if detail { 8 } else { 4 };
        for end in [-1., 1.] {
            let t = if end > 0.0 { 1.0 } else { 0.0 };
            let dy = self.height - self.sill - 0.10;
            let slope = if end > 0.0 { 0.78 } else { self.rake };
            for i in 0..steps {
                let u = 2.0 * i as f32 / steps as f32 - 1.0;
                let v = u + 2.0 / steps as f32;
                for h in rows.windows(2) {
                    let (a, c) = (h[0], h[1]);
                    let n = |s: f32| Vec3::new(0.16 * s, slope, dy * end).normalize();
                    let mat = if a > 0.1 && a < 0.9 { GLASS } else { RUBBER };
                    panel(
                        b,
                        [roof(u, t, a), roof(v, t, a), roof(v, t, c), roof(u, t, c)],
                        [n(u), n(v), n(v), n(u)],
                        mat,
                        Vec4::ONE,
                    );
                }
            }
        }
    }

    fn tyre(self, b: &mut MeshBuilder, side: f32, y_offset: f32, z: f32, detail: bool) {
        let n = if detail { 28 } else { 12 };
        let r = self.wheel;
        let x = side * (self.width - 0.224);
        let p = Vec3::new(x, r + y_offset, z);
        let out = Vec3::X * side;
        b.cylinder(p, out, r, 0.23, n, RUBBER, Vec4::ONE);
        let hub = p + out * 0.231;
        b.cylinder(hub, out, r * 0.715, 0.012, n, STEEL, Vec4::ONE);
        if !detail {
            return;
        }
        b.cylinder(hub + out * 0.013, out, r * 0.625, 0.006, n, RUBBER, Vec4::ONE);
        let spoke = |a: f32| Vec3::new(0.0, a.cos(), a.sin()) * r;
        for i in 0..10 {
            let a = TAU * i as f32 / 10.;
            let c = hub + out * 0.021;
            flat(
                b,
                [
                    c + spoke(a - 0.16) * 0.12,
                    c + spoke(a + 0.16) * 0.12,
                    c + spoke(a + 0.155) * 0.667,
                    c + spoke(a + 0.033) * 0.667,
                ],
                out,
                STEEL,
                Vec4::new(1.7, 1.7, 1.7, 1.0),
            );
        }
        b.cylinder(hub + out * 0.021, out, r * 0.18, 0.008, 12, STEEL, Vec4::ONE);
    }

    fn indicator(self, side: f32) -> MeshData {
        let mut b = MeshBuilder::new();
        for end in [-1., 1.] {
            let z = end * self.length;
            let x = self.span(z) - 0.073;
            block(
                &mut b,
                Vec3::new(side * x, self.shoulder(z) - 0.165, z + end * 0.018),
                Vec3::new(0.144, 0.06, 0.012),
                AMBER,
                Vec4::ONE,
            );
        }
        b.finish()
    }

    fn ends(self, b: &mut MeshBuilder, detail: bool) {
        for end in [-1., 1.] {
            let z = end * self.length;
            let h = self.shoulder(z);
            let w = self.span(z);
            let normal = Vec3::Z * end;
            let pos = |x: f32, y: f32, d: f32| Vec3::new(x, y, z + d * end);
            let rows = [
                (0.13, w - 0.036),
                (0.235, w),
                (h - 0.17, w),
                (h - 0.094, w),
                (h - 0.042, w - 0.023),
                (h, w - 0.105),
            ];
            for side in [-1.0, 1.0] {
                for (i, p) in rows.windows(2).enumerate() {
                    let [(a, u), (c, v)] = [p[0], p[1]];
                    let rise = if i == 4 { 0.037 } else { 0.0 };
                    let n = normal + Vec3::Y * if i == 4 { 0.82 } else { 0.0 };
                    flat(
                        b,
                        [
                            pos(0., a, 0.),
                            pos(side * u, a, 0.),
                            pos(side * v, c, 0.),
                            pos(0., c + rise, 0.),
                        ],
                        n,
                        if i == 0 { RUBBER } else { CAR_PAINT },
                        if i == 0 { Vec4::ONE } else { self.tint },
                    );
                }
                let y = h - 0.15;
                let point = |u: f32, v: f32, d: f32| pos(side * u, y + v, d);
                let lamp = if end > 0.0 { HEADLIGHT } else { RED };
                flat(
                    b,
                    [
                        point(0.302, -0.082, 0.004),
                        point(w, -0.034, 0.004),
                        point(w, 0.065, 0.004),
                        point(0.339, 0.043, 0.004),
                    ],
                    normal,
                    GLASS,
                    Vec4::ONE,
                );
                flat(
                    b,
                    [
                        point(0.352, 0.005, 0.008),
                        point(w - 0.012, 0.014, 0.008),
                        point(w - 0.012, 0.049, 0.008),
                        point(0.352, 0.037, 0.008),
                    ],
                    normal,
                    lamp,
                    Vec4::ONE,
                );
                if detail {
                    block(
                        b,
                        point(0.548, -0.021, 0.011),
                        Vec3::new(0.152, 0.042, 0.013),
                        lamp,
                        Vec4::ONE,
                    );
                    block(
                        b,
                        point(0.68, -0.015, 0.012),
                        Vec3::new(0.05, 0.031, 0.012),
                        GLASS,
                        Vec4::ONE,
                    );
                    block(
                        b,
                        pos(side * 0.57, 0.298, 0.006),
                        Vec3::new(0.214, 0.072, 0.012),
                        RUBBER,
                        Vec4::ONE,
                    );
                }
            }
            if detail {
                // Dark lower valance, reflectors and the bumper shut line.
                block(
                    b,
                    pos(0., 0.195, 0.009),
                    Vec3::new(2. * w - 0.071, 0.067, 0.024),
                    RUBBER,
                    Vec4::ONE,
                );
                block(
                    b,
                    pos(0., h - 0.092, 0.003),
                    Vec3::new(2. * w - 0.04, 0.009, 0.006),
                    RUBBER,
                    Vec4::ONE,
                );
                for side in [-1., 1.] {
                    if end < 0.0 {
                        block(
                            b,
                            pos(side * 0.556, 0.377, 0.01),
                            Vec3::new(0.181, 0.019, 0.018),
                            RED,
                            Vec4::ONE,
                        );
                    }
                }
            }
            if end > 0.0 {
                flat(
                    b,
                    [
                        pos(-0.45, 0.258, 0.004),
                        pos(0.45, 0.258, 0.004),
                        pos(0.301, h - 0.113, 0.004),
                        pos(-0.301, h - 0.113, 0.004),
                    ],
                    normal,
                    RUBBER,
                    Vec4::ONE,
                );
                if detail {
                    for i in 0..5 {
                        block(
                            b,
                            pos(0., 0.292 + i as f32 * 0.049, 0.011),
                            Vec3::new(0.77 - i as f32 * 0.047, 0.008, 0.012),
                            STEEL,
                            Vec4::ONE,
                        );
                    }
                }
            }
            let y = if end > 0.0 { 0.428 } else { h - 0.292 };
            block(
                b,
                pos(0., y, 0.024),
                Vec3::new(0.47, 0.115, 0.014),
                PAINT_WHITE,
                Vec4::ONE,
            );
            if detail {
                for i in [-4, -3, -2, 0, 1, 2, 3] {
                    block(
                        b,
                        pos(i as f32 * 0.048, y, 0.033),
                        Vec3::new(0.023, 0.054, 0.006),
                        RUBBER,
                        Vec4::ONE,
                    );
                }
                block(
                    b,
                    pos(0., h - 0.13, 0.016),
                    Vec3::new(0.086, 0.031, 0.022),
                    STEEL,
                    Vec4::ONE,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheels_touch_the_ground_at_every_phase() {
        for car in fleet(&crate::coachwork::shells())
            .into_iter()
            .chain(fleet(&[None, None, None, None]))
        {
            let check = |model: &Rolling<MeshData>| {
                let basis = Transform::IDENTITY.with_rotation(Quat::from_rotation_y(1.1));
                for (i, pair) in model.wheels.iter().enumerate() {
                    let hub = model.wheel(&basis, i, 0., -0.16, 0.);
                    let quarter = model.wheel(&basis, i, model.radius * TAU / 4., -0.16, 0.);
                    let forward = hub.rotation * Vec3::Z;
                    assert_eq!(hub.translation, quarter.translation);
                    assert!((quarter.rotation * Vec3::Y - forward).length() < 1e-5);
                    let vertices: Vec<_> = pair.positions.iter().map(|&v| Vec3::from(v)).collect();
                    for phase in 0..96 {
                        let pose = model.wheel(&basis, i, phase as f32 * TAU * model.radius / 96., -0.16, 0.);
                        let y = vertices
                            .iter()
                            .map(|&v| (pose.rotation * v).y + pose.translation.y)
                            .fold(f32::INFINITY, f32::min);
                        assert!(
                            (-0.009..=0.001).contains(&y),
                            "half {}, z {}, wheel {i}, phase {phase}, bottom {y}",
                            car.half,
                            model.z[i / 2]
                        );
                    }
                }
            };
            check(&car.near);
        }
    }

    #[test]
    fn only_front_hubs_steer_and_share_a_turn_centre() {
        let car = fleet(&[None, None, None, None]).remove(0).near;
        for i in 0..4 {
            let t = car.wheel(&Transform::IDENTITY, i, 0., -0.16, 0.);
            let f = t.rotation * Vec3::Z;
            if i < 2 {
                assert_eq!(f, Vec3::Z);
            } else {
                let radius = t.translation.x + (car.z[1] - car.z[0]) * f.z / f.x;
                assert!((radius + 6.25).abs() < 0.001);
            }
        }
    }

    #[test]
    fn fleet_budget_and_bounds() {
        for model in super::fleet(&[None, None, None, None]) {
            let far = model.far;
            let near = model.near.body;
            let axles: usize = model.near.wheels.iter().map(|m| m.triangle_count()).sum();
            assert!(far.indices.len() < near.indices.len());
            assert!(far.indices.len() / 3 < 1200 && near.triangle_count() + axles < 4000);
            for mesh in [far, near] {
                assert!(mesh.indices.iter().all(|&i| (i as usize) < mesh.positions.len()));
                assert!(
                    mesh.positions
                        .iter()
                        .all(|p| p[2].abs() <= model.half + 0.04 && p[1] >= -0.001)
                );
                assert!(
                    mesh.normals
                        .iter()
                        .all(|n| super::Vec3::from_array(*n).length_squared() > 0.99)
                );
            }
        }
    }
}
