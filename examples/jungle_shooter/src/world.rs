//! Puts the level together: everything is generated off the frame, then registered and
//! spawned at once. Also the sun, the air and the camera's grade.

use crate::collide::Solids;
use crate::flora::Flora;
use crate::materials::{self, Mat, Materials, Painted};
use crate::math::moved_to;
use crate::mesh::Mesh;
use crate::ruins::{self, Lamp, Ruins};
use crate::{knob, sky, terrain};
use space3d::core::HdrImageData;
use space3d::prelude::*;
use space3d::render::{
    Bloom, ColorGrading, CubemapSource, DirectionalShadow, EnvironmentLight, FilmGrain, Fog, FxaaQuality,
    InstancePacked, RayTracing, RtReflections, ShadowFit, ShadowMode, Skybox, Ssao, Ssr, Vignette,
};
use std::collections::BTreeMap;

/// Side of the squares the instances are batched by (each is culled on its own).
const CELL: f32 = 56.0;

/// What is made off the frame.
pub struct Content {
    ground: Vec<MeshData>,
    water: MeshData,
    flora: Flora,
    ruins: Ruins,
    painted: Painted,
    sky: HdrImageData,
    canopy: HdrImageData,
}

pub fn generate(density: f32, texture: u32) -> Content {
    Content {
        ground: terrain::chunks(),
        water: terrain::water(),
        flora: Flora::grow(density),
        ruins: ruins::build(),
        painted: materials::paint(texture),
        sky: sky::sky((texture * 2).min(2048)),
        canopy: sky::canopy(256),
    }
}

/// The level that was built.
pub struct Level {
    pub solids: Solids,
    pub crystal: Entity,
    pub crystal_at: Vec3,
    pub instances: usize,
    pub materials: Materials,
}

/// The sun, its shadow and the camera with its grade. The sky arrives later.
pub fn lights_and_camera(ctx: &mut SystemCtx) -> Entity {
    ctx.resources.insert(AmbientLight {
        color: Vec3::new(0.45, 0.62, 0.42),
        intensity: knob("JUNGLE_AMBIENT", 0.045),
    });
    ctx.world.spawn((
        Name("sun".into()),
        Transform::IDENTITY.looking_at(-sky::sun_dir(), Vec3::Y),
        DirectionalLight {
            color: Vec3::new(1.0, 0.86, 0.62),
            intensity: knob("JUNGLE_SUN", 8.5),
        },
        DirectionalShadow::new().with_fit(ShadowFit::Camera {
            camera: None,
            max_distance: knob("JUNGLE_SHADOW_DISTANCE", 75.0),
            receivers: None,
        }),
    ));
    let grade = ColorGrading {
        saturation: knob("JUNGLE_SATURATION", 1.14),
        contrast: knob("JUNGLE_CONTRAST", 1.12),
        temperature: knob("JUNGLE_TEMPERATURE", 0.05),
        gain: Vec3::new(1.02, 1.0, 0.96),
        lift: Vec3::new(0.0, 0.003, 0.006),
        ..ColorGrading::default()
    };
    let mut rt = RayTracing::default();
    if knob("JUNGLE_RT", 1.0) > 0.5 {
        rt = RayTracing::on();
        rt.reflections = RtReflections::on().with_max_roughness(0.4).with_distance(200.0);
        rt.shadows.enabled = knob("JUNGLE_RT_SHADOWS", 0.0) > 0.5;
        // Traced AO blackens small meshes in this engine; SSAO does the job.
        rt.ao.enabled = false;
    }
    let post = PostProcess::default()
        .with_tonemapper(Tonemapper::AgX)
        .with_exposure(knob("JUNGLE_EXPOSURE", 0.08))
        .with_bloom(
            Bloom::glow()
                .with_intensity(knob("JUNGLE_BLOOM", 0.45))
                .with_threshold(knob("JUNGLE_BLOOM_THRESHOLD", 1.1), 0.6)
                .with_scatter(0.76),
        )
        .with_color_grading(grade)
        .with_vignette(Vignette {
            enabled: true,
            intensity: 0.32,
            smoothness: 0.55,
            ..Vignette::default()
        })
        .with_film_grain(FilmGrain {
            enabled: true,
            intensity: 0.022,
            ..FilmGrain::default()
        })
        .with_chromatic_aberration(0.05)
        .with_fxaa(FxaaQuality::High)
        .with_fog(Fog {
            enabled: true,
            color: Vec3::new(0.30, 0.43, 0.34),
            density: knob("JUNGLE_FOG", 0.0044),
            height_falloff: 0.028,
            sky_amount: 0.35,
            sky_falloff: 3.0,
            sun_color: Vec3::new(1.0, 0.82, 0.5),
            sun_intensity: knob("JUNGLE_FOG_SUN", 0.32),
            sun_exponent: 6.0,
            ..Fog::default()
        })
        .with_ssao(Ssao::on().with_radius(0.7).with_intensity(knob("JUNGLE_SSAO", 0.6)))
        .with_ssr(
            Ssr::on()
                .with_distance(60.0)
                .with_max_roughness(0.35)
                .with_blur(1.0, 3.0)
                .with_denoise(2),
        )
        .with_ray_tracing(rt);
    ctx.world.spawn((
        Name("camera".into()),
        Transform::from_xyz(0.0, 1.7, 52.0).looking_at(Vec3::new(0.0, 6.0, -20.0), Vec3::Y),
        Camera3d::default()
            .with_clear_color(Vec4::new(0.05, 0.08, 0.06, 1.0))
            .with_projection(Projection::Perspective {
                fov_y: 68f32.to_radians(),
                near: 0.06,
                far: 900.0,
            }),
        post,
    ))
}

/// The crystal of the temple: two pyramids with flat faces.
fn crystal_mesh() -> MeshData {
    let mut m = Mesh::new();
    let top = Vec3::Y * 1.5;
    let bottom = Vec3::Y * -1.5;
    let ring: Vec<Vec3> = (0..6)
        .map(|k| {
            let a = k as f32 / 6.0 * std::f32::consts::TAU;
            Vec3::new(a.cos() * 0.7, 0.0, a.sin() * 0.7)
        })
        .collect();
    for k in 0..6 {
        let (a, b) = (ring[k], ring[(k + 1) % 6]);
        for (p, q, tip, shade) in [(b, a, top, 1.0), (a, b, bottom, 0.5)] {
            let n = (q - p).cross(tip - p).normalize_or(Vec3::Y);
            let k = shade * (0.65 + 0.35 * (n.x * 0.6 + n.z * 0.4).abs());
            let c = Vec4::new(k, k, k, 1.0);
            let i = m.vertex(p, n, Vec2::ZERO, c);
            let j = m.vertex(q, n, Vec2::X, c);
            let t = m.vertex(tip, n, Vec2::Y, c);
            m.tri(i, j, t);
        }
    }
    m.finish()
}

fn spawn_mesh(world: &mut World, assets: &mut RenderAssets, data: MeshData, material: Material) {
    if data.indices.is_empty() {
        return;
    }
    let mesh = assets.add_mesh(data);
    world.spawn((Transform::IDENTITY, Mesh3d(mesh), material));
}

/// Registers the generated content and spawns the level. `camera` gets the sky.
pub fn spawn(ctx: &mut SystemCtx, content: Content, camera: Entity, sky_face: u32) -> Level {
    let Content {
        ground,
        water,
        flora,
        ruins,
        painted,
        sky,
        canopy,
    } = content;
    let instances = flora.instances();
    let mut solids = Solids::default();
    for s in flora.solids.iter().chain(&ruins.solids) {
        solids.add(*s);
    }

    let assets = ctx.resources.expect_mut::<RenderAssets>();
    let sky = assets.add_cubemap(CubemapSource::from_equirect_hdr(&sky).with_face_size(sky_face));
    let canopy = assets.add_cubemap(CubemapSource::from_equirect_hdr(&canopy).with_face_size(128));
    let materials = Materials::upload(assets, painted);
    for chunk in ground {
        spawn_mesh(ctx.world, assets, chunk, materials.get(Mat::Ground));
    }
    spawn_mesh(ctx.world, assets, water, materials.get(Mat::Water));
    for (mat, data) in ruins.meshes {
        spawn_mesh(ctx.world, assets, data, materials.get(mat));
    }
    for (mat, data) in flora.statics {
        spawn_mesh(ctx.world, assets, data, materials.get(mat));
    }
    let crystal_material = Material::unlit(Vec4::new(0.5, 6.0, 4.8, 1.0));
    let crystal = assets.add_mesh(crystal_mesh());
    let crystal = ctx.world.spawn((
        Name("crystal".into()),
        moved_to(ruins.crystal),
        Mesh3d(crystal),
        crystal_material,
    ));
    for Lamp {
        position,
        color,
        intensity,
        range,
    } in ruins.lamps
    {
        ctx.world.spawn((
            moved_to(position),
            PointLight {
                color,
                intensity,
                range,
            },
        ));
    }

    // The forest: per kind, one instance buffer per square, shared by the kind's parts.
    for kind in flora.kinds {
        let parts: Vec<(MeshHandle, Material)> = kind
            .parts
            .into_iter()
            .filter(|(_, mesh)| !mesh.indices.is_empty())
            .map(|(mat, mesh)| {
                let assets = ctx.resources.expect_mut::<RenderAssets>();
                let mut material = materials.get(mat);
                if !kind.shadows {
                    material.shadows = ShadowMode::ReceiveOnly;
                }
                (assets.add_mesh(mesh), material)
            })
            .collect();
        let mut cells: BTreeMap<(i32, i32), Vec<InstancePacked>> = BTreeMap::new();
        for p in kind.placed {
            let cell = (
                (p.translation[0] / CELL).floor() as i32,
                (p.translation[2] / CELL).floor() as i32,
            );
            cells.entry(cell).or_default().push(p);
        }
        for list in cells.into_values() {
            let buffer = ctx
                .resources
                .expect_mut::<InstanceBuffers>()
                .insert(InstanceBuffer::from_vec(list, BufferUsage::Static));
            for (mesh, material) in &parts {
                ctx.world.spawn((
                    Name(kind.name.into()),
                    InstancedMesh {
                        mesh: *mesh,
                        material: material.clone(),
                        instances: buffer,
                    },
                ));
            }
        }
    }

    let mut sky_light = Skybox::new(sky);
    sky_light.intensity = knob("JUNGLE_SKY", 1.0);
    let environment =
        EnvironmentLight::new(canopy).with_intensity(knob("JUNGLE_ENV_DIFFUSE", 1.5), knob("JUNGLE_ENV_SPECULAR", 0.8));
    let _ = ctx.world.insert(camera, (sky_light, environment));

    Level {
        solids,
        crystal,
        crystal_at: ruins.crystal,
        instances,
        materials,
    }
}
