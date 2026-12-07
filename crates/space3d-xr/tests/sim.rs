//! The XR plugin on the simulated backend: poses drive the eye cameras, the origin moves the
//! player, controllers reach `ActionState` through the XR gamepad, focus loss releases the
//! buttons, a session end exits the app, and both eyes render (golden screenshots).

use space3d_core::prelude::*;
use space3d_platform::{ActionMap, ActionState, Binding, GamepadButton, InputPlugin};
use space3d_render::*;
use space3d_test::{CompareOptions, assert_screenshot};
use space3d_xr::*;

fn app(script: Option<XrSimScript>) -> App {
    let mut app = App::new();
    app.add_plugin(RenderPlugin::default());
    app.add_plugin(InputPlugin);
    if let Some(script) = script {
        app.insert_resource(script);
    }
    app.add_plugin(XrPlugin::simulated().with_eye_size(64, 64));
    app
}

fn eye_camera(app: &mut App, eye: usize) -> (Transform, Camera3d) {
    let cam = app.resources.expect::<XrEyeTargets>().cameras[eye];
    let t = *app.world.get::<&Transform>(cam).unwrap();
    let c = *app.world.get::<&Camera3d>(cam).unwrap();
    (t, c)
}

#[test]
fn simulated_head_pose_drives_both_eye_cameras() {
    let mut app = app(Some(XrSimScript::new(|frame| SimFrame {
        head: Pose::new(Vec3::new(0.5, 1.7, 2.0), Quat::from_rotation_y(0.01 * frame as f32)),
        ..Default::default()
    })));
    app.step_ticks(3);
    let xr = app.resources.expect::<XrState>().clone();
    assert_eq!(xr.backend, Some(XrBackendKind::Simulated));
    assert!(xr.is_running() && xr.is_focused() && xr.should_render);
    assert_eq!(xr.eye_size, (64, 64));
    let (left, lc) = eye_camera(&mut app, 0);
    let (right, rc) = eye_camera(&mut app, 1);
    assert!(lc.active && rc.active);
    // 64 mm apart along the head's right axis, centred on the head.
    assert!((left.translation.distance(right.translation) - 0.064).abs() < 1e-5);
    let centre = (left.translation + right.translation) * 0.5;
    assert!(centre.distance(Vec3::new(0.5, 1.7, 2.0)) < 1e-5);
    let right_axis = xr.head.orientation * Vec3::X;
    assert!((right.translation - left.translation).normalize().dot(right_axis) > 0.9999);
    // Each eye gets its own asymmetric frustum, mirrored between the eyes.
    match (lc.projection, rc.projection) {
        (
            Projection::Asymmetric {
                left: ll, right: lr, ..
            },
            Projection::Asymmetric {
                left: rl, right: rr, ..
            },
        ) => {
            assert!((ll + rr).abs() < 1e-6 && (lr + rl).abs() < 1e-6);
            assert!(ll.abs() > lr.abs(), "the left eye sees further to the left");
        }
        other => panic!("eye cameras must use asymmetric projections, got {other:?}"),
    }
    assert!(matches!(lc.target, RenderTarget::Texture(_)));
}

#[test]
fn moving_the_origin_moves_eyes_and_controllers() {
    let mut app = app(None);
    app.world.spawn((Transform::from_xyz(10.0, 0.0, -5.0), XrOrigin));
    let hand = app.world.spawn((
        Transform::default().with_scale(Vec3::splat(2.0)),
        XrController(Hand::Right),
    ));
    let head = app.world.spawn((Transform::default(), XrHead));
    app.step_ticks(1);
    let (left, _) = eye_camera(&mut app, 0);
    assert!(left.translation.distance(Vec3::new(10.0 - 0.032, 1.6, -5.0)) < 1e-4);
    let h = *app.world.get::<&Transform>(head).unwrap();
    assert!(h.translation.distance(Vec3::new(10.0, 1.6, -5.0)) < 1e-4);
    let c = *app.world.get::<&Transform>(hand).unwrap();
    assert!(c.translation.distance(Vec3::new(10.2, 1.1, -5.35)) < 1e-4);
    assert_eq!(c.scale, Vec3::splat(2.0), "the controller entity keeps its scale");
}

#[test]
fn controller_buttons_reach_actions_and_focus_loss_releases_them() {
    let mut app = app(Some(XrSimScript::new(|frame| {
        let mut f = SimFrame::default();
        f.controllers[1].trigger = if frame >= 2 { 1.0 } else { 0.0 };
        f.controllers[0].thumbstick = Vec2::new(0.0, 0.75);
        // Frames 5..8: a system menu takes focus.
        if (5..8).contains(&frame) {
            f.state = SessionState::Visible;
        }
        f
    })));
    app.resources
        .expect_mut::<ActionMap>()
        .bind("grab", Binding::GamepadButton(GamepadButton::RightTrigger));
    let pressed = |app: &App| app.resources.expect::<ActionState>().pressed("grab");
    app.step_ticks(2);
    assert!(!pressed(&app));
    app.step_ticks(1);
    assert!(pressed(&app), "trigger pulled on frame 2");
    let pad = app
        .resources
        .expect::<space3d_platform::Input>()
        .gamepad(XR_GAMEPAD_ID)
        .cloned()
        .unwrap();
    assert_eq!(pad.axis(space3d_platform::GamepadAxis::LeftStickY), 0.75);
    assert_eq!(pad.name(), "XR controllers");
    app.step_ticks(3);
    assert_eq!(app.resources.expect::<XrState>().state, SessionState::Visible);
    assert!(!pressed(&app), "no input without focus");
    app.step_ticks(3);
    assert!(app.resources.expect::<XrState>().is_focused());
    assert!(pressed(&app), "focus is back");
}

#[test]
fn session_end_sends_events_and_exits_the_app() {
    let mut app = app(Some(XrSimScript::new(|frame| SimFrame {
        state: if frame >= 3 {
            SessionState::Exiting
        } else {
            SessionState::Focused
        },
        ..Default::default()
    })));
    app.step_ticks(3);
    assert!(!app.should_exit());
    let mut reader = EventReader::default();
    app.step_ticks(1);
    let events: Vec<XrEvent> = reader
        .read(app.resources.expect::<Events<XrEvent>>())
        .copied()
        .collect();
    assert!(
        events.contains(&XrEvent::StateChanged(SessionState::Exiting)),
        "{events:?}"
    );
    assert!(events.contains(&XrEvent::SessionEnded));
    assert!(app.should_exit());
    let (_, cam) = eye_camera(&mut app, 0);
    assert!(!cam.active, "nothing renders after the session ended");
}

#[test]
fn openxr_without_a_runtime_leaves_the_app_running_flat() {
    let mut app = App::new();
    app.add_plugin(RenderPlugin::default());
    app.add_plugin(XrPlugin::openxr());
    let xr = app.resources.expect::<XrState>().clone();
    match probe_openxr() {
        // A machine with a runtime and headset: the plugin started it.
        Ok(runtime) => eprintln!("OpenXR runtime present: {runtime}"),
        Err(e) => {
            assert!(matches!(e, XrError::Unsupported(_)), "{e}");
            assert_eq!(xr.backend, None);
            assert!(xr.unavailable.is_some());
            eprintln!("OpenXR unavailable, as expected here: {}", xr.unavailable.unwrap());
            app.step_ticks(2);
            assert!(!app.resources.contains::<XrEyeTargets>());
        }
    }
}

/// A small room: floor, back wall, a red cube on a table, a green and a blue cube at different
/// depths (parallax between the eyes), both controllers drawn as boxes.
fn scene(app: &mut App) {
    let assets = app.resources.expect_mut::<RenderAssets>();
    let cube = assets.add_mesh(MeshData::cube(1.0));
    let plane = assets.add_mesh(MeshData::plane(1.0));
    let w = &mut app.world;
    w.spawn((
        Transform::from_xyz(0.0, 0.0, -2.0).with_scale(Vec3::new(6.0, 1.0, 6.0)),
        Mesh3d(plane),
        Material::srgb(0.55, 0.55, 0.6),
    ));
    w.spawn((
        Transform::from_xyz(0.0, 1.5, -4.0).with_scale(Vec3::new(6.0, 3.0, 0.1)),
        Mesh3d(cube),
        Material::srgb(0.75, 0.7, 0.6),
    ));
    w.spawn((
        Transform::from_xyz(0.0, 0.4, -1.2).with_scale(Vec3::new(1.0, 0.8, 0.6)),
        Mesh3d(cube),
        Material::srgb(0.45, 0.3, 0.2),
    ));
    w.spawn((
        Transform::from_xyz(0.0, 0.9, -1.2).with_scale(Vec3::splat(0.2)),
        Mesh3d(cube),
        Material::srgb(0.9, 0.15, 0.1),
    ));
    w.spawn((
        Transform::from_xyz(-0.6, 1.4, -2.5).with_scale(Vec3::splat(0.4)),
        Mesh3d(cube),
        Material::srgb(0.1, 0.7, 0.2),
    ));
    w.spawn((
        Transform::from_xyz(0.45, 1.5, -0.6).with_scale(Vec3::splat(0.12)),
        Mesh3d(cube),
        Material::srgb(0.1, 0.3, 0.9),
    ));
    for hand in [Hand::Left, Hand::Right] {
        w.spawn((
            Transform::default().with_scale(Vec3::new(0.05, 0.05, 0.14)),
            Mesh3d(cube),
            Material::srgb(0.15, 0.15, 0.15),
            Visibility::Visible,
            XrController(hand),
        ));
    }
    w.spawn((
        Transform::default().looking_at(Vec3::new(-0.4, -1.0, -0.6), Vec3::Y),
        DirectionalLight {
            color: Vec3::ONE,
            intensity: 2.5,
        },
    ));
    *app.resources.expect_mut::<AmbientLight>() = AmbientLight {
        color: Vec3::ONE,
        intensity: 0.25,
    };
}

#[test]
fn both_eyes_render_headless_and_match_their_goldens() {
    let mut app = App::new();
    app.add_plugin(RenderPlugin::headless(32, 32));
    if !app.resources.contains::<Renderer>() {
        eprintln!("skipping: no GPU adapter");
        return;
    }
    app.insert_resource(XrSimScript::new(|_| SimFrame {
        // Looking slightly down at the table.
        head: Pose::new(Vec3::new(0.0, 1.6, 0.0), Quat::from_rotation_x(-0.3)),
        ..Default::default()
    }));
    app.add_plugin(
        XrPlugin::simulated()
            .with_eye_size(256, 256)
            .with_clear_color(Vec4::new(0.3, 0.45, 0.7, 1.0)),
    );
    scene(&mut app);
    app.step_ticks(3);
    assert!(app.resources.expect::<XrState>().frames >= 2);
    let [left, right] = capture_eyes(&app).expect("eye images");
    assert_eq!((left.width, left.height), (256, 256));
    let differing = left
        .pixels
        .chunks(4)
        .zip(right.pixels.chunks(4))
        .filter(|(a, b)| a != b)
        .count();
    assert!(
        differing > 256 * 256 / 50,
        "the eyes must differ (parallax): {differing} pixels"
    );
    assert_screenshot!(&left, "xr_left_eye", CompareOptions::perceptual());
    assert_screenshot!(&right, "xr_right_eye", CompareOptions::perceptual());
}
