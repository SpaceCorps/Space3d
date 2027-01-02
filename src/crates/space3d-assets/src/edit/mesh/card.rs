use crate::{AlphaMode, ModelData, WrapMode};
use glam::{Vec2, Vec3, Vec4};
use space3d_core::ImageData;
use space3d_mesh_edit::render_card_with;

/// Render an unlit model card with transforms, vertex colour, base-colour
/// texture (nearest UV0) and alpha mode. Returns straight-alpha sRGB pixels.
pub fn render_model_card(model: &ModelData, size: u32, eye: Vec3) -> Result<ImageData, &'static str> {
    let mesh = model.merged_mesh();
    // Mirror merged_mesh's instance order. A primitive owns disjoint vertex ranges.
    let mut materials = Vec::with_capacity(mesh.vertex_count());
    let mut add = |i: usize| {
        if let Some(m) = model.meshes.get(i) {
            for p in &m.primitives {
                materials.extend(std::iter::repeat_n(p.material, p.mesh.vertex_count()));
            }
        }
    };
    if model.nodes.is_empty() {
        for i in 0..model.meshes.len() {
            add(i);
        }
    } else {
        for i in model.nodes.iter().filter_map(|n| n.mesh) {
            add(i);
        }
    }
    render_card_with(&mesh, size, eye, |s| {
        let Some(mat) = materials[s.vertex].and_then(|i| model.materials.get(i)) else {
            return s.color;
        };
        let mut c = s.color * Vec4::from(mat.base_color);
        if let Some(image) = mat
            .base_color_texture
            .and_then(|i| model.images.get(i))
            .filter(|img| img.width > 0 && img.height > 0)
        {
            let slot = mat.texture_info.base_color;
            let mut uv = s.uv;
            if let Some(tr) = slot.transform {
                uv = Vec2::from(tr.offset) + Vec2::from_angle(tr.rotation).rotate(uv * Vec2::from(tr.scale));
            }
            let coord = |f: f32, mode: WrapMode, n: u32| {
                let v = match mode {
                    WrapMode::ClampToEdge => f.clamp(0., 1.),
                    WrapMode::MirroredRepeat => 1. - (f.rem_euclid(2.) - 1.).abs(),
                    _ => f.rem_euclid(1.),
                };
                ((v * n as f32) as u32).min(n - 1)
            };
            let [r, g, b, a] = image
                .get(
                    coord(uv.x, slot.sampler.wrap_s, image.width),
                    coord(uv.y, slot.sampler.wrap_t, image.height),
                )
                .map(|v| v as f32 / 255.);
            let linear = |x: f32| {
                if x <= 0.04045 {
                    x / 12.92
                } else {
                    ((x + 0.055) / 1.055).powf(2.4)
                }
            };
            c *= Vec4::new(linear(r), linear(g), linear(b), a);
        }
        c.w = match mat.alpha_mode {
            AlphaMode::Opaque => 1.,
            AlphaMode::Mask(cut) => {
                if c.w < cut {
                    0.
                } else {
                    1.
                }
            }
            AlphaMode::Blend => c.w,
        };
        c
    })
}
