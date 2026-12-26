//! xr_hello: a small room, both controllers drawn as boxes, and a red cube on a table to grab
//! (squeeze or trigger near it; let go and it falls).
//!
//! * With an OpenXR runtime and a headset (SteamVR, Meta Quest Link, WMR, Monado): runs in the
//!   headset until the session ends.
//! * Without one, or with `--sim`: runs the scripted simulator headless (a hand reaches for the
//!   cube, grabs it, lifts and turns it, lets go) and writes the left/right eye images of four
//!   moments as PNGs, plus side-by-side pairs, into `target/xr_hello/` (or `SPACE3D_XR_OUT`).
//!
//! ```text
//! cargo run -p xr_hello --release            # headset if present, else simulator
//! cargo run -p xr_hello --release -- --sim   # simulator
//! ```

use space3d_core::prelude::*;
use space3d_platform::{ActionMap, ActionState, Binding, GamepadButton, InputPlugin};
use space3d_render::glam::EulerRot;
use space3d_render::*;
use space3d_xr::prelude::*;
use space3d_xr::{XrMode, capture_eyes, probe_openxr};

/// Half the edge of the grabbable cube (m).
const HALF: f32 = 0.08;
/// Table: centre (x, z), half extents (x, z), top height.
const TABLE: (Vec2, Vec2, f32) = (Vec2::new(0.0, -0.9), Vec2::new(0.5, 0.3), 0.8);
const CUBE_START: Vec3 = Vec3::new(0.0, 0.8 + HALF, -0.9);

/// The cube: falling speed, and the hand holding it with the cube's pose in the grip's space.
#[derive(Default)]
struct Grabbable {
    velocity: f32,
    held: Option<(Hand, Mat4)>,
}

struct Hands {
    idle: Material,
    holding: Material,
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,wgpu=warn,naga=warn".into()),
        )
        .init();
    let force_sim = std::env::args().any(|a| a == "--sim");
    let sim = force_sim
        || match probe_openxr() {
            Ok(runtime) => {
                tracing::info!("OpenXR runtime: {runtime}");
                false
            }
            Err(e) => {
                tracing::warn!("{e}; running the simulator instead");
                true
            }
        };
    let mut app = App::new();
    if sim {
        app.add_plugin(RenderPlugin::headless(64, 64));
        app.insert_resource(XrSimScript::new(script));
    } else {
        // The XR plugin creates the renderer on the runtime's Vulkan device.
        app.add_plugin(RenderPlugin::default());
    }
    app.add_plugin(InputPlugin);
    app.add_plugin(XrPlugin {
        mode: if sim { XrMode::Simulated } else { XrMode::OpenXr },
        eye_size: sim.then_some((640, 640)),
        clear_color: Vec4::new(0.25, 0.35, 0.55, 1.0),
        ..Default::default()
    });
    if let Some(why) = &app.resources.expect::<XrState>().unavailable {
        eprintln!("xr_hello: XR unavailable: {why}");
        std::process::exit(1);
    }
    let map = app.resources.expect_mut::<ActionMap>();
    for (action, buttons) in [
        ("grab_left", [GamepadButton::LeftShoulder, GamepadButton::LeftTrigger]),
        (
            "grab_right",
            [GamepadButton::RightShoulder, GamepadButton::RightTrigger],
        ),
    ] {
        for b in buttons {
            map.bind(action, Binding::GamepadButton(b));
        }
    }
    build_room(&mut app);
    app.add_system(Stage::Update, grab_system);
    app.add_system(Stage::FixedUpdate, fall_system);
    if sim {
        run_simulated(app);
    } else {
        space3d_xr::run_xr(&mut app);
        let xr = app.resources.expect::<XrState>();
        println!(
            "OpenXR: {} frames submitted to {}, last state {:?}, eye size {:?}, controllers tracked {:?}, head {:.2?}",
            xr.frames,
            xr.runtime,
            xr.state,
            xr.eye_size,
            xr.controllers.map(|c| c.tracked),
            xr.head.position
        );
        // The last frame's eyes as the renderer drew them before the swapchain blit.
        if let Some([l, r]) = capture_eyes(&app) {
            let out = std::env::var("SPACE3D_XR_OUT").unwrap_or_else(|_| "target/xr_hello".into());
            std::fs::create_dir_all(&out).expect("output directory");
            for (img, eye) in [(l, "left"), (r, "right")] {
                let file = format!("{out}/openxr_{eye}.png");
                image::save_buffer(&file, &img.pixels, img.width, img.height, image::ColorType::Rgba8)
                    .expect("write png");
                println!("wrote {file}");
            }
        }
    }
}

/// Simulator script: the head looks at the table; the right hand reaches the cube (frames
/// 0–40), squeezes (40), lifts and turns it (40–80), holds (80–95), lets go (95).
fn script(frame: u64) -> SimFrame {
    let mut f = SimFrame {
        head: Pose::new(Vec3::new(0.0, 1.6, -0.15), Quat::from_rotation_x(-0.55)),
        ..Default::default()
    };
    let t = frame as f32;
    let rest = Vec3::new(0.2, 1.1, -0.35);
    let at_cube = CUBE_START + Vec3::new(0.0, 0.0, 0.03);
    let lifted = Vec3::new(0.15, 1.25, -0.7);
    let smooth = |x: f32| x * x * (3.0 - 2.0 * x);
    let (pos, rot) = if t < 40.0 {
        (rest.lerp(at_cube, smooth(t / 40.0)), Quat::from_rotation_x(-0.5))
    } else if t < 80.0 {
        let k = smooth((t - 40.0) / 40.0);
        (
            at_cube.lerp(lifted, k),
            Quat::from_rotation_x(-0.5).slerp(Quat::from_euler(EulerRot::YXZ, 0.7, -0.2, 0.4), k),
        )
    } else {
        (lifted, Quat::from_euler(EulerRot::YXZ, 0.7, -0.2, 0.4))
    };
    let right = &mut f.controllers[1];
    right.grip = Pose::new(pos, rot);
    right.aim = right.grip;
    right.squeeze = if (40..95).contains(&frame) { 1.0 } else { 0.0 };
    f
}

fn run_simulated(mut app: App) {
    let out = std::env::var("SPACE3D_XR_OUT").unwrap_or_else(|_| "target/xr_hello".into());
    std::fs::create_dir_all(&out).expect("output directory");
    let shots = [(20, "reach"), (60, "lift"), (90, "held"), (130, "dropped")];
    let mut frame = 0;
    for (at, name) in shots {
        app.step_ticks(at - frame);
        frame = at;
        let Some([left, right]) = capture_eyes(&app) else {
            eprintln!("xr_hello: no GPU adapter: nothing rendered");
            std::process::exit(1);
        };
        let save = |img: &ImageData, file: String| {
            image::save_buffer(&file, &img.pixels, img.width, img.height, image::ColorType::Rgba8).expect("write png");
            file
        };
        let l = save(&left, format!("{out}/{name}_left.png"));
        let r = save(&right, format!("{out}/{name}_right.png"));
        let mut pair = ImageData::new(left.width * 2, left.height);
        for y in 0..left.height as usize {
            let row = left.width as usize * 4;
            let dst = y * row * 2;
            pair.pixels[dst..dst + row].copy_from_slice(&left.pixels[y * row..(y + 1) * row]);
            pair.pixels[dst + row..dst + 2 * row].copy_from_slice(&right.pixels[y * row..(y + 1) * row]);
        }
        let p = save(&pair, format!("{out}/{name}_stereo.png"));
        let cube = app
            .world
            .query::<(&Transform, &Grabbable)>()
            .iter()
            .map(|(t, g)| (t.translation, g.held.is_some()))
            .next()
            .unwrap();
        println!(
            "frame {at:>3} {name:<8} cube at {:.2?} held={} -> {l}, {r}, {p}",
            cube.0, cube.1
        );
    }
    let xr = app.resources.expect::<XrState>();
    println!(
        "{} frames rendered per eye by {} at {:?}",
        xr.frames, xr.runtime, xr.eye_size
    );
}

fn build_room(app: &mut App) {
    let assets = app.resources.expect_mut::<RenderAssets>();
    let cube = assets.add_mesh(MeshData::cube(1.0));
    let plane = assets.add_mesh(MeshData::plane(1.0));
    let w = &mut app.world;
    // Floor, walls, ceiling: a 6 × 3 × 6 m room around the player.
    w.spawn((
        Transform::default().with_scale(Vec3::new(6.0, 1.0, 6.0)),
        Mesh3d(plane),
        Material::srgb(0.5, 0.48, 0.45),
    ));
    for (pos, scale, color) in [
        (Vec3::new(0.0, 1.5, -3.0), Vec3::new(6.0, 3.0, 0.1), (0.78, 0.74, 0.66)),
        (Vec3::new(0.0, 1.5, 3.0), Vec3::new(6.0, 3.0, 0.1), (0.78, 0.74, 0.66)),
        (Vec3::new(-3.0, 1.5, 0.0), Vec3::new(0.1, 3.0, 6.0), (0.62, 0.7, 0.74)),
        (Vec3::new(3.0, 1.5, 0.0), Vec3::new(0.1, 3.0, 6.0), (0.62, 0.7, 0.74)),
        (Vec3::new(0.0, 3.0, 0.0), Vec3::new(6.0, 0.1, 6.0), (0.9, 0.9, 0.9)),
    ] {
        w.spawn((
            Transform::from_xyz(pos.x, pos.y, pos.z).with_scale(scale),
            Mesh3d(cube),
            Material::srgb(color.0, color.1, color.2),
        ));
    }
    // Table and the cube on it.
    let (c, h, top) = TABLE;
    w.spawn((
        Transform::from_xyz(c.x, top * 0.5, c.y).with_scale(Vec3::new(h.x * 2.0, top, h.y * 2.0)),
        Mesh3d(cube),
        Material::srgb(0.42, 0.28, 0.18),
    ));
    w.spawn((
        Transform::from_xyz(CUBE_START.x, CUBE_START.y, CUBE_START.z).with_scale(Vec3::splat(HALF * 2.0)),
        Mesh3d(cube),
        Material::srgb(0.9, 0.12, 0.08),
        Grabbable::default(),
    ));
    // A few landmarks for depth.
    for (pos, color) in [
        (Vec3::new(-1.8, 0.25, -2.2), (0.2, 0.6, 0.25)),
        (Vec3::new(1.9, 0.25, -1.6), (0.2, 0.35, 0.8)),
        (Vec3::new(-2.2, 0.25, 1.5), (0.85, 0.7, 0.15)),
    ] {
        w.spawn((
            Transform::from_xyz(pos.x, pos.y, pos.z).with_scale(Vec3::splat(0.5)),
            Mesh3d(cube),
            Material::srgb(color.0, color.1, color.2),
        ));
    }
    // Controllers: a box each (a grip's -Z points forward out of the hand).
    let hands = Hands {
        idle: Material::srgb(0.12, 0.12, 0.14),
        holding: Material::srgb(0.95, 0.85, 0.2),
    };
    for hand in [Hand::Left, Hand::Right] {
        w.spawn((
            Transform::default().with_scale(Vec3::new(0.045, 0.045, 0.13)),
            Mesh3d(cube),
            hands.idle.clone(),
            Visibility::Visible,
            XrController(hand),
        ));
    }
    app.insert_resource(hands);
    w_lights(app);
}

fn w_lights(app: &mut App) {
    app.world.spawn((
        Transform::default().looking_at(Vec3::new(-0.3, -1.0, -0.5), Vec3::Y),
        DirectionalLight {
            color: Vec3::new(1.0, 0.97, 0.9),
            intensity: 2.2,
        },
    ));
    app.world.spawn((
        Transform::from_xyz(0.0, 2.6, -0.5),
        PointLight {
            color: Vec3::ONE,
            intensity: 3.0,
            range: 6.0,
        },
    ));
    *app.resources.expect_mut::<AmbientLight>() = AmbientLight {
        color: Vec3::ONE,
        intensity: 0.3,
    };
}

/// Grab with squeeze or trigger when the grip is within reach of the cube; the held cube
/// follows the grip; letting go drops it.
fn grab_system(ctx: &mut SystemCtx) {
    let xr = ctx.resources.expect::<XrState>().clone();
    let actions = ctx.resources.expect::<ActionState>();
    let grab = [
        (
            Hand::Left,
            actions.just_pressed("grab_left"),
            actions.pressed("grab_left"),
        ),
        (
            Hand::Right,
            actions.just_pressed("grab_right"),
            actions.pressed("grab_right"),
        ),
    ];
    for (t, g) in ctx.world.query_mut::<(&mut Transform, &mut Grabbable)>() {
        for (hand, pressed_now, down) in grab {
            let grip = xr.grip_world(hand).matrix();
            match g.held {
                Some((h, offset)) if h == hand => {
                    if down {
                        let (_, r, p) = (grip * offset).to_scale_rotation_translation();
                        (t.translation, t.rotation) = (p, r);
                    } else {
                        g.held = None;
                        g.velocity = 0.0;
                    }
                }
                None if pressed_now && xr.controller(hand).tracked => {
                    let reach = grip.w_axis.truncate().distance(t.translation);
                    if reach < HALF + 0.1 {
                        let cube = Mat4::from_rotation_translation(t.rotation, t.translation);
                        g.held = Some((hand, grip.inverse() * cube));
                    }
                }
                _ => {}
            }
        }
    }
    let holding: Vec<Hand> = ctx
        .world
        .query::<&Grabbable>()
        .iter()
        .filter_map(|g| g.held.map(|(h, _)| h))
        .collect();
    let hands = ctx.resources.expect::<Hands>();
    for (m, c) in ctx.world.query_mut::<(&mut Material, &XrController)>() {
        *m = if holding.contains(&c.0) {
            hands.holding.clone()
        } else {
            hands.idle.clone()
        };
    }
}

/// A dropped cube falls onto the table or the floor.
fn fall_system(ctx: &mut SystemCtx) {
    let dt = ctx.resources.expect::<Time>().fixed_delta.as_secs_f32();
    let (c, h, top) = TABLE;
    for (t, g) in ctx.world.query_mut::<(&mut Transform, &mut Grabbable)>() {
        if g.held.is_some() {
            continue;
        }
        let over_table = (t.translation.x - c.x).abs() < h.x && (t.translation.z - c.y).abs() < h.y;
        let rest = if over_table && t.translation.y >= top {
            top + HALF
        } else {
            HALF
        };
        if t.translation.y > rest {
            g.velocity -= 9.81 * dt;
            t.translation.y = (t.translation.y + g.velocity * dt).max(rest);
        }
        if t.translation.y <= rest {
            t.translation.y = rest;
            g.velocity = 0.0;
            // Settle upright.
            t.rotation = Quat::from_rotation_y(t.rotation.to_euler(EulerRot::YXZ).0);
        }
    }
}
