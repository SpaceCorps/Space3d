//! xr_web: WebXR in the browser. The page shows the room through a desktop camera; a click (or
//! Enter) asks for an immersive-vr session. In the session the head drives the left-eye camera
//! (mono fallback, src/docs/xr.md "WebXR"), the controllers move the two boxes, and the console
//! logs the session state and poses once a second.
//!
//! ```text
//! cargo build -p xr_web --release --target wasm32-unknown-unknown
//! wasm-bindgen --target web --no-typescript --out-name xr_web --out-dir dist <target>/wasm32-unknown-unknown/release/xr_web.wasm
//! cp web/index.html dist/    # then serve dist/ over http(s) (WebXR needs a secure context: localhost is one)
//! ```
//! Desktop builds run the same scene without XR (OpenXR is `xr_hello`).

use space3d::prelude::*;
use space3d::xr::XrMode;
use space3d::xr::prelude::*;

fn build(app: &mut App) {
    app.add_plugin(
        DefaultPlugins::new()
            .window(WindowPlugin {
                title: "Space3d — WebXR".into(),
                canvas_id: Some("space3d".into()),
                ..WindowPlugin::default()
            })
            .without_physics()
            .without_audio(),
    );
    app.add_plugin(XrPlugin {
        mode: XrMode::WebXr,
        clear_color: Vec4::new(0.25, 0.35, 0.55, 1.0),
        exit_on_session_end: false,
        ..Default::default()
    });
    app.add_system(Stage::Startup, setup);
    app.add_system(Stage::Update, enter_xr);
    app.add_system(Stage::Update, status);
}

fn setup(ctx: &mut SystemCtx) {
    let assets = ctx.resources.expect_mut::<RenderAssets>();
    let cube = assets.add_mesh(MeshData::cube(1.0));
    let plane = assets.add_mesh(MeshData::plane(1.0));
    let w = &mut *ctx.world;
    w.spawn((
        Transform::default().with_scale(Vec3::new(6.0, 1.0, 6.0)),
        Mesh3d(plane),
        Material::srgb(0.5, 0.48, 0.45),
    ));
    for (p, s, c) in [
        (Vec3::new(0.0, 1.5, -3.0), Vec3::new(6.0, 3.0, 0.1), (0.78, 0.74, 0.66)),
        (Vec3::new(-3.0, 1.5, 0.0), Vec3::new(0.1, 3.0, 6.0), (0.62, 0.7, 0.74)),
        (Vec3::new(3.0, 1.5, 0.0), Vec3::new(0.1, 3.0, 6.0), (0.62, 0.7, 0.74)),
        (Vec3::new(0.0, 0.4, -0.9), Vec3::new(1.0, 0.8, 0.6), (0.42, 0.28, 0.18)),
        (Vec3::new(0.0, 0.88, -0.9), Vec3::splat(0.16), (0.9, 0.12, 0.08)),
        (Vec3::new(-1.8, 0.25, -2.2), Vec3::splat(0.5), (0.2, 0.6, 0.25)),
    ] {
        w.spawn((
            Transform::from_xyz(p.x, p.y, p.z).with_scale(s),
            Mesh3d(cube),
            Material::srgb(c.0, c.1, c.2),
        ));
    }
    for hand in [Hand::Left, Hand::Right] {
        w.spawn((
            Transform::default().with_scale(Vec3::new(0.045, 0.045, 0.13)),
            Mesh3d(cube),
            Material::srgb(0.95, 0.85, 0.2),
            Visibility::Visible,
            XrController(hand),
        ));
    }
    w.spawn((
        Transform::default().looking_at(Vec3::new(-0.3, -1.0, -0.5), Vec3::Y),
        DirectionalLight {
            color: Vec3::ONE,
            intensity: 2.2,
        },
    ));
    // The page's own view before (and after) the session.
    w.spawn((
        Transform::from_xyz(1.2, 1.7, 1.5).looking_at(Vec3::new(0.0, 0.9, -0.9), Vec3::Y),
        Camera3d::default().with_clear_color(Vec4::new(0.25, 0.35, 0.55, 1.0)),
    ));
}

/// A click or Enter asks for the immersive session (browsers need a user gesture).
fn enter_xr(ctx: &mut SystemCtx) {
    let input = ctx.resources.expect::<Input>();
    let asked = input.mouse_just_pressed(MouseButton::Left) || input.just_pressed(KeyCode::Enter);
    let xr = ctx.resources.expect::<XrState>();
    if asked && !xr.is_running() {
        #[cfg(target_arch = "wasm32")]
        space3d::xr::request_webxr_session();
    }
}

/// Session state and poses into the log (the browser console), once a second.
fn status(ctx: &mut SystemCtx) {
    let xr = ctx.resources.expect::<XrState>();
    let frame = ctx.resources.expect::<Time>().frame;
    let line = format!(
        "{:?} head {:.2?} left {} {:.2?} right {} {:.2?} trigger R {:.2}",
        xr.state,
        xr.head.position,
        xr.controllers[0].tracked,
        xr.controllers[0].grip.position,
        xr.controllers[1].tracked,
        xr.controllers[1].grip.position,
        xr.controllers[1].trigger,
    );
    if frame.is_multiple_of(60) {
        space3d::tracing::info!("xr: {line}");
    }
}

space3d::main!(build);
