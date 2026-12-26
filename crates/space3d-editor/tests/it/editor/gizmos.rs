//! Transform gizmos, snapping, local space, multi-selection and camera controls.

use super::*;

/// Screen geometry of the gizmo/camera in points: `(camera, points per pixel, screen points)`.
fn view_of(app: &App, w: f32, h: f32) -> (viewport::ViewCamera, f32, Vec2) {
    let cam = viewport::shown_camera(&app.world, app.resources.get::<EditorCamera>(), w / h).unwrap();
    let ppp = app.resources.expect::<EguiContext>().pixels_per_point();
    (cam, ppp, Vec2::new(w, h) / ppp)
}

/// Left-drag through `points` (in points), one frame each.
fn drag_through(app: &mut App, ppp: f32, points: &[Vec2]) {
    let input = app.resources.expect_mut::<Input>();
    input.inject_mouse_move(points[0] * ppp);
    app.step_ticks(1);
    app.resources
        .expect_mut::<Input>()
        .inject_mouse_button_down(MouseButton::Left);
    app.step_ticks(1);
    for p in &points[1..] {
        app.resources.expect_mut::<Input>().inject_mouse_move(*p * ppp);
        app.step_ticks(1);
    }
    app.resources
        .expect_mut::<Input>()
        .inject_mouse_button_up(MouseButton::Left);
    app.step_ticks(1);
}

fn key_tap(app: &mut App, key: KeyCode) {
    app.resources.expect_mut::<Input>().inject_key_tap(key);
    app.step_ticks(1);
}

/// Headless editor with the cube selected (by clicking it).
fn editor_with_cube_selected() -> Option<(App, Entity)> {
    let mut app = headless_editor(900, 520)?;
    app.step_ticks(3);
    let cube = entity_named(&app, "Cube").unwrap();
    let (cam, ppp, screen) = view_of(&app, 900.0, 520.0);
    click_at(&mut app, cam.project(Vec3::ZERO, screen).unwrap() * ppp);
    assert_eq!(app.resources.expect::<EditorState>().selected, Some(cube));
    Some((app, cube))
}

#[test]
fn rotate_ring_drag_rotates_the_cube_and_ctrl_z_restores_it() {
    let Some((mut app, cube)) = editor_with_cube_selected() else {
        return;
    };
    key_tap(&mut app, KeyCode::KeyE);
    assert_eq!(
        app.resources.expect::<EditorState>().gizmo_settings.mode,
        GizmoMode::Rotate
    );
    let img = render_to_image(&mut app).expect("capture");
    maybe_save("gizmo_rotate", &img);
    // Three rings: the Z ring is a circle facing the camera, X and Y are seen edge-on.
    let red = |p: [u8; 4]| p[0] > 200 && p[1] < 100 && p[2] < 100;
    let green = |p: [u8; 4]| p[1] > 180 && p[0] < 120 && p[2] < 120;
    let blue_ring = |p: [u8; 4]| p[2] > 200 && p[0] < 110 && (100..170).contains(&p[1]);
    let (w, h) = (img.width, img.height);
    assert!(count(&img, 0, 0, w, h, red) > 40, "X ring drawn");
    assert!(count(&img, 0, 0, w, h, green) > 40, "Y ring drawn");
    assert!(count(&img, 0, 0, w, h, blue_ring) > 100, "Z ring drawn");

    // Drag along the Z ring from 45° to 105° (counter-clockwise on screen).
    let (cam, ppp, screen) = view_of(&app, 900.0, 520.0);
    let len = cam.eye.length() * 0.15;
    let on_ring = |deg: f32| {
        let a = deg.to_radians();
        cam.project(Vec3::new(a.cos(), a.sin(), 0.0) * len, screen).unwrap()
    };
    let path: Vec<Vec2> = (0..=6).map(|k| on_ring(45.0 + 10.0 * k as f32)).collect();
    drag_through(&mut app, ppp, &path);
    let r = app.world.get::<&Transform>(cube).unwrap().rotation;
    let (axis, angle) = r.to_axis_angle();
    assert!(
        (angle.to_degrees() - 60.0).abs() < 3.0,
        "rotated ~60°: {}",
        angle.to_degrees()
    );
    assert!(axis.z > 0.99, "around +Z: {axis}");
    assert_eq!(
        app.resources.expect::<EditorHistory>().undo_label(),
        Some("Rotate Cube")
    );

    shortcut(&mut app, KeyCode::KeyZ);
    let r = app.world.get::<&Transform>(cube).unwrap().rotation;
    assert!(r.abs_diff_eq(Quat::IDENTITY, 1e-6), "{r}");
}

#[test]
fn scale_drag_with_snapping_lands_on_the_step() {
    let Some((mut app, cube)) = editor_with_cube_selected() else {
        return;
    };
    {
        let s = &mut app.resources.expect_mut::<EditorState>().gizmo_settings;
        s.mode = GizmoMode::Scale;
        s.snap = true;
        s.scale_step = 0.1;
    }
    app.step_ticks(1);
    let (cam, ppp, screen) = view_of(&app, 900.0, 520.0);
    let len = cam.eye.length() * 0.15;
    let center = cam.project(Vec3::ZERO, screen).unwrap();
    let tip = cam.project(Vec3::X * len, screen).unwrap();
    let grab = center + (tip - center) * 0.9;
    let along = (tip - center).normalize();
    let path: Vec<Vec2> = (0..=4).map(|i| grab + along * (13.0 * i as f32)).collect();
    drag_through(&mut app, ppp, &path);
    let s = app.world.get::<&Transform>(cube).unwrap().scale;
    assert!(s.x > 1.05, "scaled up along X: {s}");
    assert!(
        ((s.x * 10.0).round() - s.x * 10.0).abs() < 1e-4,
        "multiple of 0.1: {}",
        s.x
    );
    assert_eq!((s.y, s.z), (1.0, 1.0));
    assert_eq!(app.resources.expect::<EditorHistory>().undo_label(), Some("Scale Cube"));
    let img = render_to_image(&mut app).expect("capture");
    maybe_save("gizmo_scale", &img);
}

#[test]
fn local_space_translate_moves_along_the_rotated_axis() {
    let Some((mut app, cube)) = editor_with_cube_selected() else {
        return;
    };
    // Local X of the cube points along world +Y.
    let rotated = Transform::IDENTITY.with_rotation(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2));
    app.world.insert_one(cube, rotated).unwrap();
    key_tap(&mut app, KeyCode::KeyX);
    assert_eq!(
        app.resources.expect::<EditorState>().gizmo_settings.space,
        GizmoSpace::Local
    );
    let (cam, ppp, screen) = view_of(&app, 900.0, 520.0);
    let len = cam.eye.length() * 0.15;
    let center = cam.project(Vec3::ZERO, screen).unwrap();
    let tip = cam.project(Vec3::Y * len, screen).unwrap();
    let grab = center + (tip - center) * 0.8;
    let along = (tip - center).normalize();
    let path: Vec<Vec2> = (0..=4).map(|i| grab + along * (10.0 * i as f32)).collect();
    drag_through(&mut app, ppp, &path);
    let t = app.world.get::<&Transform>(cube).unwrap().translation;
    assert!(t.y > 0.2, "moved along local X = world +Y: {t}");
    assert!(t.x.abs() < 1e-4 && t.z.abs() < 1e-4, "{t}");
    let img = render_to_image(&mut app).expect("capture");
    maybe_save("gizmo_local_translate", &img);
}

/// One egui frame of a bare context (no GPU) running the gizmo.
#[allow(clippy::too_many_arguments)]
fn gizmo_frame(
    ctx: &egui::Context,
    gizmo: &mut Gizmo,
    world: &mut World,
    history: &mut EditorHistory,
    selected: &[Entity],
    settings: &mut GizmoSettings,
    events: Vec<egui::Event>,
) {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let raw = egui::RawInput {
        screen_rect: Some(screen),
        events,
        ..Default::default()
    };
    space3d_core::transform::propagate_transforms(world);
    ctx.run_ui(raw, |ui| {
        gizmo.interact(
            ui.ctx(),
            screen,
            world,
            history,
            selected,
            settings,
            None,
            800.0 / 600.0,
        );
    })
    .drop_without_applying_deltas();
}

#[test]
fn a_drag_moves_every_selected_entity_and_one_undo_restores_them() {
    let mut world = World::new();
    world.spawn((
        Transform::from_xyz(0.0, 0.0, 8.0).looking_at(Vec3::ZERO, Vec3::Y),
        Camera3d::default(),
    ));
    // `b` sits under a rotated, scaled parent: it must still move by the same world delta.
    let parent = world.spawn((Transform {
        translation: Vec3::new(0.0, -2.0, 0.0),
        rotation: Quat::from_rotation_y(1.0),
        scale: Vec3::splat(2.0),
    },));
    let a = world.spawn((Transform::from_xyz(-1.5, 1.0, 0.0),));
    let b = world.spawn((Transform::from_xyz(0.5, 0.0, 0.3), space3d_core::Parent(parent)));
    space3d_core::transform::propagate_transforms(&mut world);
    let world_pos = |w: &World, e: Entity| w.get::<&GlobalTransform>(e).unwrap().0.w_axis.truncate();
    let (a0, b0) = (world_pos(&world, a), world_pos(&world, b));
    let selection = [a, b]; // the gizmo sits on `b` (the last one)

    let ctx = egui::Context::default();
    let mut gizmo = Gizmo::default();
    let mut history = EditorHistory::default();
    let mut settings = GizmoSettings::default();
    let cam = viewport::primary_camera(&world, 800.0 / 600.0).unwrap();
    let size = Vec2::new(800.0, 600.0);
    let len = (b0 - cam.eye).length() * 0.15;
    let center = cam.project(b0, size).unwrap();
    let tip = cam.project(b0 + Vec3::X * len, size).unwrap();
    let grab = center + (tip - center) * 0.8;
    let along = (tip - center).normalize();
    let pos = |v: Vec2| egui::pos2(v.x, v.y);
    let button = |p: Vec2, pressed: bool| egui::Event::PointerButton {
        pos: pos(p),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let mut frame = |w: &mut World, h: &mut EditorHistory, events| {
        gizmo_frame(&ctx, &mut gizmo, w, h, &selection, &mut settings, events)
    };
    frame(&mut world, &mut history, vec![egui::Event::PointerMoved(pos(grab))]);
    frame(&mut world, &mut history, vec![button(grab, true)]);
    let end = grab + along * 40.0;
    frame(&mut world, &mut history, vec![egui::Event::PointerMoved(pos(end))]);
    frame(&mut world, &mut history, vec![button(end, false)]);
    space3d_core::transform::propagate_transforms(&mut world);
    let (da, db) = (world_pos(&world, a) - a0, world_pos(&world, b) - b0);
    assert!(da.x > 0.2 && da.y.abs() < 1e-4 && da.z.abs() < 1e-4, "{da}");
    assert!((da - db).length() < 1e-4, "same world delta: {da} vs {db}");
    assert_eq!(history.undo_len(), 1, "one undo step for both");
    assert_eq!(history.undo_label(), Some("Move 2 entities"));

    let registry = space3d_scene::ComponentRegistry::default();
    history.undo(&mut world, &registry);
    assert_eq!(
        *world.get::<&Transform>(a).unwrap(),
        Transform::from_xyz(-1.5, 1.0, 0.0)
    );
    assert_eq!(*world.get::<&Transform>(b).unwrap(), Transform::from_xyz(0.5, 0.0, 0.3));
}

#[derive(Default)]
struct GameCameraActiveInRender(Vec<bool>);

fn viewport_diff(a: &ImageData, b: &ImageData) -> usize {
    // The 3D view between the side panels.
    let mut n = 0;
    for y in 80..440 {
        for x in 260..620 {
            let (p, q) = (a.get(x, y), b.get(x, y));
            if (0..3).any(|i| (p[i] as i32 - q[i] as i32).abs() > 24) {
                n += 1;
            }
        }
    }
    n
}

#[test]
fn editor_camera_replaces_the_game_view_without_touching_the_scene() {
    let Some(mut app) = headless_editor(900, 520) else {
        return;
    };
    let game = entity_named(&app, "Main camera").unwrap();
    app.init_resource::<GameCameraActiveInRender>();
    app.add_system(Stage::Render, move |c| {
        let active = c.world.get::<&Camera3d>(game).unwrap().active;
        c.resources.expect_mut::<GameCameraActiveInRender>().0.push(active);
    });
    app.step_ticks(3);
    let game_img = render_to_image(&mut app).expect("capture");

    app.resources.expect_mut::<EditorCamera>().enabled = true;
    app.step_ticks(2);
    let cam = app.resources.expect::<EditorCamera>();
    let game_eye = app.world.get::<&GlobalTransform>(game).unwrap().0.w_axis.truncate();
    assert!((cam.eye() - game_eye).length() < 1e-3, "starts at the game view");
    // (Only its own axes, icons and outline are over the picture.)
    let seen = cam.view_camera(900.0 / 520.0).view_proj();
    let game_view = viewport::primary_camera(&app.world, 900.0 / 520.0).unwrap().view_proj();
    assert!(seen.abs_diff_eq(game_view, 1e-3), "no jump when enabled");

    // Orbit with a middle drag.
    let ppp = app.resources.expect::<EguiContext>().pixels_per_point();
    let start = Vec2::new(450.0, 260.0) / ppp;
    let input = app.resources.expect_mut::<Input>();
    input.inject_mouse_move(start * ppp);
    app.step_ticks(1);
    app.resources
        .expect_mut::<Input>()
        .inject_mouse_button_down(MouseButton::Middle);
    app.step_ticks(1);
    for i in 1..=5 {
        let p = start + Vec2::new(20.0 * i as f32, 8.0 * i as f32);
        app.resources.expect_mut::<Input>().inject_mouse_move(p * ppp);
        app.step_ticks(1);
    }
    app.resources
        .expect_mut::<Input>()
        .inject_mouse_button_up(MouseButton::Middle);
    app.step_ticks(1);
    let orbited = render_to_image(&mut app).expect("capture");
    maybe_save("editor_camera_orbit", &orbited);
    let diff = viewport_diff(&game_img, &orbited);
    assert!(diff > 2000, "editor view differs from the game view ({diff} px)");

    // Scene data never saw the game camera switched off; the renderer did.
    assert!(app.world.get::<&Camera3d>(game).unwrap().active);
    let in_render = &app.resources.expect::<GameCameraActiveInRender>().0;
    assert_eq!(&in_render[..3], &[true, true, true]);
    assert!(in_render[3..].iter().all(|a| !a), "{in_render:?}");
    let cam_entity = app.resources.expect::<EditorCamera>().entity().unwrap();
    assert!(app.world.satisfies::<&EditorInternal>(cam_entity));

    // Off again: the game view comes back and the editor camera entity is inactive.
    app.resources.expect_mut::<EditorCamera>().enabled = false;
    app.step_ticks(2);
    assert!(app.world.get::<&Camera3d>(game).unwrap().active);
    assert!(!app.world.get::<&Camera3d>(cam_entity).unwrap().active);
    assert!(*app.resources.expect::<GameCameraActiveInRender>().0.last().unwrap());
    let back = render_to_image(&mut app).expect("capture");
    assert!(viewport_diff(&game_img, &back) < 200, "game view restored");
}

#[test]
fn f_focuses_the_selection_and_picking_uses_the_editor_camera() {
    let Some((mut app, cube)) = editor_with_cube_selected() else {
        return;
    };
    app.resources.expect_mut::<EditorCamera>().enabled = true;
    app.step_ticks(1);
    {
        let cam = app.resources.expect_mut::<EditorCamera>();
        cam.target = Vec3::new(30.0, 4.0, -10.0);
        cam.distance = 80.0;
        cam.yaw = 0.7;
    }
    app.step_ticks(1);
    key_tap(&mut app, KeyCode::KeyF);
    let cam = app.resources.expect::<EditorCamera>();
    assert!(cam.target.length() < 1e-4, "pivot on the cube: {}", cam.target);
    let radius = (Vec3::splat(0.75)).length();
    let expected = camera::frame_distance(radius, 60f32.to_radians());
    assert!((cam.distance - expected).abs() < 1e-3, "{} vs {expected}", cam.distance);

    // Click the cube where the editor camera (not the game camera) shows it.
    let (view, ppp, screen) = view_of(&app, 900.0, 520.0);
    let game = viewport::primary_camera(&app.world, 900.0 / 520.0).unwrap();
    assert!(
        view.eye.distance(game.eye) > 1.0,
        "a different view than the game camera"
    );
    app.resources.expect_mut::<EditorState>().selected = None;
    let p = view.project(Vec3::ZERO, screen).unwrap();
    click_at(&mut app, p * ppp);
    assert_eq!(app.resources.expect::<EditorState>().selected, Some(cube));
}
