//! A procedural city at golden hour after rain, built entirely from generated meshes and
//! textures: a grid of blocks with towers, brick and stone buildings and lit windows (base color,
//! normal, packed ORM and emissive maps), wet asphalt with puddles, pavements, street lamps and
//! traffic signals that really light the street (the 16 nearest), cars with headlights and
//! taillights on the lanes, steam, drizzle and mist (`space3d-particles`), a procedural sunset as
//! skybox and image-based light, one shadow-casting sun and a cinematic post stack (AgX, bloom,
//! grading, vignette, film grain, FXAA/MSAA) — under a [`GraphicsQuality`] tier that picks itself
//! for the device (Low on WebGL2) and can be cycled at runtime.
//!
//! ```text
//! cargo run -p city_demo --release
//! SPACE3D_QUALITY=ultra cargo run -p city_demo --release       # force a tier (low|medium|high|ultra)
//! SPACE3D_HEADLESS=1920x1080 SPACE3D_SHOTS=0,20,40 SPACE3D_SHOT_DIR=out \
//!     cargo run -p city_demo --release                         # PNGs of the flythrough at those seconds
//! # web: see src/examples/city_demo/web (`space3d build --target web`, then `space3d serve`)
//! ```
//!
//! Keys: `F` free-fly (WASD move, right mouse drag looks, `Shift` fast, `Space`/`Ctrl` up/down),
//! `P` pause the flythrough, `Q` next quality tier, `H` show/hide the panel, `Esc` quit.
//! The panel starts with motion blur on and depth of field off. Generation runs off the
//! frame (`spawn_compute`) once the tier is known. The city appears when it is done.

#[macro_use]
mod files;

mod city;
mod coachwork;
mod effects;
mod flight;
mod foliage;
mod lod;
mod mesh;
mod pace;
mod people;
mod procgen;
mod props;
mod real;
mod road;
mod traffic;
mod vehicles;

use city::{CityData, LightSpot};
use mesh::MeshBuilder;
use procgen::{Facade, TextureSet};
use space3d::particles::prelude::*;
use space3d::prelude::*;
use space3d::render::InstanceTransform;
use space3d::render::{
    Bloom, ColorGrading, CubemapHandle, DirectionalShadow, DynamicResolution, EnvironmentLight, FilmGrain, Fog,
    FrameSettings, FxaaQuality, GpuTimings, GraphicsQuality, IblSettings, LightingSettings, RayTracing, RenderStats,
    Renderer, RtReflections, ShadingModel, ShadowFit, Ssao, Ssr, Vignette,
};
use space3d::tasks::Task;
use vehicles::Rolling;

/// A tunable number: the environment variable `name` (native only) or `default`.
fn knob(name: &str, default: f32) -> f32 {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(v) = std::env::var(name).ok().and_then(|v| v.trim().parse::<f32>().ok()) {
        return v;
    }
    let _ = name;
    default
}

struct Textures {
    facades: Vec<(Facade, TextureSet)>,
}

struct Rest {
    shop: TextureSet,
    asphalt: TextureSet,
    paint: ImageData,
    paving: TextureSet,
    roof: TextureSet,
    palette: procgen::Palette,
    walls: [Option<(TextureSet, f32)>; 4],
    glow: ImageData,
    leaf: ImageData,
    trunks: [MeshData; 2],
    bark: Option<TextureSet>,
    crowns: [MeshData; 2],
    ripples: Vec<ImageData>,
}

/// The generation tasks and what they have delivered.
#[derive(Default)]
struct Loading {
    sky: Option<Task<real::Sky>>,
    tex_a: Option<Task<Textures>>,
    tex_b: Option<Task<Textures>>,
    rest: Option<Task<Rest>>,
    models: Option<Task<real::Models>>,
    got_models: Option<real::Models>,
    city: Option<Task<CityData>>,
    got_sky: Option<real::Sky>,
    got_a: Option<Textures>,
    got_b: Option<Textures>,
    got_rest: Option<Rest>,
    got_city: Option<CityData>,
}

/// A pedestrian entity and the path it paces.
struct Pedestrian {
    entity: Entity,
    walker: people::Walker,
    /// The baked walk frames of its outfit and the ground distance of one cycle.
    meshes: std::sync::Arc<Vec<MeshHandle>>,
    cycle: f32,
    frame: usize,
}

/// A moving vehicle: its entity and its car in [`traffic::Traffic`].
struct Car {
    entity: Entity,
    reflection: Option<Entity>,
    id: usize,
}

/// Meshes and material handles shared across all traffic with the same paint.
struct VehicleLod {
    far: MeshHandle,
    /// [`Self::far`] with a fifth of its triangles, from [`lod::CARS_DISTANT`] on.
    distant: MeshHandle,
    near: Rolling<MeshHandle>,
    mid: Option<(MeshHandle, usize)>,
    driver: Option<usize>,
    shadow: usize,
}

struct TrafficMaterials {
    amber: Material,
    palette: [Material; 2],
    paint: [Option<[Material; 2]>; 4],
}

impl TrafficMaterials {
    fn finish(&self, mid: Option<(MeshHandle, usize)>, moving: bool) -> &Material {
        let set = mid
            .and_then(|(_, kind)| self.paint[kind].as_ref())
            .unwrap_or(&self.palette);
        &set[usize::from(moving)]
    }
}

struct Slot {
    entity: Entity,
    id: Option<u32>,
    fade: f32,
}

struct Shots {
    times: Vec<f32>,
    index: usize,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    dir: String,
    /// Frames waited since the last capture.
    settle: u32,
    pending: Option<Task<Result<ImageData, space3d::render::RenderError>>>,
}

struct Demo {
    quality: Option<GraphicsQuality>,
    loading: Option<Loading>,
    camera: Option<Entity>,
    sky: Option<CubemapHandle>,
    /// Frames since the city was dressed.
    dressed: u64,
    time: f32,
    paused: bool,
    free: bool,
    yaw: f32,
    pitch: f32,
    pos: Vec3,
    spots: Vec<LightSpot>,
    cars: Vec<Car>,
    vehicle_parts: Vec<Entity>,
    traffic: Option<traffic::Traffic>,
    materials: Option<TrafficMaterials>,
    contact: Option<InstanceBufferHandle>,
    /// Each chunk's signal heads and their reflections, one mesh per signal phase, and the
    /// phase showing.
    signals: Vec<(Entity, [MeshHandle; 5])>,
    signal_phase: usize,
    /// The signal lamps' red positions and whether each faces traffic along Z.
    signals_spots: Vec<(Vec3, bool)>,
    walkers: Vec<Pedestrian>,
    /// The road reflection streaks (street lamps, signs, car lights) and their current strength.
    streaks: Vec<Entity>,
    streak_fade: f32,
    /// The web build fetching its assets, and the tier it will generate for.
    fetching: Option<(std::sync::Arc<files::Progress>, bool, u32)>,
    slots: Vec<Slot>,
    hud: bool,
    shots: Option<Shots>,
    timings: bool,
    /// The rain-ripple normal maps of the puddles and the one showing.
    ripples: Vec<TextureHandle>,
    ripple_frame: usize,
    pace: pace::Pace,
    headless: bool,
}

/// Marks a puddle mesh (its normal map plays the ripple frames).
struct Puddle;

fn build(app: &mut App) {
    let headless = DefaultPlugins::headless_from_env((1920, 1080)).is_some();
    app.add_plugin(
        DefaultPlugins::new()
            .window(WindowPlugin {
                title: "Space3d — city demo".into(),
                canvas_id: Some("space3d".into()),
                ..WindowPlugin::default()
            })
            .without_physics()
            .without_net(),
    );
    add_game(app, headless);
}

fn shots_from_env() -> Option<Shots> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let v = std::env::var("SPACE3D_SHOTS").ok()?;
        let times: Vec<f32> = v.split(',').filter_map(|s| s.trim().parse().ok()).collect();
        if times.is_empty() {
            return None;
        }
        let dir = std::env::var("SPACE3D_SHOT_DIR").unwrap_or_else(|_| ".".into());
        let _ = std::fs::create_dir_all(&dir);
        Some(Shots {
            times,
            index: 0,
            dir,
            settle: 0,
            pending: None,
        })
    }
    #[cfg(target_arch = "wasm32")]
    None
}

/// The scene and its systems, without the engine plugins (the tests add them to a headless
/// app).
fn add_game(app: &mut App, headless: bool) {
    let initial = if cfg!(target_arch = "wasm32") {
        GraphicsQuality::Low
    } else {
        GraphicsQuality::High
    };
    app.add_plugin(ParticlesPlugin::with_settings(ParticleSettings::for_quality(initial)));
    app.insert_resource(Demo {
        quality: None,
        loading: None,
        camera: None,
        sky: None,
        dressed: 0,
        time: knob("CITY_START", 0.0),
        paused: false,
        free: false,
        yaw: 0.0,
        pitch: 0.0,
        pos: Vec3::ZERO,
        spots: Vec::new(),
        cars: Vec::new(),
        vehicle_parts: Vec::new(),
        traffic: None,
        materials: None,
        contact: None,
        signals: Vec::new(),
        signal_phase: usize::MAX,
        signals_spots: Vec::new(),
        fetching: None,
        walkers: Vec::new(),
        streaks: Vec::new(),
        streak_fade: 1.0,
        slots: Vec::new(),
        hud: !headless && !cfg!(target_arch = "wasm32"),
        shots: shots_from_env(),
        timings: knob("CITY_REPORT", 0.0) > 0.5,
        ripples: Vec::new(),
        ripple_frame: 0,
        pace: if headless || shots_from_env().is_some() || quality_from_env().is_some() {
            pace::Pace::default()
        } else {
            pace::Pace::new()
        },
        headless,
    });
    app.add_system(Stage::Startup, setup);
    app.add_system(Stage::PreUpdate, choose_quality);
    app.add_system(Stage::Update, load_content);
    app.add_system(Stage::Update, keep_pace);
    app.add_system(Stage::Update, controls);
    app.add_system(Stage::Update, drive_camera);
    app.add_system(Stage::Update, traffic);
    app.add_system(Stage::Update, pedestrians);
    app.add_system(Stage::Update, ripples);
    app.add_system(Stage::PostUpdate, lod::squares);
    app.add_system(Stage::PostUpdate, street_lights);
    app.add_system(Stage::Last, screenshots);
    app.add_system(Stage::Last, report);
    app.add_ui_system(hud);
}

fn quality_from_env() -> Option<GraphicsQuality> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let v = std::env::var("SPACE3D_QUALITY").ok()?;
        GraphicsQuality::ALL
            .into_iter()
            .find(|q| q.name().eq_ignore_ascii_case(v.trim()))
    }
    #[cfg(target_arch = "wasm32")]
    None
}

fn set_quality(ctx: &mut SystemCtx, q: GraphicsQuality) {
    q.apply(ctx.world, ctx.resources);
    let particles = match ctx.resources.get::<Renderer>() {
        Some(r) => ParticleSettings::for_quality_on(q, r.graphics_caps()),
        None => ParticleSettings::for_quality(q),
    };
    *ctx.resources.expect_mut::<ParticleSettings>() = particles;
    // Low: shadows near the camera only (the far ones cost another pass over most of the city) and
    // fewer pixels than the tier's own 0.75, for integrated GPUs.
    let low = q == GraphicsQuality::Low;
    if low {
        ctx.resources.expect_mut::<FrameSettings>().render_scale = 0.6;
    }
    // In a large window Low goes down to 0.43 while it is under 30 frames a second. Not for
    // pictures: they must not depend on the frame rate.
    let d = ctx.resources.expect::<Demo>();
    let live = !d.headless && d.shots.is_none();
    let mut resolution = DynamicResolution::default();
    if low && live {
        resolution = DynamicResolution::on(30.0);
        resolution.min_scale = 0.72;
    }
    *ctx.resources.expect_mut::<DynamicResolution>() = resolution;
    let reach = knob("CITY_SHADOW_DISTANCE", if low { 120.0 } else { 360.0 });
    for shadow in ctx.world.query_mut::<&mut DirectionalShadow>() {
        if let ShadowFit::Camera { max_distance, .. } = &mut shadow.fit {
            *max_distance = reach;
        }
    }
    ctx.resources.expect_mut::<Demo>().quality = Some(q);
}

/// The camera, the sun and the grade.
fn setup(ctx: &mut SystemCtx) {
    ctx.resources.insert(LightingSettings {
        shading: ShadingModel::Standard,
        ibl: IblSettings {
            bake_passes_per_frame: cfg!(target_arch = "wasm32").then_some(6),
            ..IblSettings::default()
        },
        ..LightingSettings::default()
    });
    ctx.resources.insert(AmbientLight {
        color: Vec3::new(0.62, 0.52, 0.6),
        intensity: knob("CITY_AMBIENT", 0.03),
    });
    let sun_dir = procgen::sun_direction();
    ctx.world.spawn((
        Name("sun".into()),
        Transform::IDENTITY.looking_at(-sun_dir, Vec3::Y),
        DirectionalLight {
            color: Vec3::new(1.0, 0.45, 0.18),
            intensity: knob("CITY_SUN", 5.2),
        },
        DirectionalShadow::new().with_fit(ShadowFit::Camera {
            camera: None,
            max_distance: 360.0,
            receivers: None,
        }),
    ));
    let grade = ColorGrading {
        saturation: knob("CITY_SATURATION", 1.23),
        contrast: knob("CITY_CONTRAST", 1.19),
        temperature: knob("CITY_TEMPERATURE", -0.035),
        tint: knob("CITY_TINT", 0.0),
        gain: Vec3::new(1.0, 1.025, 1.06),
        lift: Vec3::new(0.0, 0.004, 0.009),
        ..ColorGrading::default()
    };
    let post = city_lens()
        .with_tonemapper(Tonemapper::AgX)
        .with_exposure(knob("CITY_EXPOSURE", -0.86))
        .with_bloom(
            Bloom::glow()
                .with_intensity(knob("CITY_BLOOM", 0.32))
                .with_threshold(knob("CITY_BLOOM_THRESHOLD", 1.0), 0.6)
                .with_scatter(0.78),
        )
        .with_color_grading(grade)
        .with_vignette(Vignette {
            enabled: true,
            intensity: 0.3,
            smoothness: 0.55,
            ..Vignette::default()
        })
        .with_film_grain(FilmGrain {
            enabled: true,
            intensity: 0.008,
            ..FilmGrain::default()
        })
        .with_fxaa(FxaaQuality::High);
    // Height fog, SSAO and screen-space reflections (opt-in post effects; the tiers drop them
    // where the device cannot run them).
    let post = if knob("CITY_EFFECTS", 1.0) > 0.5 {
        post.with_fog(Fog {
            enabled: true,
            color: Vec3::new(0.18, 0.295, 0.46),
            density: knob("CITY_FOG", 0.00105),
            height_falloff: 0.012,
            sky_amount: 0.95,
            sky_falloff: 7.0,
            sun_color: Vec3::new(1.0, 0.43, 0.16),
            sun_intensity: knob("CITY_FOG_SUN", 0.86),
            sun_exponent: 19.0,
            ..Fog::default()
        })
        .with_ssao(Ssao::on().with_radius(1.5).with_intensity(1.0))
        .with_ssr(
            Ssr::on()
                .with_distance(120.0)
                .with_max_roughness(0.75)
                .with_blur(1.5, 4.0)
                .with_hdr_boost(1.0)
                .with_denoise(2),
        )
        // Hardware ray tracing where the device has it and the tier allows it (Ultra; High
        // reflections and AO): replaces SSR / SSAO / the shadow-map sun; the effects above stay
        // as the fallback everywhere else. `CITY_RT=0` turns it off for A/B captures.
        .with_ray_tracing(demo_rt())
    } else {
        post
    };
    let (pos, target) = flight::sample(ctx.resources.expect::<Demo>().time);
    let camera = ctx.world.spawn((
        Name("camera".into()),
        Transform::from_xyz(pos.x, pos.y, pos.z).looking_at(target, Vec3::Y),
        Camera3d::default()
            .with_clear_color(Vec4::new(0.01, 0.01, 0.02, 1.0))
            .with_projection(Projection::Perspective {
                fov_y: knob("CITY_FOV", 46.0).to_radians(),
                near: 0.3,
                far: 6000.0,
            }),
        post,
    ));
    // The light pool: the lights the street lights and cars hand to the 16 nearest.
    let mut slots = Vec::new();
    for _ in 0..18 {
        let entity = ctx.world.spawn((
            Transform::from_xyz(0.0, -500.0, 0.0),
            PointLight {
                color: Vec3::ONE,
                intensity: 0.0,
                range: 1.0,
            },
        ));
        slots.push(Slot {
            entity,
            id: None,
            fade: 0.0,
        });
    }
    let d = ctx.resources.expect_mut::<Demo>();
    d.camera = Some(camera);
    d.pos = pos;
    d.slots = slots;
}

/// The ray-tracing settings: traced reflections and sun shadows (soft, with the engine's
/// `min_light` floor); traced AO stays off by default because it still blackens the pedestrians
/// (SSAO covers it). Each effect can be switched (`CITY_RT_SHADOWS`, `CITY_RT_AO`, `CITY_RT_REFL`
/// = 0/1) and tuned for A/B captures; `CITY_RT=0` turns all of it off. The tiers keep it cheap
/// on their own: High has no traced shadows, Low and Medium none at all.
fn demo_rt() -> RayTracing {
    if knob("CITY_RT", 1.0) < 0.5 {
        return RayTracing::default();
    }
    let mut rt = RayTracing::on();
    rt.reflections = RtReflections::on()
        .with_max_roughness(knob("CITY_RT_ROUGH", 0.5))
        .with_hdr_boost(1.5)
        .with_distance(500.0)
        .with_samples(knob("CITY_RT_SAMPLES", 1.0) as u32);
    rt.reflections.denoise = knob("CITY_RT_DENOISE", 2.0) as u32;
    rt.reflections.enabled = knob("CITY_RT_REFL", 1.0) > 0.5;
    rt.shadows.enabled = knob("CITY_RT_SHADOWS", 1.0) > 0.5;
    rt.shadows.strength = knob("CITY_RT_SHADOW_STRENGTH", 1.0);
    rt.ao.enabled = knob("CITY_RT_AO", 0.0) > 0.5;
    rt
}

/// Once the renderer exists: pick the tier and start generating.
fn choose_quality(ctx: &mut SystemCtx) {
    if ctx.resources.expect::<Demo>().quality.is_some() {
        return;
    }
    let Some(renderer) = ctx.resources.get::<Renderer>() else {
        return;
    };
    let q = quality_from_env().unwrap_or_else(|| GraphicsQuality::recommended_for(renderer));
    println!(
        "city_demo: {} on {} ({:?}); keys: F free-fly, P pause, Q tier, H panel",
        q,
        renderer.capabilities().adapter.name,
        renderer.capabilities().adapter.backend
    );
    set_quality(ctx, q);
    let low = q == GraphicsQuality::Low;
    let face = match q {
        GraphicsQuality::Low => 512,
        GraphicsQuality::Medium => 768,
        _ => 1024,
    };
    let tier = match q {
        GraphicsQuality::Low => 0,
        GraphicsQuality::Medium => 1,
        _ => 2,
    };
    match files::start(tier) {
        Some(progress) => ctx.resources.expect_mut::<Demo>().fetching = Some((progress, low, face)),
        None => start_generation(ctx, low, face),
    }
}

/// Once the city is there: a tier down while it runs too slowly.
fn keep_pace(ctx: &mut SystemCtx) {
    let dt = ctx.time().delta_secs();
    let d = ctx.resources.expect_mut::<Demo>();
    if d.sky.is_none() || !d.pace.frame(dt) {
        return;
    }
    let lower = match d.quality {
        Some(GraphicsQuality::Ultra) => GraphicsQuality::High,
        Some(GraphicsQuality::High) => GraphicsQuality::Medium,
        Some(GraphicsQuality::Medium) => GraphicsQuality::Low,
        _ => {
            d.pace.on = false;
            return;
        }
    };
    println!("city_demo: too slow, quality: {lower}");
    set_quality(ctx, lower);
}

/// The assets are in (or embedded): generate the city off the frame.
fn start_generation(ctx: &mut SystemCtx, low: bool, face: u32) {
    let facades = |kinds: [Facade; 2]| Textures {
        facades: kinds
            .into_iter()
            .map(|k| (k, procgen::facade_textures(k, 11 + k as u32 * 100)))
            .collect(),
    };
    let loading = Loading {
        sky: Some(space3d::tasks::spawn_compute(move || {
            real::sky(low, face).unwrap_or_else(|| real::Sky {
                source: procgen::sky_cubemap(face),
                sun: None,
            })
        })),
        tex_a: Some(space3d::tasks::spawn_compute(move || {
            facades([Facade::Concrete, Facade::Brick])
        })),
        tex_b: Some(space3d::tasks::spawn_compute(move || {
            facades([Facade::Glass, Facade::Stone])
        })),
        models: Some(space3d::tasks::spawn_compute(real::models)),
        rest: Some(space3d::tasks::spawn_compute(move || Rest {
            shop: procgen::shop_textures(5),
            paint: procgen::lane_paint(),
            asphalt: road::weather(real::asphalt(low).unwrap_or_else(|| procgen::asphalt_textures(21))),
            paving: if knob("CITY_PROCEDURAL_PAVING", 0.) > 0. {
                procgen::paving_textures(33)
            } else {
                real::paving(low).unwrap_or_else(|| procgen::paving_textures(33))
            },
            roof: real::roof(low).unwrap_or_else(|| procgen::roof_textures(44)),
            palette: procgen::palette(),
            walls: [
                real::wall(Facade::Concrete, low),
                real::wall(Facade::Brick, low),
                None,
                real::wall(Facade::Stone, low),
            ],
            glow: procgen::glow_texture(),
            leaf: foliage::jacaranda(),
            trunks: [foliage::trunk(), foliage::trunk_far()],
            bark: real::bark(low),
            crowns: [foliage::crown(), foliage::crown_far()],
            ripples: foliage::ripple_frames(24, if low { 192 } else { 384 }),
        })),
        city: Some(space3d::tasks::spawn_compute(city::generate)),
        ..Loading::default()
    };
    ctx.resources.expect_mut::<Demo>().loading = Some(loading);
}

macro_rules! poll_into {
    ($l:expr, $task:ident, $got:ident) => {
        if let Some(r) = $l.$task.as_mut().and_then(Task::poll) {
            $l.$task = None;
            $l.$got = Some(r);
        }
    };
}

fn load_content(ctx: &mut SystemCtx) {
    let d = ctx.resources.expect_mut::<Demo>();
    if d.fetching.as_ref().is_some_and(|(p, ..)| p.finished()) {
        let (_, low, face) = d.fetching.take().unwrap();
        start_generation(ctx, low, face);
        return;
    }
    d.dressed += u64::from(d.sky.is_some());
    let Some(l) = d.loading.as_mut() else {
        return;
    };
    poll_into!(l, sky, got_sky);
    poll_into!(l, tex_a, got_a);
    poll_into!(l, tex_b, got_b);
    poll_into!(l, rest, got_rest);
    poll_into!(l, models, got_models);
    poll_into!(l, city, got_city);
    if l.got_sky.is_some()
        && l.got_a.is_some()
        && l.got_b.is_some()
        && l.got_rest.is_some()
        && l.got_models.is_some()
        && l.got_city.is_some()
    {
        let l = d.loading.take().unwrap();
        dress(ctx, l);
    }
}

struct Maps {
    base: TextureHandle,
    normal: TextureHandle,
    orm: TextureHandle,
    emissive: TextureHandle,
}

fn upload(assets: &mut RenderAssets, t: TextureSet) -> Maps {
    Maps {
        base: assets.add_image(t.base),
        normal: assets.add_image_linear(t.normal),
        orm: assets.add_image_linear(t.orm),
        emissive: assets.add_image(t.emissive),
    }
}

fn lit_material(m: &Maps, emissive: f32) -> Material {
    Material::color(Vec4::ONE)
        .with_texture(m.base)
        .with_normal_map(m.normal, 1.0)
        .with_orm_map(m.orm)
        .with_metallic_roughness(1.0, 1.0)
        .with_emissive_map(m.emissive, Vec3::splat(emissive))
}

fn spawn_mesh(world: &mut World, assets: &mut RenderAssets, data: MeshData, material: &Material) {
    if data.indices.is_empty() {
        return;
    }
    let h = assets.add_mesh(data);
    world.spawn((Transform::IDENTITY, Mesh3d(h), material.clone()));
}

mod animation;
mod assembly;
use animation::{pedestrians, ripples, street_lights, traffic};
use assembly::dress;
/// Steam is kept off the flythrough: no source within 18 m of the camera path.
fn far_from_path(p: Vec3) -> bool {
    let mut t = 0.0;
    while t < flight::duration() {
        if flight::sample(t).0.distance(p) < 18.0 {
            return false;
        }
        t += 0.5;
    }
    true
}

/// `CITY_REPORT=1`: frame rate and GPU time once a second on stdout.
fn report(ctx: &mut SystemCtx) {
    if knob("CITY_REPORT", 0.0) < 0.5 {
        return;
    }
    let now = ctx.time().elapsed_secs();
    let (frames, since) = {
        static STATE: std::sync::Mutex<(u64, f64)> = std::sync::Mutex::new((0, 0.0));
        let mut s = STATE.lock().unwrap();
        s.0 += 1;
        if now - s.1 < 2.0 {
            return;
        }
        let r = (s.0, now - s.1);
        *s = (0, now);
        r
    };
    let gpu = ctx.resources.get::<GpuTimings>().map(|t| t.total_ms).unwrap_or(0.0);
    let d = ctx.resources.expect::<Demo>();
    println!(
        "fps {:.1} ({:.2} ms/frame), GPU scopes {:.2} ms, t={:.0}s, quality {}",
        frames as f64 / since,
        since * 1000.0 / frames as f64,
        gpu,
        d.time,
        d.quality.map_or("?".into(), |q| q.to_string())
    );
}

fn controls(ctx: &mut SystemCtx) {
    let Some(input) = ctx.resources.get::<Input>() else {
        return;
    };
    let (quit, tier, free, pause, hud, timings) = (
        input.just_pressed(KeyCode::Escape),
        input.just_pressed(KeyCode::KeyQ),
        input.just_pressed(KeyCode::KeyF),
        input.just_pressed(KeyCode::KeyP),
        input.just_pressed(KeyCode::KeyH),
        input.just_pressed(KeyCode::KeyG),
    );
    if quit {
        ctx.send(AppExit);
    }
    if tier && let Some(q) = ctx.resources.expect::<Demo>().quality {
        let next = GraphicsQuality::ALL[(GraphicsQuality::ALL.iter().position(|&t| t == q).unwrap_or(0) + 1) % 4];
        println!("quality: {next}");
        ctx.resources.expect_mut::<Demo>().pace.on = false;
        set_quality(ctx, next);
    }
    let cam = ctx.resources.expect::<Demo>().camera;
    let pose = cam.and_then(|c| ctx.world.get::<&Transform>(c).ok().map(|t| (t.translation, t.rotation)));
    let d = ctx.resources.expect_mut::<Demo>();
    d.paused ^= pause;
    d.hud ^= hud;
    d.timings ^= timings;
    if free {
        d.free = !d.free;
        if d.free
            && let Some((p, r)) = pose
        {
            let (yaw, pitch, _) = r.to_euler(EulerRot::YXZ);
            d.pos = p;
            d.yaw = yaw;
            d.pitch = pitch;
        }
    }
    let on = d.timings;
    ctx.resources.expect_mut::<FrameSettings>().gpu_timing = on;
}

/// `CITY_CAM="x,y,z,tx,ty,tz"` (native): a fixed camera for close-up captures.
fn cam_override() -> Option<(Vec3, Vec3)> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let v: Vec<f32> = std::env::var("CITY_CAM")
            .ok()?
            .split(',')
            .filter_map(|s| s.trim().parse().ok())
            .collect();
        (v.len() == 6).then(|| (Vec3::new(v[0], v[1], v[2]), Vec3::new(v[3], v[4], v[5])))
    }
    #[cfg(target_arch = "wasm32")]
    None
}

/// The flythrough or the free camera.
fn drive_camera(ctx: &mut SystemCtx) {
    let dt = (ctx.time().delta_secs()).min(0.1);
    let (fwd, back, left, right, up, down, fast, look, mouse) = {
        let Some(input) = ctx.resources.get::<Input>() else {
            return;
        };
        (
            input.pressed(KeyCode::KeyW),
            input.pressed(KeyCode::KeyS),
            input.pressed(KeyCode::KeyA),
            input.pressed(KeyCode::KeyD),
            input.pressed(KeyCode::Space),
            input.pressed(KeyCode::ControlLeft),
            input.pressed(KeyCode::ShiftLeft),
            input.mouse_pressed(MouseButton::Right),
            input.mouse_delta(),
        )
    };
    let d = ctx.resources.expect_mut::<Demo>();
    let Some(cam) = d.camera else {
        return;
    };
    // `CITY_LIVE=1`: the flythrough runs in real time while shots are taken (the shot times
    // are only file labels), to judge temporal effects on a moving camera.
    let live = knob("CITY_LIVE", 0.0) > 0.5;
    let shot_time = if live {
        None
    } else {
        d.shots.as_ref().and_then(|s| s.times.get(s.index).copied())
    };
    if let Some(t) = shot_time {
        d.time = t;
    } else if !d.paused {
        d.time += dt;
    }
    let transform = if d.free && shot_time.is_none() {
        if look {
            d.yaw -= mouse.x * 0.003;
            d.pitch = (d.pitch - mouse.y * 0.003).clamp(-1.5, 1.5);
        }
        let rot = Quat::from_euler(EulerRot::YXZ, d.yaw, d.pitch, 0.0);
        let mut v = Vec3::ZERO;
        v += rot * Vec3::NEG_Z * (i32::from(fwd) - i32::from(back)) as f32;
        v += rot * Vec3::X * (i32::from(right) - i32::from(left)) as f32;
        v += Vec3::Y * (i32::from(up) - i32::from(down)) as f32;
        let speed = if fast { 120.0 } else { 25.0 };
        d.pos += v.normalize_or_zero() * speed * dt;
        d.pos.y = d.pos.y.max(0.6);
        Transform::from_xyz(d.pos.x, d.pos.y, d.pos.z).with_rotation(rot)
    } else {
        // `CITY_FOLLOW=1`: the camera walks beside the first walker; `=2`: the first one under
        // an umbrella
        let follow = match knob("CITY_FOLLOW", 0.0).round() as i32 {
            1 => d.walkers.first(),
            2 => d
                .walkers
                .iter()
                .find(|w| people::outfit(w.walker.outfit).umbrella.is_some()),
            _ => None,
        }
        .map(|w| {
            let (pos, yaw, _) = people::pose(&w.walker, d.time, w.cycle);
            let side = Vec3::new(yaw.cos(), 0.0, -yaw.sin());
            (pos + side * 2.6 + Vec3::Y * 0.9, pos + Vec3::Y * 0.9)
        });
        let (p, t) = follow.or_else(cam_override).unwrap_or_else(|| flight::sample(d.time));
        // a touch of handheld drift
        let s = if shot_time.is_some() { 0.0 } else { d.time };
        let sway = Vec3::new((s * 0.7).sin() * 0.08, (s * 0.9).sin() * 0.05, (s * 0.53).cos() * 0.06);
        Transform::from_xyz(p.x + sway.x, p.y + sway.y, p.z + sway.z).looking_at(t, Vec3::Y)
    };
    // A light's long reflection on a wet road is seen from near the ground only: fade the
    // streaks out between 6 m and 20 m of camera height (from above they read as painted lines).
    let fade = ((20.0 - transform.translation.y) / 14.0).clamp(0.0, 1.0);
    if (fade - d.streak_fade).abs() > 0.01 || (fade == 0.0) != (d.streak_fade == 0.0) {
        d.streak_fade = fade;
        for &e in &d.streaks {
            if let Ok(mut m) = ctx.world.get::<&mut Material>(e) {
                m.base_color = Vec4::new(fade, fade, fade, 1.0);
            }
        }
    }
    if let Ok(mut t) = ctx.world.get::<&mut Transform>(cam) {
        *t = transform;
    }
}

/// Headless: capture the requested flythrough times, one PNG each, then exit.
fn screenshots(ctx: &mut SystemCtx) {
    let d = ctx.resources.expect_mut::<Demo>();
    let ready = d.sky.is_some() && d.dressed > 90;
    let Some(shots) = d.shots.as_mut() else {
        return;
    };
    if !ready {
        return;
    }
    if shots.pending.is_none() {
        if shots.settle < if knob("CITY_LIVE", 0.0) > 0.5 { 4 } else { 45 } {
            shots.settle += 1;
            return;
        }
        if let Some(renderer) = ctx.resources.get_mut::<Renderer>() {
            let task = renderer.capture();
            ctx.resources.expect_mut::<Demo>().shots.as_mut().unwrap().pending = Some(task);
        }
        return;
    }
    let Some(result) = shots.pending.as_mut().and_then(Task::poll) else {
        return;
    };
    shots.pending = None;
    #[cfg(not(target_arch = "wasm32"))]
    {
        let t = shots.times[shots.index];
        let path = format!("{}/city_t{:04}.png", shots.dir, (t * 10.0).round() as i32);
        match result {
            Ok(image) => match space3d::test::save_png(&path, &image) {
                Ok(()) => println!("wrote {path} ({} × {})", image.width, image.height),
                Err(e) => eprintln!("could not write {path}: {e}"),
            },
            Err(e) => eprintln!("capture failed: {e}"),
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = result;
    shots.index += 1;
    shots.settle = 0;
    if shots.index >= shots.times.len() {
        ctx.send(AppExit);
    }
}

const SHUTTER: f32 = 0.5;
const FOCUS: f32 = 20.0;

fn city_lens() -> PostProcess {
    PostProcess::default()
        .with_motion_blur(knob("CITY_SHUTTER", SHUTTER))
        .with_depth_of_field(knob("CITY_FOCUS", FOCUS), knob("CITY_DEFOCUS", 0.0))
}

fn lens_controls(ui: &mut egui::Ui, post: &mut PostProcess) -> [egui::Response; 2] {
    // Restore a capture override when switching back on, even after cycling quality.
    let mut toggle = |label: &str, value: &mut f32, key: &str, fallback: f32| {
        let mut on = *value > 0.0;
        let response = ui.checkbox(&mut on, label);
        if response.changed() {
            let configured = knob(key, fallback);
            *value = if !on {
                0.0
            } else if configured > 0.0 {
                configured
            } else {
                fallback
            };
        }
        response
    };
    let motion = toggle("Motion blur", &mut post.motion_blur, "CITY_SHUTTER", SHUTTER);
    let focus = toggle("Depth of field", &mut post.defocus_radius, "CITY_DEFOCUS", 4.0);
    if focus.changed() && post.focus_distance <= 0.0 {
        post.focus_distance = FOCUS;
    }
    [motion, focus]
}

fn hud(ui: &egui::Context, ctx: &mut SystemCtx) {
    let d = ctx.resources.expect::<Demo>();
    // until the city is up: what it is waiting for (shown even with the panel hidden)
    if d.sky.is_none() && !d.paused {
        let what = match &d.fetching {
            Some((p, ..)) => format!("Loading the city: fetching assets, {}", p.text()),
            None if d.quality.is_some() => "Loading the city: generating…".to_string(),
            None => "Loading the city…".to_string(),
        };
        // A fixed-width card: the text never wraps into a narrow column (the area otherwise
        // sizes itself from the first, empty frame).
        egui::Area::new(egui::Id::unique("city_loading"))
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ui, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_min_width(620.0);
                    ui.vertical_centered(|ui| {
                        ui.add(
                            egui::Label::new(egui::RichText::new(what).heading()).wrap_mode(egui::TextWrapMode::Extend),
                        );
                    });
                });
            });
    }
    if !d.hud {
        return;
    }
    let stats = ctx.resources.get::<RenderStats>().cloned().unwrap_or_default();
    let particles = ctx.resources.get::<ParticleStats>().cloned().unwrap_or_default();
    let gpu = ctx.resources.get::<GpuTimings>().map(|t| t.total_ms).unwrap_or(0.0);
    let fps = 1.0 / ctx.time().delta_secs().max(1e-6);
    egui::Window::new("City")
        .default_pos([12.0, 12.0])
        .resizable(false)
        .show(ui, |ui| {
            egui::Grid::new("city_stats").num_columns(2).show(ui, |ui| {
                let mut row = |k: &str, v: String| {
                    ui.label(k);
                    ui.monospace(v);
                    ui.end_row();
                };
                row("quality", d.quality.map_or("…".into(), |q| q.to_string()));
                row("fps", format!("{fps:.0}"));
                if d.timings {
                    row("GPU scopes", format!("{gpu:.2} ms"));
                }
                row(
                    "city",
                    match (&d.fetching, d.sky.is_some()) {
                        (Some((p, ..)), _) => format!("fetching {}", p.text()),
                        (None, true) => "ready".into(),
                        _ => "generating…".into(),
                    },
                );
                row(
                    "camera",
                    if d.free {
                        "free-fly".into()
                    } else {
                        format!("flythrough {:.0} s", d.time)
                    },
                );
                row(
                    "draw calls",
                    format!("{} + {} particles", stats.draw_calls, particles.draw_calls),
                );
                row("particles", format!("{}", particles.alive));
            });
            if let Some(camera) = d.camera
                && let Ok(post) = ctx.world.query_one_mut::<&mut PostProcess>(camera)
            {
                ui.separator();
                ui.horizontal(|ui| lens_controls(ui, post));
            }
            ui.small("F free-fly · WASD + right-drag · P pause · Q quality · G timings · H hide");
        });
}

space3d::main!(build);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lens_switches_are_independent() {
        let mut post = city_lens();
        assert_eq!((post.motion_blur, post.defocus_radius), (SHUTTER, 0.0));
        let ctx = egui::Context::default();
        let mut frame = |events| {
            let mut centers = [egui::Pos2::ZERO; 2];
            let mut output = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    centers = lens_controls(ui, &mut post).map(|r| r.rect.center());
                },
            );
            output.textures_delta.clear();
            (centers, post.motion_blur, post.defocus_radius)
        };
        let (points, ..) = frame(vec![]);
        for (index, shutter, radius) in [(1, SHUTTER, 4.0), (0, 0.0, 4.0), (1, 0.0, 0.0), (0, SHUTTER, 0.0)] {
            let pos = points[index];
            let button = |pressed| egui::Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: egui::Modifiers::NONE,
            };
            frame(vec![egui::Event::PointerMoved(pos), button(true)]);
            let (_, motion, defocus) = frame(vec![button(false)]);
            assert_eq!((motion, defocus), (shutter, radius));
        }
    }

    /// Headless: the tier is chosen, the city arrives off the frame and renders without GPU
    /// errors, with lit pixels.
    #[test]
    fn city_renders_headless() {
        let mut app = App::new();
        app.add_plugin(DefaultPlugins::headless(480, 270));
        if app.resources.get::<Renderer>().is_none() {
            eprintln!("skipping: no GPU adapter");
            return;
        }
        add_game(&mut app, true);
        app.step_ticks(1);
        for _ in 0..30_000 {
            if app.resources.expect::<Demo>().sky.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
            app.step_ticks(1);
        }
        assert!(app.resources.expect::<Demo>().sky.is_some(), "content arrived");
        app.step_ticks(30);
        let img = render_to_image(&mut app).expect("capture");
        // A bad custom shader falls back to the built-in one and can still
        // produce a lit frame without raising a wgpu validation error.
        let renderer = app.resources.expect::<Renderer>();
        for material in app.world.query_mut::<&Material>() {
            if let Some(shader) = material.shader {
                assert_eq!(renderer.shader_error(shader), None);
            }
        }
        assert_eq!(app.resources.expect::<Renderer>().gpu_error_count(), 0);
        let lit = img.pixels.chunks(4).filter(|p| p[0].max(p[1]).max(p[2]) > 60).count();
        assert!(lit > 2000, "{lit} lit pixels");
    }
}
