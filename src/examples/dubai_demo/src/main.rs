//! Downtown Dubai at night, generated in code: Burj Khalifa with its stepped wings and light
//! show, the lake with the skyline's reflection, a choreographed fountain, a few hundred towers
//! and the traffic between them. No textures, no models, no map data.
//!
//! It is also an example of a large night scene that integrated graphics can draw:
//!
//! * the static city is six merged meshes; windows, floodlights, traffic and ripples are computed
//!   in small [`CustomShader`]s instead of being modelled or lit by hundreds of lights;
//! * the lake's reflection is a mirrored copy of the city under a see-through surface, so it works
//!   on every tier, including WebGL2, without screen-space reflections;
//! * the fountain's jets are instances of one quad, posed on the fixed tick.
//!
//! ```text
//! cargo run -p dubai_demo --release
//! SPACE3D_QUALITY=low cargo run -p dubai_demo --release         # force a tier (low|medium|high|ultra)
//! DUBAI_START=30 cargo run -p dubai_demo --release              # start later in the flight and show
//! SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=120 \
//!     cargo run -p dubai_demo --release                         # a PNG without a window
//! ```
//!
//! Keys: `F` free-fly (WASD move, right mouse drag looks, `Shift` fast, `Space`/`Ctrl` up/down),
//! `P` pause the flight, `Q` next quality tier, `H` hide the panel, `Esc` quit.

mod city;
mod flight;
mod fountain;
mod geometry;
mod sky;

use city::CityMeshes;
use fountain::Jet;
use space3d::particles::prelude::*;
use space3d::prelude::*;
use space3d::render::{
    BlendMode, Bloom, ColorGrading, CubemapSource, CustomShader, Fog, FxaaQuality, GraphicsQuality, RenderAssets,
    RenderStats, Renderer, ShaderGlobals, Vignette,
};
use space3d::tasks::{Task, spawn_compute};

/// Everything generated off the frame.
struct Content {
    city: CityMeshes,
    sky: CubemapSource,
}

/// The fountain show: its clock runs on the fixed tick.
struct Show {
    time: f32,
    /// Each jet with its entity and its mirror image's.
    jets: Vec<(Jet, Entity, Entity)>,
    mist: Option<Entity>,
}

struct Demo {
    quality: Option<GraphicsQuality>,
    loading: Option<Task<Content>>,
    camera: Option<Entity>,
    time: f32,
    paused: bool,
    free: bool,
    yaw: f32,
    pitch: f32,
    hud: bool,
    /// A smoothed frame time for the panel.
    frame: f32,
}

fn at_point(p: Vec3) -> Transform {
    Transform::from_xyz(p.x, p.y, p.z)
}

fn build(app: &mut App) {
    let headless = DefaultPlugins::headless_from_env((1920, 1080)).is_some();
    app.add_plugin(
        DefaultPlugins::new()
            .window(WindowPlugin {
                title: "Space3d — Dubai at night".into(),
                canvas_id: Some("space3d".into()),
                ..WindowPlugin::default()
            })
            .without_physics()
            .without_net(),
    );
    add_game(app, headless);
}

/// `DUBAI_START`: seconds into the flight and the show (native only).
fn start_time() -> f32 {
    let text = std::env::var("DUBAI_START").ok();
    text.and_then(|t| t.trim().parse().ok()).unwrap_or(0.0)
}

/// The scene and its systems, without the engine plugins (the tests add them to a headless app).
fn add_game(app: &mut App, headless: bool) {
    app.add_plugin(ParticlesPlugin::default());
    let time = start_time();
    app.insert_resource(Demo {
        quality: None,
        loading: Some(spawn_compute(|| Content {
            city: city::generate(),
            sky: sky::cubemap(512),
        })),
        camera: None,
        time,
        paused: false,
        free: false,
        yaw: 0.0,
        pitch: 0.0,
        hud: !headless && !cfg!(target_arch = "wasm32"),
        frame: 0.0,
    });
    app.insert_resource(Show {
        time,
        jets: Vec::new(),
        mist: None,
    });
    app.insert_resource(ShaderGlobals::default());
    app.add_system(Stage::Startup, setup);
    app.add_system(Stage::PreUpdate, choose_quality);
    app.add_system(Stage::FixedUpdate, play_fountain);
    app.add_system(Stage::Update, spawn_content);
    app.add_system(Stage::Update, controls);
    app.add_system(Stage::Update, drive_camera);
    app.add_ui_system(hud);
}

/// The camera, the moon and the grade.
fn setup(ctx: &mut SystemCtx) {
    ctx.resources.insert(AmbientLight {
        color: Vec3::new(0.45, 0.55, 0.9),
        intensity: 0.05,
    });
    ctx.world.spawn((
        Name("moon".into()),
        Transform::IDENTITY.looking_at(Vec3::new(-0.5, -0.7, -0.35), Vec3::Y),
        DirectionalLight {
            color: Vec3::new(0.55, 0.68, 1.0),
            intensity: 0.10,
        },
    ));
    let post = PostProcess::default()
        .with_tonemapper(Tonemapper::AgX)
        .with_exposure(0.55)
        .with_bloom(Bloom::glow().with_intensity(0.22).with_threshold(0.9, 0.6))
        .with_color_grading(ColorGrading {
            saturation: 1.18,
            contrast: 1.12,
            ..ColorGrading::default()
        })
        .with_vignette(Vignette {
            enabled: true,
            intensity: 0.25,
            ..Vignette::default()
        })
        // No height falloff: the fog must treat the mirrored city under the lake like the real one.
        .with_fog(Fog {
            enabled: true,
            color: sky::HORIZON,
            density: 0.00030,
            height_falloff: 0.0,
            start_distance: 500.0,
            sky_amount: 0.0,
            ..Fog::default()
        })
        .with_fxaa(FxaaQuality::High);
    let (at, target) = flight::sample(ctx.resources.expect::<Demo>().time);
    let camera = ctx.world.spawn((
        Name("camera".into()),
        at_point(at).looking_at(target, Vec3::Y),
        Camera3d::default()
            .with_clear_color(sky::HORIZON.extend(1.0))
            .with_projection(Projection::Perspective {
                fov_y: 54f32.to_radians(),
                near: 1.0,
                far: 8000.0,
            }),
        post,
    ));
    ctx.resources.expect_mut::<Demo>().camera = Some(camera);
}

fn quality_from_env() -> Option<GraphicsQuality> {
    let name = std::env::var("SPACE3D_QUALITY").ok()?;
    GraphicsQuality::ALL
        .into_iter()
        .find(|q| q.name().eq_ignore_ascii_case(name.trim()))
}

fn set_quality(ctx: &mut SystemCtx, q: GraphicsQuality) {
    q.apply(ctx.world, ctx.resources);
    let particles = match ctx.resources.get::<Renderer>() {
        Some(r) => ParticleSettings::for_quality_on(q, r.graphics_caps()),
        None => ParticleSettings::for_quality(q),
    };
    *ctx.resources.expect_mut::<ParticleSettings>() = particles;
    ctx.resources.expect_mut::<Demo>().quality = Some(q);
}

/// Once the renderer exists: the tier for this device.
fn choose_quality(ctx: &mut SystemCtx) {
    if ctx.resources.expect::<Demo>().quality.is_some() {
        return;
    }
    let Some(renderer) = ctx.resources.get::<Renderer>() else {
        return;
    };
    let q = quality_from_env().unwrap_or_else(|| GraphicsQuality::recommended_for(renderer));
    space3d::tracing::info!("dubai_demo: {q} on {}", renderer.capabilities().adapter.name);
    set_quality(ctx, q);
}

/// Upload the meshes and spawn the scene once they are generated.
fn spawn_content(ctx: &mut SystemCtx) {
    let demo = ctx.resources.expect_mut::<Demo>();
    let Some(Content { city, sky }) = demo.loading.as_mut().and_then(Task::poll) else {
        return;
    };
    demo.loading = None;
    let camera = demo.camera;
    let assets = ctx.resources.expect_mut::<RenderAssets>();
    let mut shader = |name: &str, source: &str| {
        let common = include_str!("shaders/common.wgsl");
        assets.add_shader(CustomShader::new(name, format!("{common}\n{source}")))
    };
    let facade = Material::color(Vec4::ONE).with_metallic_roughness(0.0, 0.7);
    let light = Material::unlit(Vec4::ONE);
    let burj = facade
        .clone()
        .with_shader(shader("dubai_burj", include_str!("shaders/burj.wgsl")));
    let towers = facade.with_shader(shader("dubai_tower", include_str!("shaders/tower.wgsl")));
    let glow = light
        .clone()
        .with_shader(shader("dubai_glow", include_str!("shaders/glow.wgsl")));
    let ground = light
        .clone()
        .with_shader(shader("dubai_ground", include_str!("shaders/ground.wgsl")));
    let roads = light
        .clone()
        .with_shader(shader("dubai_road", include_str!("shaders/road.wgsl")));
    // The surface draws before the jets, which stand on it.
    let water = Material {
        render_order: -1,
        ..light
            .with_blend(BlendMode::AlphaBlend)
            .with_shader(shader("dubai_water", include_str!("shaders/water.wgsl")))
    };
    let jet = Material::additive(Vec4::ONE).with_shader(shader("dubai_jet", include_str!("shaders/jet.wgsl")));
    // The jets' reflections lie under the surface and must be there before it.
    let jet_mirror = Material {
        render_order: -2,
        ..jet.clone()
    };
    for (name, mesh, material) in [
        ("burj khalifa", city.burj, &burj),
        ("burj khalifa, mirrored", city.burj_mirror, &burj),
        ("towers", city.towers, &towers),
        ("towers, mirrored", city.towers_mirror, &towers),
        ("lights", city.glow, &glow),
        ("lights, mirrored", city.glow_mirror, &glow),
        ("ground", city.ground, &ground),
        ("roads", city.roads, &roads),
        ("lake", city.water, &water),
    ] {
        let mesh = assets.add_mesh(mesh);
        ctx.world
            .spawn((Name(name.into()), Transform::IDENTITY, Mesh3d(mesh), material.clone()));
    }
    let quad = assets.add_mesh(jet_quad());
    let sky = assets.add_cubemap(sky);
    let mut jets = Vec::new();
    for j in fountain::jets() {
        let mut spawn = |material: &Material| {
            let hidden = at_point(j.at).with_scale(Vec3::splat(0.001));
            ctx.world.spawn((hidden, Mesh3d(quad), material.clone()))
        };
        jets.push((j, spawn(&jet), spawn(&jet_mirror)));
    }
    let mist = ParticleEffect::from_ron(fountain::MIST).and_then(|fx| {
        let effect = ctx.resources.expect_mut::<ParticleEffects>().add(fx)?;
        let mut emitter = ParticleEmitter::new(effect);
        emitter.rate_scale = 0.0;
        let at = Vec3::new(city::LAKE.x, 0.0, city::LAKE.y + 10.0);
        Ok(ctx.world.spawn((Name("mist".into()), at_point(at), emitter)))
    });
    if let Err(e) = &mist {
        space3d::tracing::error!("dubai_demo: the mist effect failed: {e}");
    }
    if let Some(camera) = camera {
        ctx.world.insert_one(camera, Skybox::new(sky)).ok();
    }
    let show = ctx.resources.expect_mut::<Show>();
    show.jets = jets;
    show.mist = mist.ok();
}

/// The quad `jet.wgsl` turns into a column of water, cut so that its reflection can waver.
fn jet_quad() -> MeshData {
    const CUTS: u32 = 10;
    let mut m = MeshData::default();
    for i in 0..=CUTS {
        for x in [-1.0, 1.0] {
            m.positions.push([x, i as f32 / CUTS as f32, 0.0]);
            m.normals.push([0.0, 0.0, 1.0]);
            m.uvs.push([x, i as f32 / CUTS as f32]);
        }
    }
    for i in 0..CUTS {
        let a = i * 2;
        m.indices.extend([a, a + 1, a + 3, a, a + 3, a + 2]);
    }
    m
}

/// Advance the show and pose every jet and its reflection (fixed tick).
fn play_fountain(ctx: &mut SystemCtx) {
    let dt = ctx.time().fixed_delta_secs();
    let show = ctx.resources.expect_mut::<Show>();
    show.time += dt;
    let time = show.time;
    for (jet, real, mirror) in &show.jets {
        let scale = Vec3::new(1.0, fountain::height(jet.group, time).max(0.001), 1.0);
        let lean = fountain::lean(jet, time);
        if let Ok(mut t) = ctx.world.get::<&mut Transform>(*real) {
            t.rotation = lean;
            t.scale = scale;
        }
        if let Ok(mut t) = ctx.world.get::<&mut Transform>(*mirror) {
            // Mirrored in the surface: the axis (x, y, z) becomes (x, −y, z).
            let axis = lean * Vec3::Y;
            t.rotation = Quat::from_rotation_arc(Vec3::Y, axis * Vec3::new(1.0, -1.0, 1.0));
            t.scale = scale;
        }
    }
    let strength = fountain::strength(time);
    if let Some(mist) = show.mist
        && let Ok(mut emitter) = ctx.world.get::<&mut ParticleEmitter>(mist)
    {
        emitter.rate_scale = strength;
    }
    ctx.resources.expect_mut::<ShaderGlobals>().0 = Vec4::new(time, strength, 0.0, 0.0);
}

fn controls(ctx: &mut SystemCtx) {
    let Some(input) = ctx.resources.get::<Input>() else {
        return;
    };
    let [quit, tier, free, pause, hud] = [
        KeyCode::Escape,
        KeyCode::KeyQ,
        KeyCode::KeyF,
        KeyCode::KeyP,
        KeyCode::KeyH,
    ]
    .map(|k| input.just_pressed(k));
    if quit {
        ctx.send(AppExit);
    }
    if tier && let Some(q) = ctx.resources.expect::<Demo>().quality {
        let now = GraphicsQuality::ALL.iter().position(|&t| t == q).unwrap_or(0);
        set_quality(ctx, GraphicsQuality::ALL[(now + 1) % GraphicsQuality::ALL.len()]);
    }
    let d = ctx.resources.expect_mut::<Demo>();
    d.paused ^= pause;
    d.hud ^= hud;
    if free {
        d.free = !d.free;
        if let Some(t) = d.camera.and_then(|c| ctx.world.get::<&Transform>(c).ok()) {
            (d.yaw, d.pitch, _) = t.rotation.to_euler(EulerRot::YXZ);
        }
    }
}

fn drive_camera(ctx: &mut SystemCtx) {
    let dt = ctx.time().delta_secs().min(0.1);
    let (step, look) = match ctx.resources.get::<Input>() {
        Some(input) => {
            let axis = |plus, minus| f32::from(input.pressed(plus)) - f32::from(input.pressed(minus));
            let step = Vec3::new(
                axis(KeyCode::KeyD, KeyCode::KeyA),
                axis(KeyCode::Space, KeyCode::ControlLeft),
                axis(KeyCode::KeyS, KeyCode::KeyW),
            );
            let fast = if input.pressed(KeyCode::ShiftLeft) { 260.0 } else { 60.0 };
            let look = input.mouse_pressed(MouseButton::Right).then(|| input.mouse_delta());
            (step * fast * dt, look.unwrap_or_default())
        }
        None => (Vec3::ZERO, Vec2::ZERO),
    };
    let d = ctx.resources.expect_mut::<Demo>();
    d.frame += (dt - d.frame) * 0.05;
    let Some(mut t) = d.camera.and_then(|c| ctx.world.get::<&mut Transform>(c).ok()) else {
        return;
    };
    if d.free {
        d.yaw -= look.x * 0.003;
        d.pitch = (d.pitch - look.y * 0.003).clamp(-1.5, 1.5);
        let rotation = Quat::from_euler(EulerRot::YXZ, d.yaw, d.pitch, 0.0);
        t.rotation = rotation;
        t.translation += rotation * step.with_y(0.0) + Vec3::Y * step.y;
        t.translation.y = t.translation.y.max(1.7);
    } else {
        if !d.paused {
            d.time += dt;
        }
        let (at, target) = flight::sample(d.time);
        *t = at_point(at).looking_at(target, Vec3::Y);
    }
}

fn hud(ui: &egui::Context, ctx: &mut SystemCtx) {
    let d = ctx.resources.expect::<Demo>();
    if !d.hud {
        return;
    }
    let stats = ctx.resources.get::<RenderStats>().cloned().unwrap_or_default();
    egui::Window::new("Dubai at night")
        .default_pos([12.0, 12.0])
        .resizable(false)
        .show(ui, |ui| {
            let quality = d.quality.map_or("…".into(), |q| q.to_string());
            ui.monospace(format!(
                "{quality}, {:.0} fps, {} draw calls",
                1.0 / d.frame.max(1e-4),
                stats.draw_calls
            ));
            ui.small("F free-fly · WASD + right-drag · P pause · Q quality · H hide");
        });
}

space3d::main!(build);

#[cfg(test)]
mod tests {
    use super::*;

    /// Headless: the city arrives off the frame, every shader compiles and the picture is lit.
    #[test]
    fn dubai_renders_headless() {
        let mut app = App::new();
        app.add_plugin(DefaultPlugins::headless(480, 270));
        if app.resources.get::<Renderer>().is_none() {
            eprintln!("skipping: no GPU adapter");
            return;
        }
        add_game(&mut app, true);
        app.step_ticks(1);
        for _ in 0..10_000 {
            if app.resources.expect::<Demo>().loading.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
            app.step_ticks(1);
        }
        assert!(!app.resources.expect::<Show>().jets.is_empty(), "content arrived");
        app.step_ticks(120);
        let img = render_to_image(&mut app).expect("capture");
        let renderer = app.resources.expect::<Renderer>();
        // A shader that fails to compile falls back to the built-in one without a GPU error.
        for shader in app.world.query_mut::<&Material>().into_iter().filter_map(|m| m.shader) {
            assert_eq!(renderer.shader_error(shader), None);
            assert_eq!(renderer.shader_warning(shader), None, "runs on WebGL2 too");
        }
        assert_eq!(renderer.gpu_error_count(), 0);
        let lit = img.pixels.chunks(4).filter(|p| p[0].max(p[1]).max(p[2]) > 60).count();
        assert!(lit > 3000, "{lit} lit pixels");
        let draws = app.resources.expect::<RenderStats>().draw_calls;
        assert!(draws < 40, "{draws} draw calls");
    }
}
