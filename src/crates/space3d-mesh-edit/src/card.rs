//! Orthographic, unlit card rendering without a GPU.
use crate::{has_colors, has_uvs, projection::Triangles, validate_geometry};
use glam::{Vec2, Vec3, Vec4};
use space3d_core::{ImageData, MeshData};

/// Information available when shading a [render_card_with] sample.
pub struct CardSample {
    /// Index of the first vertex of the source triangle.
    pub vertex: usize,
    /// Interpolated linear RGBA, white without vertex colours.
    pub color: Vec4,
    /// Interpolated UV0 or zero when absent.
    pub uv: Vec2,
}

/// Frame the mesh with a small margin. `eye` points from the model to the viewer.
/// The image uses straight sRGB colour and linear alpha, ready to encode to PNG.
pub fn render_card(mesh: &MeshData, size: u32, eye: Vec3) -> Result<ImageData, &'static str> {
    render_card_with(mesh, size, eye, |s| s.color)
}

/// Like [render_card], but with a callback returning straight linear RGBA per sample.
/// Both sides of the mesh are visible. Four subpixel rays give antialiased coverage.
pub fn render_card_with(
    mesh: &MeshData,
    size: u32,
    eye: Vec3,
    shade: impl Fn(CardSample) -> Vec4,
) -> Result<ImageData, &'static str> {
    validate_geometry(mesh)?;
    if !(1..=4096).contains(&size) {
        return Err("card size must be 1..=4096");
    }
    let eye = eye.try_normalize().ok_or("invalid view direction")?;
    let right = if eye.y.abs() > 0.999 {
        Vec3::X.cross(eye).normalize()
    } else {
        Vec3::Y.cross(eye).normalize()
    };
    let up = eye.cross(right);
    let mut lo = Vec3::splat(f32::MAX);
    let mut hi = -lo;
    for &p in &mesh.positions {
        let p = Vec3::from(p);
        let q = Vec3::new(right.dot(p), up.dot(p), eye.dot(p));
        lo = lo.min(q);
        hi = hi.max(q);
    }
    let extent = hi - lo;
    let width = extent.x.max(extent.y) * 1.05;
    if width <= 0. {
        return Err("empty projection");
    }
    let mid = (lo + hi) * 0.5;
    let tree = Triangles::new(mesh);
    let mut image = ImageData::new(size, size);
    let mut hits = Vec::new();
    let srgb = |x: f32| {
        if x <= 0.0031308 {
            12.92 * x
        } else {
            1.055 * x.powf(1. / 2.4) - 0.055
        }
    };
    let byte = |x: f32| (x.clamp(0., 1.) * 255.).round() as u8;
    for y in 0..size {
        for x in 0..size {
            let mut sum = Vec4::ZERO;
            for (dx, dy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                let p = right * (mid.x + ((x as f32 + dx) / size as f32 - 0.5) * width)
                    + up * (mid.y + (0.5 - (y as f32 + dy) / size as f32) * width)
                    + eye * (hi.z + width);
                hits.clear();
                tree.hits(p, -eye, 0., extent.z + width * 2., |h| {
                    hits.push(h);
                    true
                });
                hits.sort_unstable_by(|a, b| a.distance.total_cmp(&b.distance));
                let mut remain = 1.;
                let mut last = -f32::MAX;
                for hit in &hits {
                    if hit.distance - last < width * 1e-6 {
                        continue;
                    }
                    last = hit.distance;
                    let mut sample = CardSample {
                        vertex: hit.ids[0],
                        color: Vec4::ONE,
                        uv: Vec2::ZERO,
                    };
                    if has_colors(mesh) {
                        sample.color = Vec4::ZERO;
                    }
                    for (i, w) in hit.ids.into_iter().zip(hit.weights.to_array()) {
                        if has_colors(mesh) {
                            sample.color += Vec4::from(mesh.colors[i]) * w;
                        }
                        if has_uvs(mesh) {
                            sample.uv += Vec2::from(mesh.uvs[i]) * w;
                        }
                    }
                    let c = shade(sample);
                    let a = c.w.clamp(0., 1.) * remain;
                    sum += c.truncate().extend(1.) * a;
                    remain -= a;
                    if remain <= 1e-5 {
                        break;
                    }
                }
            }
            if sum.w > 0. {
                let rgb = sum.truncate() / sum.w;
                image.set(
                    x,
                    y,
                    [
                        byte(srgb(rgb.x)),
                        byte(srgb(rgb.y)),
                        byte(srgb(rgb.z)),
                        byte(sum.w * 0.25),
                    ],
                );
            }
        }
    }
    Ok(image)
}
