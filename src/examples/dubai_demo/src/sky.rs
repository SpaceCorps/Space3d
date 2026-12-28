//! The night sky: a deep blue that warms toward the city's glow at the horizon, with faint stars.
//! The lower half mirrors the upper one, so the lake reflects it for free.

use crate::geometry::random;
use space3d::prelude::*;
use space3d::render::{CubemapSource, SamplerSettings, TextureSource, f32_to_f16};

/// The fog color far away: the sky's color at the horizon.
pub const HORIZON: Vec3 = Vec3::new(0.050, 0.034, 0.034);

/// Linear radiance toward `d`.
fn radiance(d: Vec3) -> Vec3 {
    let up = d.y.abs();
    let base = Vec3::new(0.0022, 0.0042, 0.0115).lerp(Vec3::new(0.010, 0.013, 0.026), (1.0 - up).powi(3));
    let sky = base.lerp(HORIZON, (-up * 9.0).exp());
    let cell = (Vec3::new(d.x, up, d.z) * 90.0).floor();
    let pick = random(cell.x as i32, cell.y as i32 * 311 + cell.z as i32, 3);
    let star = if pick > 0.994 {
        let to = ((cell + Vec3::splat(0.5)) / 90.0).normalize();
        let near = to.distance(Vec3::new(d.x, up, d.z)) / 0.0016;
        (pick - 0.994) * 34.0 * (-near * near).exp() * (up * 3.0).min(1.0)
    } else {
        0.0
    };
    sky + Vec3::splat(star)
}

/// Six half-float faces in cube-map order (+X, −X, +Y, −Y, +Z, −Z).
pub fn cubemap(size: u32) -> CubemapSource {
    let mut data = Vec::with_capacity((size * size * 48) as usize);
    for face in 0..6 {
        for y in 0..size {
            for x in 0..size {
                let s = (x as f32 + 0.5) / size as f32 * 2.0 - 1.0;
                let t = (y as f32 + 0.5) / size as f32 * 2.0 - 1.0;
                let d = match face {
                    0 => Vec3::new(1.0, -t, -s),
                    1 => Vec3::new(-1.0, -t, s),
                    2 => Vec3::new(s, 1.0, t),
                    3 => Vec3::new(s, -1.0, -t),
                    4 => Vec3::new(s, -t, 1.0),
                    _ => Vec3::new(-s, -t, -1.0),
                };
                for c in radiance(d.normalize()).extend(1.0).to_array() {
                    data.extend_from_slice(&f32_to_f16(c).to_le_bytes());
                }
            }
        }
    }
    CubemapSource::Faces(TextureSource {
        width: size,
        height: size,
        layers: 6,
        format: space3d::wgpu::TextureFormat::Rgba16Float,
        mip_level_count: 1,
        data,
        generate_mipmaps: true,
        sampler: SamplerSettings::default(),
    })
}
