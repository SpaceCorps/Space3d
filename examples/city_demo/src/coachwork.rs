//! Near-field vehicles. Each GLB contains one shell and four maps in a fixed
//! order (see tools/fleet.mjs). Both lines of traffic share the GPU textures.
use crate::procgen::{TextureSet, smooth};
use space3d::assets::{LoadContext, loaders::load_gltf};
use space3d::prelude::*;

pub struct Shell {
    pub maps: TextureSet,
    pub mesh: MeshData,
}

fn load(bytes: &[u8]) -> Option<Shell> {
    let model = load_gltf(bytes, &LoadContext::new("car.glb"), true).ok()?;
    let [base, mut orm, normal, emissive] = model.images.try_into().ok()?;
    let mut mesh = model.meshes.into_iter().next()?.primitives.into_iter().next()?.mesh;
    // The white bodywork takes the fleet colour. Black trim, glass, alloys
    // and both lamp clusters keep their own reflectance.
    mesh.colors = mesh
        .positions
        .iter()
        .zip(&mesh.uvs)
        .map(|(p, uv)| {
            let sample = |img: &ImageData| {
                img.get(
                    ((uv[0] * img.width as f32) as u32).min(img.width - 1),
                    ((uv[1] * img.height as f32) as u32).min(img.height - 1),
                )
            };
            let [r, g, b, _] = sample(&base);
            let lamp = sample(&emissive);
            let wheel = p[1] < 0.46 && (p[2].abs() - 0.61).abs() < 0.17 && p[0].abs() > 0.76;
            let mask = if wheel || lamp[0] > 80 {
                0.0
            } else {
                smooth(87., 169., r.min(g).min(b) as f32)
            };
            [mask, mask, mask, 1.0]
        })
        .collect();
    // Bound the highlight width on the small curved panels under streetlights.
    for p in orm.pixels.as_chunks_mut::<4>().0 {
        p[1] = (p[1] as f32 * 0.78).clamp(43., 193.) as u8;
    }
    Some(Shell {
        mesh,
        maps: TextureSet {
            base,
            normal,
            orm,
            emissive,
        },
    })
}

pub fn shells() -> [Option<Shell>; 4] {
    [
        asset!("models/saloon.glb"),
        asset!("models/compact.glb"),
        asset!("models/coupe.glb"),
        asset!("models/utility.glb"),
    ]
    .map(|b| b.and_then(load))
}

impl Shell {
    pub fn painted(&self, size: Vec3, paint: Vec3) -> MeshData {
        let mut mesh = self.mesh.clone();
        for ((pos, normal), color) in mesh.positions.iter_mut().zip(&mut mesh.normals).zip(&mut mesh.colors) {
            *pos = (Vec3::from_array(*pos) * size).to_array();
            // The offline normals already include the nominal body aspect ratio.
            *normal = Vec3::from_array(*normal).normalize_or(Vec3::Y).to_array();
            let shade = 0.36 + 0.64 * smooth(0.03, 0.54, pos[1]);
            *color = (Vec3::ONE.lerp(paint * 1.25, color[0]) * shade).extend(1.).to_array();
        }
        mesh
    }
}

/// Soft contact occlusion underneath the chassis and at each tyre. Broad
/// shadows come from the sun, but its texels cover several tyres at street
/// level. One instanced quad per car also works in the unshadowed tiers.
pub fn footprint(assets: &mut RenderAssets) -> (MeshHandle, Material) {
    let mut image = ImageData::new(64, 128);
    for y in 0..128 {
        for x in 0..64 {
            let u = ((x as f32 + 0.5) / 32. - 1.).abs();
            let v = ((y as f32 + 0.5) / 64. - 1.).abs();
            let wheel = Vec2::new((u - 0.60) * 4.6, (v - 0.51) * 7.0).length();
            let contact = 1. - smooth(0.23, 1., wheel);
            let body = (1. - smooth(0.37, 0.96, u)) * (1. - smooth(0.58, 0.99, v));
            let alpha = 0.82 * body + (1. - 0.82 * body) * contact;
            image.set(x, y, [0, 0, 0, (alpha * 246.) as u8]);
        }
    }
    let mut mesh = crate::mesh::MeshBuilder::new();
    let at = |x, z| Vec3::new(x, 0.024, z);
    mesh.quad(
        [at(-1.4, 2.8), at(1.4, 2.8), at(1.4, -2.8), at(-1.4, -2.8)],
        Vec3::Y,
        [[0., 0.], [1., 0.], [1., 1.], [0., 1.]],
        Vec4::ONE,
    );
    let mat = Material::unlit(Vec4::ONE)
        .with_texture(assets.add_image(image))
        .with_blend(space3d::render::BlendMode::AlphaBlend)
        .with_render_order(-4);
    (assets.add_mesh(mesh.finish()), mat)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn close_cars_have_lights_and_stay_on_the_road() {
        for car in shells() {
            let car = car.expect("load packed car");
            let mesh = car.painted(Vec3::new(0.95, 1.5, 2.4), Vec3::X);
            assert!((17000..=20000).contains(&(mesh.indices.len() / 3)));
            assert!(
                mesh.positions
                    .iter()
                    .all(|p| p[1] >= 0. && p[1] <= 1.501 && p[2].abs() <= 2.401)
            );
            let lamps = &car.maps.emissive.pixels;
            assert!(lamps.as_chunks::<4>().0.iter().any(|p| p[2] > 200 && p[0] > 150));
            assert!(lamps.as_chunks::<4>().0.iter().any(|p| p[0] > 125 && p[2] < 30));
            assert!(mesh.colors.iter().any(|c| c[0] > c[2] + 0.5));
        }
    }
}
