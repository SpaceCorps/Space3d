//! OVERGROWTH: a first-person shooter in a jungle that has swallowed a city.
//!
//! Procedural plants and ruins use scanned surfaces. `JUNGLE_SHOTS`,
//! `JUNGLE_PLAY_SHOTS`, `JUNGLE_AUTOPLAY` and `JUNGLE_REPORT` drive it without a player; see
//! the README.

mod autoplay;
mod enemies;
mod flora;
mod fx;
mod hud;
mod materials;
mod math;
mod mesh;
mod player;
mod ruins;
mod session;
mod shaders;
mod shots;
mod sky;
mod sound;
mod terrain;
mod textures;
mod volumetric;
mod weapon;
mod world;

use crate::collide::Surface;
use crate::enemies::Horde;
use crate::fx::Fx;
use crate::math::moved_to;
use crate::player::Player;
use crate::session::{Feedback, Intent, Mode, Session};
use crate::sound::{Cue, Sounds};
use jungle_world::collide;
use space3d::audio::Audio;
use space3d::particles::prelude::*;
use space3d::prelude::*;
use space3d::render::{FrameSettings, GraphicsQuality, RenderNodes, Renderer, ShaderGlobals};
use space3d::tasks::Task;
use world::Level;

/// A tunable number: the environment variable `name` (native only) or `default`.
pub fn knob(name: &str, default: f32) -> f32 {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(v) = std::env::var(name).ok().and_then(|v| v.trim().parse::<f32>().ok()) {
        return v;
    }
    let _ = name;
    default
}

/// Radians per count of mouse movement, to start with.
const SENSITIVITY: f32 = 0.0022;

pub struct Game {
    /// The tier in use, once the renderer is there.
    pub quality: Option<GraphicsQuality>,
    /// Forces a tier (tests).
    pub wanted: Option<GraphicsQuality>,
    pub camera: Option<Entity>,
    loading: Option<Task<(world::Content, Sounds)>>,
    shots: Option<shots::Shots>,
    report: Option<shots::Report>,
    pub time: f32,
    /// This frame's mouse movement (the rifle sways with it).
    mouse: Vec2,
    fov: f32,
    focused: bool,
    /// Whether the pointer was captured last frame.
    captured: bool,
    /// Seconds the fight has waited for the pointer.
    without_pointer: f32,
    /// Frames drawn with the renderer up, before the growing starts.
    waited: u8,
    /// Frames still to draw of the standing jungle before a web page is told it is there.
    unveil: u8,
    /// The trigger counts once the mouse was released after a click into the game.
    armed: bool,
}

impl Game {
    /// Whether the camera is held at a viewpoint for a picture.
    pub fn posing(&self) -> bool {
        self.shots.as_ref().is_some_and(|s| s.view().is_some())
    }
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

/// What the tier changes beyond the renderer's own settings: how thick the undergrowth is,
/// the texture size, the sky's resolution and the steps of the light shafts.
fn scale_of(q: GraphicsQuality) -> (f32, u32, u32, f32) {
    match q {
        GraphicsQuality::Low => (0.35, 512, 512, 0.0),
        GraphicsQuality::Medium => (0.65, 1024, 768, 20.0),
        GraphicsQuality::High => (1.0, 1024, 1024, 36.0),
        _ => (1.15, 1024, 1024, 56.0),
    }
}

pub fn set_quality(ctx: &mut SystemCtx, q: GraphicsQuality) {
    q.apply(ctx.world, ctx.resources);
    let particles = match ctx.resources.get::<Renderer>() {
        Some(r) => ParticleSettings::for_quality_on(q, r.graphics_caps()),
        None => ParticleSettings::for_quality(q),
    };
    *ctx.resources.expect_mut::<ParticleSettings>() = particles;
    ctx.resources.expect_mut::<Game>().quality = Some(q);
}

fn setup(ctx: &mut SystemCtx) {
    let camera = world::lights_and_camera(ctx);
    ctx.resources.expect_mut::<Game>().camera = Some(camera);
}

/// Once the renderer exists: pick the tier and start growing the jungle.
fn start(ctx: &mut SystemCtx) {
    let game = ctx.resources.expect_mut::<Game>();
    if game.quality.is_some() || game.camera.is_none() || !ctx.resources.contains::<Renderer>() {
        return;
    }
    // Where there are no threads (a browser), growing stops the page: show the card first.
    let game = ctx.resources.expect_mut::<Game>();
    if game.waited < 3 {
        game.waited += 1;
        return;
    }
    let wanted = game.wanted.or_else(quality_from_env);
    let Some(renderer) = ctx.resources.get::<Renderer>() else {
        return;
    };
    let q = wanted.unwrap_or_else(|| GraphicsQuality::recommended_for(renderer));
    println!(
        "jungle_shooter: {} on {} ({:?})",
        q,
        renderer.capabilities().adapter.name,
        renderer.capabilities().adapter.backend
    );
    set_quality(ctx, q);
    let timing = ctx.resources.expect::<Game>().report.is_some();
    if let Some(frame) = ctx.resources.get_mut::<FrameSettings>() {
        frame.gpu_timing = timing;
    }
    if let Some(nodes) = ctx.resources.get_mut::<RenderNodes>() {
        nodes.insert("jungle/shafts", volumetric::Shafts::default());
    }
    let (density, texture, ..) = scale_of(q);
    ctx.resources.expect_mut::<Game>().loading = Some(spawn_compute(move || {
        (world::generate(density, texture), sound::generate())
    }));
}

/// The player's side of things, once the level stands.
fn deploy(ctx: &mut SystemCtx, camera: Entity, level: &Level, sounds: Sounds) -> Session {
    let fx = Fx::register(ctx.resources.expect_mut::<ParticleEffects>());
    let weapon = weapon::spawn(ctx, camera, &level.materials);
    let horde = Horde::new(ctx.resources.expect_mut::<RenderAssets>(), &level.materials);
    let air = fx.ambience(ctx);
    if let Some(audio) = ctx.resources.get_mut::<Audio>() {
        sounds.start_ambience(audio);
    }
    let autoplay = knob("JUNGLE_AUTOPLAY", 0.0) > 0.5;
    Session {
        mode: if autoplay { Mode::Playing } else { Mode::Title },
        intent: Intent::default(),
        player: Player::new(),
        weapon,
        horde,
        feedback: Feedback::default(),
        fx,
        sounds,
        rng: math::Rng::new(2027),
        sensitivity: SENSITIVITY,
        score: 0,
        kills: 0,
        hud: true,
        autoplay,
        air,
    }
}

fn load(ctx: &mut SystemCtx) {
    let game = ctx.resources.expect_mut::<Game>();
    let Some((content, sounds)) = game.loading.as_mut().and_then(Task::poll) else {
        return;
    };
    game.loading = None;
    game.unveil = 3;
    let camera = game.camera.expect("camera");
    let face = scale_of(game.quality.expect("tier")).2;
    let level = world::spawn(ctx, content, camera, face);
    println!(
        "jungle_shooter: {} plants, {} solids",
        level.instances,
        level.solids.len()
    );
    let session = deploy(ctx, camera, &level, sounds);
    ctx.resources.insert(level);
    ctx.resources.insert(session);
}

/// Whether the pointer really is captured. A browser can take it back (Esc) without telling
/// the page's keys, and may refuse to give it; elsewhere asking for it is enough.
fn is_captured(asked: bool) -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = asked;
        web_sys::window()
            .and_then(|w| w.document())
            .is_some_and(|d| d.pointer_lock_element().is_some())
    }
    #[cfg(not(target_arch = "wasm32"))]
    asked
}

/// A browser may not have handed over the pointer yet, or may have refused it: the fight waits.
fn waiting_for_pointer(s: &Session, captured: bool) -> bool {
    cfg!(target_arch = "wasm32") && s.mode == Mode::Playing && !s.autoplay && !captured
}

/// Keys and mouse into what the player wants.
fn controls(ctx: &mut SystemCtx) {
    let Some(mut s) = ctx.resources.remove::<Session>() else {
        return;
    };
    let (focused, asked) = ctx
        .resources
        .get::<WindowState>()
        .map_or((true, false), |w| (w.focused, w.cursor_grab));
    let grabbed = is_captured(asked);
    let dt = ctx.time().delta_secs();
    let uncaptured = waiting_for_pointer(&s, grabbed);
    let game = ctx.resources.expect_mut::<Game>();
    let lost_focus = std::mem::replace(&mut game.focused, focused) && !focused;
    let lost_capture = std::mem::replace(&mut game.captured, grabbed) && !grabbed;
    game.without_pointer = if uncaptured { game.without_pointer + dt } else { 0.0 };
    // The pointer normally arrives within a few frames of the click: say nothing until then.
    let say_so = game.without_pointer > 0.3;
    let mut armed = game.armed;
    let mut mouse = Vec2::ZERO;
    let mut cycle = false;
    let mut restart = false;
    let mut ask_again = false;
    if let Some(input) = ctx.resources.get::<Input>() {
        let key = |k: KeyCode| input.just_pressed(k);
        if key(KeyCode::KeyH) {
            s.hud = !s.hud;
        }
        cycle = key(KeyCode::KeyQ);
        match s.mode {
            Mode::Title => {
                if input.mouse_just_pressed(MouseButton::Left) || key(KeyCode::Enter) {
                    s.mode = Mode::Playing;
                    armed = false;
                }
            }
            Mode::Playing => {
                if key(KeyCode::Escape) || (lost_focus || lost_capture) && !s.autoplay {
                    s.mode = Mode::Paused;
                }
            }
            Mode::Paused => {
                if key(KeyCode::Escape) {
                    s.mode = Mode::Playing;
                    armed = false;
                }
            }
            Mode::Dead => restart = key(KeyCode::KeyR),
        }
        if s.mode == Mode::Playing && !s.autoplay {
            let axis = |less: KeyCode, more: KeyCode| {
                f32::from(u8::from(input.pressed(more))) - f32::from(u8::from(input.pressed(less)))
            };
            s.intent.movement = Vec2::new(axis(KeyCode::KeyA, KeyCode::KeyD), axis(KeyCode::KeyS, KeyCode::KeyW));
            s.intent.sprint = input.pressed(KeyCode::ShiftLeft) || input.pressed(KeyCode::ShiftRight);
            // In a browser Ctrl with W closes the tab, so there C alone crouches.
            let ctrl = cfg!(not(target_arch = "wasm32")) && input.pressed(KeyCode::ControlLeft);
            s.intent.crouch = input.pressed(KeyCode::KeyC) || ctrl;
            // Taps are kept until a fixed step has seen them.
            s.intent.jump |= key(KeyCode::Space);
            s.intent.reload |= key(KeyCode::KeyR);
            s.intent.grenade |= key(KeyCode::KeyG);
            armed |= !input.mouse_pressed(MouseButton::Left);
            s.intent.fire = armed && input.mouse_pressed(MouseButton::Left);
            s.intent.aim = input.mouse_pressed(MouseButton::Right);
            if grabbed {
                mouse = input.mouse_delta();
                let k = s.sensitivity * (1.0 - s.weapon.aim * 0.4);
                s.player.yaw -= mouse.x * k;
                s.player.pitch = (s.player.pitch - mouse.y * k).clamp(-1.5, 1.5);
            } else if uncaptured {
                // A click asks for the pointer again, and does not fire.
                if say_so {
                    s.feedback.say("Click to look around", 0.4);
                }
                if input.mouse_just_pressed(MouseButton::Left) {
                    ask_again = true;
                    armed = false;
                }
                // Nothing is kept for later while the fight waits.
                s.intent = Intent::default();
            }
        }
    }
    if restart {
        s.restart(ctx);
    }
    let grab = s.mode == Mode::Playing && !s.autoplay;
    if let Some(window) = ctx.resources.get_mut::<WindowState>() {
        // Asking again takes letting go for one frame.
        window.cursor_grab = grab && !ask_again;
        window.cursor_visible = !grab;
    }
    let game = ctx.resources.expect_mut::<Game>();
    game.armed = armed;
    game.mouse = mouse;
    if cycle && let Some(q) = game.quality {
        let all = GraphicsQuality::ALL;
        let next = all[(all.iter().position(|&a| a == q).unwrap_or(0) + 1) % all.len()];
        set_quality(ctx, next);
        s.feedback.say(format!("Graphics: {next}"), 2.0);
    }
    ctx.resources.insert(s);
}

/// One fixed step of the game.
fn simulate(ctx: &mut SystemCtx) {
    let Some(mut s) = ctx.resources.remove::<Session>() else {
        return;
    };
    let Some(level) = ctx.resources.remove::<Level>() else {
        ctx.resources.insert(s);
        return;
    };
    let waiting = waiting_for_pointer(&s, ctx.resources.expect::<Game>().captured);
    if s.mode == Mode::Playing && !waiting {
        let dt = ctx.time().fixed_delta_secs();
        let time = ctx.resources.expect::<Game>().time;
        if s.autoplay {
            autoplay::drive(&mut s, &level, time, dt);
        }
        let intent = s.intent;
        let steps = s.player.step(dt, &intent, &level.solids);
        if steps.footfall || steps.landed {
            let wet = s.player.surface == Surface::Water;
            let volume = if steps.landed || s.player.sprinting { 0.4 } else { 0.22 };
            s.sound(ctx, Cue::Step, volume);
            if wet {
                let splash = s.fx.impact(Surface::Water);
                ctx.spawn_effect(splash, EffectSpawn::at(s.player.feet).scale(0.7));
            }
        }
        let view = s.player.camera(1.0, time, s.weapon.climb);
        weapon::step(&mut s, &level, ctx, &view, dt);
        enemies::step(&mut s, &level, ctx, dt);
        s.intent.jump = false;
        s.intent.reload = false;
        s.intent.grenade = false;
    }
    ctx.resources.insert(level);
    ctx.resources.insert(s);
}

/// What this frame shows of the game: the view, the rifle, the machines, the air.
fn present(ctx: &mut SystemCtx) {
    let Some(mut s) = ctx.resources.remove::<Session>() else {
        return;
    };
    let playing = s.mode == Mode::Playing && !waiting_for_pointer(&s, ctx.resources.expect::<Game>().captured);
    let dt = ctx.time().delta_secs();
    let alpha = if playing { ctx.time().alpha } else { 1.0 };
    let game = ctx.resources.expect_mut::<Game>();
    let posing = game.posing();
    let (time, mouse, camera) = (game.time, game.mouse, game.camera);
    let wanted_fov = match s.mode {
        _ if posing => 68.0,
        Mode::Title => 62.0,
        _ => 68.0 + if s.player.sprinting { 7.0 } else { 0.0 } - 22.0 * s.weapon.aim,
    };
    game.fov += (wanted_fov - game.fov) * (dt * 10.0).min(1.0);
    let fov = game.fov;
    let Some(camera) = camera else {
        ctx.resources.insert(s);
        return;
    };

    let view = if s.mode == Mode::Title {
        // A slow look around from the landing site.
        let eye = Vec3::new((time * 0.07).sin() * 0.9, 1.68 + (time * 0.11).sin() * 0.12, 52.0);
        let target = Vec3::new((time * 0.05).sin() * 5.0, 6.0, -40.0);
        moved_to(eye).looking_at(target, Vec3::Y)
    } else {
        s.player.camera(alpha, time, s.weapon.climb)
    };
    if !posing {
        if let Ok(mut transform) = ctx.world.get::<&mut Transform>(camera) {
            *transform = view;
        }
        for (emitter, ahead) in s.air.into_iter().zip([7.0, 9.0]) {
            let at = view.translation + (view.rotation * Vec3::NEG_Z).with_y(0.0).normalize_or_zero() * ahead;
            if let Ok(mut transform) = ctx.world.get::<&mut Transform>(emitter) {
                transform.translation = at;
            }
        }
    }
    if let Ok(mut c) = ctx.world.get::<&mut Camera3d>(camera)
        && let Projection::Perspective { fov_y, .. } = &mut c.projection
    {
        *fov_y = fov.to_radians();
    }
    let armed = !posing && s.mode != Mode::Title && s.mode != Mode::Dead;
    let (gait, stride, sprinting) = (s.player.gait, s.player.stride, s.player.sprinting);
    let step = if playing { dt } else { 0.0 };
    s.weapon.present(ctx.world, step, mouse, gait, stride, sprinting);
    s.weapon.show(ctx.world, armed);
    s.horde.present(ctx.world, alpha, step);
    s.sounds.ear = (view.translation, view.rotation * Vec3::X);
    if s.mode != Mode::Paused {
        s.feedback.fade(dt);
    }
    ctx.resources.insert(s);
}

/// What the pause menu asked for.
fn menus(ctx: &mut SystemCtx) {
    let Some(menu) = ctx.resources.remove::<hud::Menu>() else {
        return;
    };
    if let Some(q) = menu.quality {
        set_quality(ctx, q);
    }
    let Some(mut s) = ctx.resources.remove::<Session>() else {
        return;
    };
    if menu.restart {
        s.restart(ctx);
    } else if menu.resume {
        s.mode = Mode::Playing;
        ctx.resources.expect_mut::<Game>().armed = false;
    }
    ctx.resources.insert(s);
}

/// The clock of the wind, the water and the light shafts.
fn clock(ctx: &mut SystemCtx) {
    let dt = ctx.time().delta_secs();
    let game = ctx.resources.expect_mut::<Game>();
    game.time += dt;
    let steps = game.quality.map_or(0.0, |q| scale_of(q).3);
    let globals = Vec4::new(game.time, knob("JUNGLE_WIND", 1.0), knob("JUNGLE_SHAFTS", 1.0), steps);
    ctx.resources.insert(ShaderGlobals(globals));
}

fn crystal(ctx: &mut SystemCtx) {
    let t = ctx.resources.expect::<Game>().time;
    let Some(level) = ctx.resources.get::<Level>() else {
        return;
    };
    if let Ok(mut transform) = ctx.world.get::<&mut Transform>(level.crystal) {
        transform.rotation = Quat::from_rotation_y(t * 0.6);
        transform.translation = level.crystal_at + Vec3::Y * (t * 1.3).sin() * 0.25;
    }
}

/// Holds the camera at the viewpoint being photographed.
fn pose_for_shots(ctx: &mut SystemCtx) {
    let game = ctx.resources.expect::<Game>();
    let (Some((eye, target)), Some(camera)) = (game.shots.as_ref().and_then(shots::Shots::view), game.camera) else {
        return;
    };
    if let Ok(mut transform) = ctx.world.get::<&mut Transform>(camera) {
        *transform = moved_to(eye).looking_at(target, Vec3::Y);
    }
}

/// A web page may keep a loading screen over the game while the jungle grows (the site does):
/// say when there is a picture behind it.
fn unveil(ctx: &mut SystemCtx) {
    let game = ctx.resources.expect_mut::<Game>();
    if game.unveil == 0 {
        return;
    }
    game.unveil -= 1;
    #[cfg(target_arch = "wasm32")]
    if game.unveil == 0
        && let (Some(window), Ok(event)) = (web_sys::window(), web_sys::Event::new("space3d:ready"))
    {
        let _ = window.dispatch_event(&event);
    }
}

fn pictures(ctx: &mut SystemCtx) {
    let ready = ctx.resources.contains::<Level>();
    if let Some(mut report) = ctx.resources.expect_mut::<Game>().report.take() {
        report.step(ctx);
        ctx.resources.expect_mut::<Game>().report = Some(report);
    }
    if let Some(mut shots) = ctx.resources.expect_mut::<Game>().shots.take() {
        shots.step(ctx, ready);
        ctx.resources.expect_mut::<Game>().shots = Some(shots);
    }
}

/// The game without the engine plugins (the tests add it to a headless app).
fn add_game(app: &mut App) {
    app.add_plugin(ParticlesPlugin::with_settings(ParticleSettings::for_quality(
        GraphicsQuality::High,
    )));
    app.insert_resource(Game {
        quality: None,
        wanted: None,
        camera: None,
        loading: None,
        shots: shots::from_env(),
        report: (knob("JUNGLE_REPORT", 0.0) > 0.5).then(shots::Report::default),
        time: 0.0,
        mouse: Vec2::ZERO,
        fov: 68.0,
        focused: false,
        captured: false,
        without_pointer: 0.0,
        waited: 0,
        unveil: 0,
        armed: false,
    });
    app.add_system(Stage::Startup, setup);
    app.add_system(Stage::PreUpdate, start);
    app.add_system(Stage::PreUpdate, clock);
    app.add_system(Stage::PreUpdate, controls);
    app.add_system(Stage::FixedUpdate, simulate);
    app.add_system(Stage::Update, load);
    app.add_system(Stage::Update, crystal);
    app.add_system(Stage::Update, present);
    app.add_ui_system(hud::hud);
    app.add_system(Stage::Update, menus);
    app.add_system(Stage::PostUpdate, pose_for_shots);
    app.add_system(Stage::Last, unveil);
    app.add_system(Stage::Last, pictures);
}

fn build(app: &mut App) {
    app.add_plugin(
        DefaultPlugins::new()
            .window(WindowPlugin {
                title: "OVERGROWTH (Space3d)".into(),
                canvas_id: Some("space3d".into()),
                ..WindowPlugin::default()
            })
            .without_physics()
            .without_net(),
    );
    add_game(app);
}

space3d::main!(build);

#[cfg(test)]
mod tests {
    use super::*;

    /// Headless: the jungle arrives off the frame and renders without GPU errors, then the
    /// stand-in player fights the first wave in it.
    #[test]
    fn the_jungle_renders_and_plays_headless() {
        let mut app = App::new();
        app.add_plugin(DefaultPlugins::headless(480, 270));
        if app.resources.get::<Renderer>().is_none() {
            eprintln!("skipping: no GPU adapter");
            return;
        }
        add_game(&mut app);
        app.resources.expect_mut::<Game>().wanted = Some(GraphicsQuality::Medium);
        app.step_ticks(1);
        for _ in 0..90_000 {
            if app.resources.contains::<Level>() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
            app.step_ticks(1);
        }
        assert!(app.resources.contains::<Level>(), "the level arrived");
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

        let s = app.resources.expect_mut::<Session>();
        s.mode = Mode::Playing;
        s.autoplay = true;
        // Up to forty seconds of play: the first wave comes and some of it is shot down.
        for _ in 0..40 {
            app.step_ticks(60);
            if app.resources.expect::<Session>().kills > 0 {
                break;
            }
        }
        let s = app.resources.expect::<Session>();
        assert!(s.horde.wave >= 1, "a wave came");
        assert!(s.kills > 0, "something was shot down");
        assert_eq!(app.resources.expect::<Renderer>().gpu_error_count(), 0);
    }
}
