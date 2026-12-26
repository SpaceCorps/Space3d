//! Distortion examples and their top-down space scenes.

use super::*;

/// The distortion stories' knobs on `PostProcess::distortion`.
fn distortion_knobs(k: &KnobValues) -> Distortion {
    Distortion {
        enabled: k.bool("distortion"),
        strength: k.f32("strength"),
        chromatic: k.f32("chromatic"),
        resolution: match k.choice("resolution") {
            1 => DistortionResolution::Full,
            _ => DistortionResolution::Half,
        },
    }
}

/// A `DistortionMaterial` plane (`MeshData::plane`: XZ, normal +Y) of `size` at `p`, turned by
/// `rotation`.
fn distorter(app: &mut App, p: Vec3, rotation: Quat, size: Vec2, material: DistortionMaterial) {
    let plane = mesh(app, MeshData::plane(1.0));
    app.world.spawn((
        at(p).with_rotation(rotation).with_scale(Vec3::new(size.x, 1.0, size.y)),
        Mesh3d(plane),
        material,
    ));
}

pub(super) fn distortion() -> Story {
    Story::new("Engine/Post/Distortion", |app, k| {
        // A checkerboard wall with a starry band: straight lines show every bend.
        let cube = mesh(app, MeshData::cube(1.0));
        for y in 0..15 {
            for x in 0..26 {
                let v = if (x + y) % 2 == 0 { 0.22 } else { 0.035 };
                let tint = if y % 3 == 1 {
                    Vec3::new(0.7, 0.85, 1.0)
                } else {
                    Vec3::ONE
                };
                app.world.spawn((
                    at(Vec3::new(-6.25 + x as f32 * 0.5, -3.5 + y as f32 * 0.5, -2.0))
                        .with_scale(Vec3::new(0.5, 0.5, 0.05)),
                    Mesh3d(cube),
                    Material::unlit((tint * v).extend(1.0)),
                ));
            }
        }
        let mut rng = Lcg(5);
        for _ in 0..140 {
            let p = Vec3::new(rng.next() * 13.0 - 6.5, rng.next() * 7.5 - 3.75, -1.9);
            app.world.spawn((
                at(p).with_scale(Vec3::splat(0.03 + 0.03 * rng.next())),
                Mesh3d(cube),
                Material::unlit((Vec3::new(0.9, 0.95, 1.0) * (2.0 + 6.0 * rng.next())).extend(1.0)),
            ));
        }
        // Left: a shockwave ring (Radial) around a bright core.
        let facing = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
        distorter(
            app,
            Vec3::new(-1.3, 0.05, 0.0),
            facing,
            Vec2::splat(2.3),
            DistortionMaterial {
                strength: k.f32("ring"),
                mode: DistortionMode::Radial {
                    inner: 0.2,
                    outer: 0.48,
                },
                ..DistortionMaterial::default()
            },
        );
        let sphere = mesh(app, MeshData::sphere(0.5, 24, 12));
        app.world.spawn((
            at(Vec3::new(-1.3, 0.05, 0.3)).with_scale(Vec3::splat(0.18)),
            Mesh3d(sphere),
            Material::unlit(Vec4::new(6.0, 8.0, 14.0, 1.0)),
        ));
        // Right: heat haze (Normal, the built-in noise) rising from an engine nozzle.
        distorter(
            app,
            Vec3::new(1.45, 0.25, 0.0),
            facing,
            Vec2::new(1.1, 1.9),
            DistortionMaterial {
                strength: k.f32("haze"),
                ..DistortionMaterial::default()
            },
        );
        app.world.spawn((
            at(Vec3::new(1.45, -0.85, 0.3)).with_scale(Vec3::new(0.5, 0.12, 0.12)),
            Mesh3d(cube),
            Material::unlit(Vec4::new(14.0, 5.0, 1.2, 1.0)),
        ));
        app.world.spawn((
            Name("camera".into()),
            Transform::from_xyz(0.0, 0.0, 4.0).looking_at(Vec3::ZERO, Vec3::Y),
            Camera3d::default().with_clear_color(SPACE),
            PostProcess::default().with_distortion(distortion_knobs(k)),
        ));
    })
    .description(
        "Screen-space distortion: writers draw offsets into the post group's half-resolution \
         distortion buffer and the composite samples the scene (and the bloom) where it points. \
         Left: `DistortionMode::Radial`, a shockwave ring pushing the checkerboard outward; right: \
         `DistortionMode::Normal` with the built-in value noise, a heat haze over an engine \
         nozzle (it scrolls with render time). Both are `DistortionMaterial` quads (no \
         `Material`: invisible themselves). `PostProcess::distortion` scales every offset \
         (`strength`) and splits colors (`chromatic`); particles write through `DISTORTION_WGSL`.",
    )
    .knob_bool("distortion", true)
    .knob_f32("strength", 1.0, 0.0..=2.0)
    .knob_f32("chromatic", 0.35, 0.0..=1.0)
    .knob_choice("resolution", &["Half", "Full"], 0)
    .knob_f32("ring", 0.035, 0.0..=0.0625)
    .knob_f32("haze", 0.012, 0.0..=0.0625)
    .tag("graphics")
    .tag("post")
    .size(320, 180)
}

/// A top-down fighter (heading −Z, up the screen) at `p`: a pointed hull, swept wings, engine
/// pods and a cockpit canopy, lit metal with glowing trim; its two nozzles glow `engine`.
/// Returns the nozzles' positions.
fn topdown_fighter(app: &mut App, p: Vec3, scale: f32, tint: Vec3, trim: Vec3, engine: Vec3) -> [Vec3; 2] {
    let cube = mesh(app, MeshData::cube(1.0));
    let sphere = mesh(app, MeshData::sphere(0.5, 16, 8));
    let s = scale;
    let hull = Material::color(tint.extend(1.0)).with_metallic_roughness(0.75, 0.32);
    let dark = Material::color((tint * 0.45).extend(1.0)).with_metallic_roughness(0.6, 0.5);
    let part = |app: &mut App, offset: Vec3, yaw: f32, size: Vec3, material: &Material| {
        app.world.spawn((
            at(p + offset * s)
                .with_rotation(Quat::from_rotation_y(yaw))
                .with_scale(size * s),
            Mesh3d(cube),
            material.clone(),
        ));
    };
    // Fuselage and a diamond nose.
    part(app, Vec3::new(0.0, 0.0, 0.15), 0.0, Vec3::new(0.3, 0.2, 1.0), &hull);
    part(
        app,
        Vec3::new(0.0, 0.0, -0.4),
        std::f32::consts::FRAC_PI_4,
        Vec3::new(0.3, 0.18, 0.3),
        &hull,
    );
    // Swept wings (their trailing edges carry a light strip) and engine pods.
    for side in [-1.0f32, 1.0] {
        part(
            app,
            Vec3::new(0.42 * side, -0.03, 0.3),
            0.45 * side,
            Vec3::new(0.62, 0.05, 0.28),
            &dark,
        );
        part(
            app,
            Vec3::new(0.52 * side, 0.0, 0.47),
            0.45 * side,
            Vec3::new(0.5, 0.06, 0.03),
            &Material::unlit(trim.extend(1.0)),
        );
        part(
            app,
            Vec3::new(0.2 * side, 0.02, 0.45),
            0.0,
            Vec3::new(0.14, 0.16, 0.5),
            &hull,
        );
    }
    // Canopy.
    app.world.spawn((
        at(p + Vec3::new(0.0, 0.1, -0.05) * s).with_scale(Vec3::new(0.14, 0.08, 0.3) * s),
        Mesh3d(sphere),
        Material::color(Vec4::new(0.05, 0.12, 0.2, 1.0))
            .with_metallic_roughness(0.1, 0.1)
            .with_emissive(Vec3::new(0.1, 0.35, 0.6)),
    ));
    let nozzles = [Vec3::new(-0.2, 0.02, 0.72), Vec3::new(0.2, 0.02, 0.72)];
    for n in nozzles {
        app.world.spawn((
            at(p + n * s).with_scale(Vec3::new(0.13, 0.1, 0.08) * s),
            Mesh3d(sphere),
            Material::unlit(engine.extend(1.0)),
        ));
    }
    nozzles.map(|n| p + n * s)
}

/// A deterministic nebula texture (`N`² sRGB): fractal value noise shaping soft clouds, tinted
/// from `a` (thin) to `b` (dense), with dark lanes.
fn nebula_texture(app: &mut App, seed: u32, a: Vec3, b: Vec3) -> space3d_render::TextureHandle {
    const N: u32 = 256;
    let hash = |x: i32, y: i32, o: u32| {
        let mut h =
            (x as u32).wrapping_mul(0x8DA6_B343) ^ (y as u32).wrapping_mul(0xD816_3841) ^ o.wrapping_mul(0xCB1A_B31F);
        h ^= h >> 13;
        h = h.wrapping_mul(0x5BD1_E995);
        h ^= h >> 15;
        (h & 0x00FF_FFFF) as f32 / 16_777_215.0
    };
    // Smooth value noise over a lattice repeating every `period` cells.
    let value = |x: f32, y: f32, period: i32, o: u32| {
        let (fx, fy) = (x.floor(), y.floor());
        let (tx, ty) = (x - fx, y - fy);
        let (ux, uy) = (tx * tx * (3.0 - 2.0 * tx), ty * ty * (3.0 - 2.0 * ty));
        let w = |i: i32| i.rem_euclid(period);
        let (x0, y0) = (fx as i32, fy as i32);
        let (a, b) = (hash(w(x0), w(y0), o), hash(w(x0 + 1), w(y0), o));
        let (c, d) = (hash(w(x0), w(y0 + 1), o), hash(w(x0 + 1), w(y0 + 1), o));
        let top = a + (b - a) * ux;
        let bottom = c + (d - c) * ux;
        top + (bottom - top) * uy
    };
    let fbm = |x: f32, y: f32, o: u32| {
        let (mut sum, mut amp, mut f) = (0.0, 0.5, 4.0);
        for i in 0..5 {
            sum += amp * value(x * f, y * f, f as i32, o + i);
            amp *= 0.5;
            f *= 2.0;
        }
        sum
    };
    let mut img = space3d_core::ImageData::new(N, N);
    for y in 0..N {
        for x in 0..N {
            let (u, v) = (x as f32 / N as f32, y as f32 / N as f32);
            // Domain-warped clouds.
            let warp = fbm(u, v, seed + 17);
            let density = fbm(u + 0.35 * warp, v - 0.25 * warp, seed);
            let dust = fbm(u * 1.7 + 3.1, v * 1.7, seed + 41);
            let cloud = ((density - 0.42) / 0.38).clamp(0.0, 1.0).powf(1.6) * (0.55 + 0.45 * dust);
            let c = a.lerp(b, (density * 1.6 - 0.5).clamp(0.0, 1.0)) * cloud;
            let px = [c.x, c.y, c.z].map(|v| (space3d_render::linear_to_srgb(v.clamp(0.0, 1.0)) * 255.0).round() as u8);
            img.set(x, y, [px[0], px[1], px[2], 255]);
        }
    }
    app.resources.init::<RenderAssets>().add_image(img)
}

/// A top-down backdrop below everything: a nebula (textured, unlit) and a dense star field
/// covering the view of a camera 8–9 units above y = 0.
fn topdown_backdrop(app: &mut App, seed: u32, a: Vec3, b: Vec3) {
    let plane = mesh(app, MeshData::plane(1.0));
    let texture = nebula_texture(app, seed, a, b);
    app.world.spawn((
        at(Vec3::new(0.0, -7.0, 0.0)).with_scale(Vec3::new(34.0, 1.0, 20.0)),
        Mesh3d(plane),
        Material::unlit(Vec4::new(0.9, 0.9, 0.9, 1.0)).with_texture(texture),
    ));
    let cube = mesh(app, MeshData::cube(1.0));
    let mut rng = Lcg(seed);
    for _ in 0..700 {
        let p = Vec3::new(rng.next() * 30.0 - 15.0, -5.0, rng.next() * 17.0 - 8.5);
        let v = 1.0 + 9.0 * rng.next() * rng.next() * rng.next();
        let warm = rng.next();
        app.world.spawn((
            at(p).with_scale(Vec3::splat(0.03 + 0.04 * rng.next())),
            Mesh3d(cube),
            Material::unlit((Vec3::new(0.8 + 0.2 * warm, 0.88, 1.0 - 0.25 * warm) * v).extend(1.0)),
        ));
    }
}

pub(super) fn warp_shockwave() -> Story {
    Story::new("Engine/Post/Warp Shockwave", |app, k| {
        topdown_backdrop(app, 21, Vec3::new(0.05, 0.08, 0.32), Vec3::new(0.55, 0.12, 0.45));
        // A lit planet in the corner.
        let sphere = mesh(app, MeshData::sphere(1.0, 64, 32));
        app.world.spawn((
            at(Vec3::new(-5.2, -3.0, 2.0)).with_scale(Vec3::splat(2.6)),
            Mesh3d(sphere),
            Material::srgb(0.78, 0.5, 0.34).with_metallic_roughness(0.0, 0.75),
        ));
        // The ship that just dropped out of warp, its flash and the expanding shockwave: a ring
        // (below the ship: the ship itself is not distorted) whose radius grows with `progress`
        // and whose strength fades.
        let progress = k.f32("progress").clamp(0.0, 1.0);
        let center = Vec3::new(0.6, 0.0, 0.3);
        topdown_fighter(
            app,
            center,
            1.1,
            Vec3::new(0.62, 0.66, 0.72),
            Vec3::new(0.4, 1.4, 3.0),
            Vec3::new(4.0, 10.0, 24.0),
        );
        // The warp flash: a white-hot core under the ship, bloom makes the glow.
        let flash = (1.0 - progress).powi(2);
        let core = mesh(app, MeshData::sphere(0.5, 32, 16));
        app.world.spawn((
            at(center + Vec3::new(0.0, -0.6, 0.0)).with_scale(Vec3::new(0.9, 0.05, 0.9)),
            Mesh3d(core),
            Material::unlit((Vec3::new(0.55, 0.8, 1.0) * 30.0 * flash).extend(1.0)),
        ));
        let size = 2.0 + 9.0 * progress;
        distorter(
            app,
            center + Vec3::new(0.0, -0.8, 0.0),
            Quat::IDENTITY,
            Vec2::splat(size),
            DistortionMaterial {
                strength: k.f32("ring") * (1.0 - 0.6 * progress),
                mode: DistortionMode::Radial { inner: 0.3, outer: 0.5 },
                ..DistortionMaterial::default()
            },
        );
        sun(app, Vec3::new(0.55, -0.75, -0.35), 1.6);
        ambient(app, 0.03);
        app.world.spawn((
            Name("camera".into()),
            Transform::from_xyz(0.0, 9.0, 0.0).looking_at(Vec3::ZERO, Vec3::NEG_Z),
            Camera3d::default().with_clear_color(SPACE),
            PostProcess::default().with_distortion(distortion_knobs(k)),
        ));
    })
    .description(
        "A top-down warp arrival (SpaceCorps): the ship's flash blooms and a `Radial` \
         `DistortionMaterial` ring expands behind it, bending the stars, the nebula and the \
         planet's limb outward as it passes, with a spectral split at its crest (`chromatic`). \
         The ring sits below the ship, so scene depth keeps the ship itself sharp. `progress` \
         scrubs the wave (radius up, strength and flash down).",
    )
    .knob_f32("progress", 0.4, 0.0..=1.0)
    .knob_f32("ring", 0.06, 0.0..=0.0625)
    .knob_bool("distortion", true)
    .knob_f32("strength", 1.0, 0.0..=2.0)
    .knob_f32("chromatic", 0.5, 0.0..=1.0)
    .knob_choice("resolution", &["Half", "Full"], 0)
    .tag("graphics")
    .tag("post")
    .size(320, 180)
}

pub(super) fn engine_heat_haze() -> Story {
    Story::new("Engine/Post/Engine Heat Haze", |app, k| {
        topdown_backdrop(app, 33, Vec3::new(0.04, 0.12, 0.3), Vec3::new(0.1, 0.32, 0.4));
        // Hull plating of a station below the ships: a dark deck with glowing seams, whose
        // straight lines show the haze, and a few lit panels.
        let cube = mesh(app, MeshData::cube(1.0));
        app.world.spawn((
            at(Vec3::new(-0.8, -2.1, -0.4)).with_scale(Vec3::new(7.2, 0.2, 4.8)),
            Mesh3d(cube),
            Material::color(Vec4::new(0.012, 0.013, 0.016, 1.0)).with_metallic_roughness(0.3, 0.9),
        ));
        let mut rng = Lcg(3);
        for j in 0..6 {
            for i in 0..9 {
                if rng.next() < 0.3 {
                    let v = 0.012 + 0.02 * rng.next();
                    app.world.spawn((
                        at(Vec3::new(-4.0 + i as f32 * 0.8, -1.99, -2.4 + j as f32 * 0.8))
                            .with_scale(Vec3::new(0.7, 0.01, 0.7)),
                        Mesh3d(cube),
                        Material::unlit(Vec4::new(v, v * 1.2, v * 1.5, 1.0)),
                    ));
                }
            }
        }
        for j in 0..7 {
            app.world.spawn((
                at(Vec3::new(-0.8, -1.98, -2.8 + j as f32 * 0.8)).with_scale(Vec3::new(7.2, 0.01, 0.035)),
                Mesh3d(cube),
                Material::unlit(Vec4::new(0.2, 0.8, 1.2, 1.0)),
            ));
        }
        for i in 0..10 {
            app.world.spawn((
                at(Vec3::new(-4.4 + i as f32 * 0.8, -1.98, -0.4)).with_scale(Vec3::new(0.035, 0.01, 4.8)),
                Mesh3d(cube),
                Material::unlit(Vec4::new(0.1, 0.4, 0.6, 1.0)),
            ));
        }
        // Two fighters heading up the screen; hot exhaust plumes behind each nozzle and a heat
        // haze (Normal: the built-in noise, scrolling down the plume) over each plume.
        let haze = k.f32("haze");
        for (p, tint, trim, engine) in [
            (
                Vec3::new(-1.4, 0.0, -0.7),
                Vec3::new(0.5, 0.47, 0.42),
                Vec3::new(3.0, 1.2, 0.3),
                Vec3::new(18.0, 7.0, 1.8),
            ),
            (
                Vec3::new(1.3, 0.3, 0.1),
                Vec3::new(0.42, 0.46, 0.52),
                Vec3::new(0.4, 1.4, 3.0),
                Vec3::new(4.0, 9.0, 22.0),
            ),
        ] {
            for n in topdown_fighter(app, p, 1.1, tint, trim, engine) {
                app.world.spawn((
                    at(n + Vec3::new(0.0, -0.05, 0.3)).with_scale(Vec3::new(0.06, 0.03, 0.5)),
                    Mesh3d(cube),
                    Material::unlit((engine * 0.3).extend(1.0)),
                ));
                distorter(
                    app,
                    n + Vec3::new(0.0, -0.4, 0.8),
                    Quat::IDENTITY,
                    Vec2::new(0.5, 1.6),
                    DistortionMaterial {
                        strength: haze,
                        scroll: Vec2::new(0.0, -k.f32("scroll")),
                        soft_depth: 0.3,
                        ..DistortionMaterial::default()
                    },
                );
            }
        }
        // Low and to the side: a flat deck under a top-down camera would mirror an overhead sun.
        sun(app, Vec3::new(0.75, -0.45, -0.5), 2.2);
        ambient(app, 0.03);
        app.world.spawn((
            Name("camera".into()),
            Transform::from_xyz(0.0, 8.0, 0.0).looking_at(Vec3::ZERO, Vec3::NEG_Z),
            Camera3d::default().with_clear_color(SPACE),
            PostProcess::default().with_distortion(distortion_knobs(k)),
        ));
    })
    .description(
        "Top-down engine heat haze (SpaceCorps): a `Normal` `DistortionMaterial` strip behind \
         every nozzle, the built-in value noise scrolling down the plume at `scroll` UV per \
         second of render time (the golden is taken after 20 ticks). The station's seams, the \
         stars and the nebula shimmer under the plumes; the ships above the haze stay sharp \
         (scene depth), and `soft_depth` fades the haze where it meets the station.",
    )
    .knob_f32("haze", 0.004, 0.0..=0.0625)
    .knob_f32("scroll", 1.2, 0.0..=4.0)
    .knob_bool("distortion", true)
    .knob_f32("strength", 1.0, 0.0..=2.0)
    .knob_f32("chromatic", 0.0, 0.0..=1.0)
    .knob_choice("resolution", &["Half", "Full"], 0)
    .ticks(20)
    .tag("graphics")
    .tag("post")
    .size(320, 180)
}
