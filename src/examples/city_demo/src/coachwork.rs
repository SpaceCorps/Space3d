//! Each vehicle GLB contains three index sets and four maps in a fixed
//! order (see tools/fleet.mjs). Both lines of traffic share the GPU textures.
use crate::procgen::{TextureSet, smooth};
use crate::vehicles::Rolling;
use space3d::assets::{LoadContext, loaders::load_gltf};
use space3d::prelude::*;

pub struct Shell {
    pub maps: TextureSet,
    pub mesh: MeshData,
    reduced: [Vec<u32>; 2],
}

fn load(bytes: &[u8]) -> Option<Shell> {
    let model = load_gltf(bytes, &LoadContext::new("car.glb"), true).ok()?;
    let [base, mut orm, normal, emissive] = model.images.try_into().ok()?;
    let mut parts = model.meshes.into_iter().next()?.primitives.into_iter();
    let mut mesh = parts.next()?.mesh;
    let reduced = [parts.next()?.mesh.indices, parts.next()?.mesh.indices];
    // Every retained vertex must also be referenced by a full triangle,
    // so the wheel split below always supplies its painted attributes.
    let mut referenced = vec![false; mesh.vertex_count()];
    if !mesh.indices.len().is_multiple_of(3) {
        return None;
    }
    for &i in &mesh.indices {
        *referenced.get_mut(i as usize)? = true;
    }
    if reduced.iter().any(|lod| {
        lod.is_empty() || !lod.len().is_multiple_of(3) || lod.iter().any(|&i| referenced.get(i as usize) != Some(&true))
    }) {
        return None;
    }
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
        reduced,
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

// Axle offsets, vertical and longitudinal radii in the normalized fleet.mjs
// coordinate system. The coupe has fused wheel wells with less clearance.
const FIT: [([f32; 2], f32, f32, f32); 4] = [
    ([-0.571, 0.640], 0.238, 0.152, 1.04),
    ([-0.625, 0.590], 0.227, 0.166, 1.04),
    ([-0.648, 0.548], 0.290, 0.160, 1.03),
    ([-0.580, 0.617], 0.227, 0.187, 1.04),
];

impl Shell {
    // Conform the light guide to the curved lens once on the model loading
    // task. Sample the outermost skin in Z, using the lamp heights in fleet.mjs.
    fn indicator(&self, kind: usize, size: Vec3, side: f32) -> MeshData {
        let (front, rear) = [(0.49, 0.61), (0.50, 0.59), (0.51, 0.50), (0.56, 0.58)][kind];
        let mut b = crate::mesh::MeshBuilder::new();
        for (end, y) in [(-1., rear), (1., front)] {
            let base = b.m.vertex_count() as u32;
            for k in 0..=6 {
                let x = side * (0.634 + k as f32 * 0.027);
                let mut depth = 0f32;
                for tri in self.mesh.indices.as_chunks::<3>().0 {
                    let [a, b, c] = tri.map(|i| Vec3::from_array(self.mesh.positions[i as usize]));
                    if a.z * end < 0.7 {
                        continue;
                    }
                    let (u, v, p) = ((b - a).truncate(), (c - a).truncate(), Vec2::new(x, y) - a.truncate());
                    let det = u.perp_dot(v);
                    if det.abs() < 1e-8 {
                        continue;
                    }
                    let (s, t) = (p.perp_dot(v) / det, u.perp_dot(p) / det);
                    if s >= 0. && t >= 0. && s + t <= 1. {
                        depth = depth.max(end * (a.z + (b.z - a.z) * s + (c.z - a.z) * t));
                    }
                }
                let center = Vec3::new(x, y, depth * end) * size + Vec3::Z * end * 0.012;
                for h in [-0.032, 0.032] {
                    b.push_vertex(center + Vec3::Y * h, Vec3::Z * end, [0., 0.], Vec4::ONE);
                }
                if k > 0 {
                    let i = base + (k - 1) * 2;
                    b.m.indices.extend_from_slice(&[i, i + 2, i + 1, i + 1, i + 2, i + 3]);
                }
            }
        }
        b.finish()
    }

    pub fn painted(&self, kind: usize, size: Vec3, paint: Vec3) -> (Rolling<MeshData>, [MeshData; 2]) {
        let (offsets, ry, rz, clearance) = FIT[kind];
        let radius = ry * size.y;
        let inside = if kind == 2 { 0.583 } else { 0.60 };
        let mut parts: [MeshData; 5] = std::array::from_fn(|_| MeshData::default());
        let mut remap = vec![[u32::MAX; 5]; self.mesh.vertex_count()];
        // Split once on the loading task. Keep triangles intact, including seams
        // where a wheel and the inner arch share vertices.
        for tri in self.mesh.indices.as_chunks::<3>().0 {
            let axle = usize::from(self.mesh.positions[tri[0] as usize][2] > 0.);
            let radial = |[_, y, z]: [f32; 3]| Vec2::new(y / ry - 1., (z - offsets[axle]) / rz);
            let wheel = tri.iter().all(|&i| {
                let p = self.mesh.positions[i as usize];
                p[0].abs() > inside && radial(p).length_squared() <= clearance * clearance
            });
            let right = self.mesh.positions[tri[0] as usize][0] > 0.;
            let id = if wheel { 2 * axle + 1 + usize::from(right) } else { 0 };
            let part = &mut parts[id];
            for &i in tri {
                let i = i as usize;
                let dst = &mut remap[i][id];
                if *dst == u32::MAX {
                    *dst = part.vertex_count() as u32;
                    let p = self.mesh.positions[i];
                    let (pos, color) = if wheel {
                        // Undo the body's nonuniform scaling. The tread stays
                        // round and the baked sill gradient must not turn with it.
                        let v = radial(p).clamp_length_max(1.) * radius;
                        (
                            Vec3::new((p[0] - 0.76 * p[0].signum()) * size.x, v.x, v.y),
                            Vec3::splat(0.82),
                        )
                    } else {
                        let pos = Vec3::from_array(p) * size;
                        let shade = 0.36 + 0.64 * smooth(0.03, 0.54, pos.y);
                        (pos, Vec3::ONE.lerp(paint * 1.25, self.mesh.colors[i][0]) * shade)
                    };
                    part.positions.push(pos.to_array());
                    part.normals
                        .push(Vec3::from(self.mesh.normals[i]).normalize_or(Vec3::Y).to_array());
                    part.uvs.push(self.mesh.uvs[i]);
                    // Preserve the paint selection for the opaque finish at every LOD.
                    let coat = if wheel { 0.0 } else { self.mesh.colors[i][0] };
                    part.colors.push(color.extend(coat).to_array());
                }
                part.indices.push(*dst);
            }
        }
        // Each lower level references the very same painted vertices.
        // Reassemble the wheels in their rest pose for a single distant
        // draw, retaining UVs and the corrected tread and hub positions.
        let reduced = self.reduced.each_ref().map(|indices| {
            let mut out = MeshData::default();
            let mut dest = vec![u32::MAX; remap.len()];
            for &i in indices {
                let slot = &mut dest[i as usize];
                if *slot == u32::MAX {
                    *slot = out.vertex_count() as u32;
                    let (part, &vertex) = remap[i as usize]
                        .iter()
                        .enumerate()
                        .find(|&(_, v)| *v != u32::MAX)
                        .expect("LOD uses a source triangle");
                    let src = &parts[part];
                    let j = vertex as usize;
                    let mut pos = Vec3::from_array(src.positions[j]);
                    if part != 0 {
                        let sign = if part % 2 == 1 { -1. } else { 1. };
                        pos += Vec3::new(sign * 0.76 * size.x, radius - 0.008, offsets[(part - 1) / 2] * size.z);
                    }
                    out.positions.push(pos.to_array());
                    out.normals.push(src.normals[j]);
                    out.uvs.push(src.uvs[j]);
                    out.colors.push(src.colors[j]);
                }
                out.indices.push(*slot);
            }
            out
        });
        let [body, rl, rr, fl, fr] = parts;
        (
            Rolling {
                body,
                wheels: [rl, rr, fl, fr],
                indicators: [-1., 1.].map(|side| self.indicator(kind, size, side)),
                z: offsets.map(|z| z * size.z),
                track_half: 0.76 * size.x,
                radius,
            },
            reduced,
        )
    }
}

/// Soft contact occlusion underneath the chassis and at each tyre. Broad
/// shadows come from the sun, but its texels cover several tyres at street
/// level. One instanced quad per car also works in the unshadowed tiers.
pub fn footprint(assets: &mut RenderAssets) -> (MeshHandle, Material) {
    let mut image = ImageData::new(128, 256);
    for y in 0..256 {
        for x in 0..128 {
            let u = ((x as f32 + 0.5) / 64. - 1.).abs();
            let v = ((y as f32 + 0.5) / 128. - 1.).abs();
            let wheel = Vec2::new((u - 0.60) * 3.65, (v - 0.51) * 6.7).length();
            let contact = 1. - smooth(0.38, 1., wheel);
            let body = (1. - smooth(0.47, 1.0, u)) * (1. - smooth(0.58, 0.99, v));
            let alpha = 0.90 * body + (1. - 0.90 * body) * contact;
            image.set(x, y, [0, 0, 0, (alpha * 246.) as u8]);
        }
    }
    let mut mesh = crate::mesh::MeshBuilder::new();
    let at = |x, z| Vec3::new(x, 0.024, z);
    mesh.quad(
        [at(-1., 1.), at(1., 1.), at(1., -1.), at(-1., -1.)],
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
        for (kind, car) in shells().into_iter().enumerate() {
            let car = car.expect("load packed car");
            let (model, [mid, far]) = car.painted(kind, Vec3::new(0.95, 1.5, 2.4), Vec3::X);
            assert!(model.body.triangle_count() > mid.triangle_count() && mid.triangle_count() > far.triangle_count());
            assert!(mid.triangle_count() <= 5200 && far.triangle_count() <= 1500);
            for lod in [&mid, &far] {
                let (min, max) = lod.aabb();
                assert!(
                    min.y.abs() < 0.035 && (max.y - 1.5).abs() < 0.035,
                    "body {kind} {min:?} {max:?}"
                );
                assert!(min.z < -2.35 && max.z > 2.35 && min.x < -0.90 && max.x > 0.90);
                assert!(lod.colors.iter().any(|c| c[0] > c[2] + 0.5));
            }
            for light in &model.indicators {
                assert!(
                    light.positions.iter().all(|p| p[2].abs() > 1.65 && p[2].abs() < 2.43),
                    "lamp off shell {kind}"
                );
            }
            let mesh = &model.body;
            assert!(mesh.colors.iter().any(|c| c[3] > 0.9));
            assert!(mesh.colors.iter().any(|c| c[3] == 0.0));
            assert!(
                model
                    .wheels
                    .iter()
                    .all(|wheel| wheel.colors.iter().all(|c| c[3] == 0.0))
            );
            assert_eq!(
                mesh.triangle_count() + model.wheels.iter().map(MeshData::triangle_count).sum::<usize>(),
                car.mesh.triangle_count()
            );
            assert!(mesh.aabb().0.y > 0.08, "body contains tread on {kind}");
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
