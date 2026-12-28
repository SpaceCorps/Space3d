//! Lines in the world for what can be selected but not seen: where a light shines, how far it reaches,
//! and what a camera sees. A line is a pair of points; whoever draws them says how.
#![warn(missing_docs)]

use space3d_core::glam::{Mat4, Vec3, Vec4Swizzles};
use space3d_render::Projection;
use std::f32::consts::TAU;

/// A line in the world.
pub type Line = [Vec3; 2];

/// Lines in a circle.
const STEPS: usize = 48;
/// Rays of a light.
const RAYS: usize = 8;

/// Where a light at `place` shines, which is along its -Z: a disc of the radius `size` and rays from it.
pub fn light_direction(place: Mat4, size: f32) -> Vec<Line> {
    let (_, rotation, at) = place.to_scale_rotation_translation();
    let point = |x: f32, y: f32, z: f32| at + rotation * (Vec3::new(x, y, z) * size);
    let mut lines = ring(at, rotation * Vec3::X * size, rotation * Vec3::Y * size);
    for i in 0..RAYS {
        let (y, x) = (TAU * i as f32 / RAYS as f32).sin_cos();
        lines.push([point(x, y, 0.0), point(x, y, -4.0)]);
    }
    // An arrow in the middle.
    let tip = point(0.0, 0.0, -5.5);
    lines.push([at, tip]);
    for (x, y) in [(0.35, 0.0), (-0.35, 0.0), (0.0, 0.35), (0.0, -0.35)] {
        lines.push([tip, point(x, y, -4.7)]);
    }
    keep(lines)
}

/// How far a light at `at` reaches: circles around the three axes.
pub fn light_range(at: Vec3, range: f32) -> Vec<Line> {
    let [x, y, z] = Vec3::AXES.map(|axis| axis * range);
    let circles = [ring(at, x, y), ring(at, y, z), ring(at, z, x)];
    keep(circles.into_iter().flatten().collect())
}

/// What a camera at `place` sees, at most `reach` far, on a screen `aspect` times as wide as high.
pub fn camera_view(place: Mat4, projection: Projection, aspect: f32, reach: f32) -> Vec<Line> {
    let mut projection = projection;
    let (Projection::Perspective { near, far, .. }
    | Projection::Orthographic { near, far, .. }
    | Projection::Asymmetric { near, far, .. }) = &mut projection;
    *far = far.min(reach).max(*near * 1.5);
    // (Its size does not change what it sees.)
    let (_, rotation, at) = place.to_scale_rotation_translation();
    let back = Mat4::from_rotation_translation(rotation, at) * projection.matrix(aspect).inverse();
    let corner = |x: f32, y: f32, depth: f32| {
        let point = back * Vec3::new(x, y, depth).extend(1.0);
        point.xyz() / point.w
    };
    let around = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
    // Projection::matrix uses reversed depth. The up marker belongs on the far face.
    let near = around.map(|(x, y)| corner(x, y, 1.0));
    let far = around.map(|(x, y)| corner(x, y, 0.0));
    let mut lines = Vec::new();
    for i in 0..4 {
        let next = (i + 1) % 4;
        lines.extend([[near[i], near[next]], [far[i], far[next]], [near[i], far[i]]]);
    }
    // Which way is up.
    let (left, right) = (far[3], far[2]);
    let up = (left - far[0]) * 0.12;
    let top = (left + right) * 0.5 + up;
    lines.extend([[left.lerp(right, 0.35), top], [top, left.lerp(right, 0.65)]]);
    keep(lines)
}

fn ring(middle: Vec3, x: Vec3, y: Vec3) -> Vec<Line> {
    let point = |i: usize| {
        let (sin, cos) = (TAU * i as f32 / STEPS as f32).sin_cos();
        middle + x * cos + y * sin
    };
    (0..STEPS).map(|i| [point(i), point(i + 1)]).collect()
}

/// Without lines to or from nowhere.
fn keep(lines: Vec<Line>) -> Vec<Line> {
    let there = |line: &Line| line.iter().all(|point| point.is_finite());
    lines.into_iter().filter(there).collect()
}
