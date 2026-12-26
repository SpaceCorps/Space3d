//! What the mouse does in the view: selecting, boxes, zooming and the axes in the corner.

use crate::{COMMAND_KEY, Editor, LEVEL, id};
use serde_json::json;
use space3d_axis_widget::{AxisWidget, End};
use space3d_core::Transform;
use space3d_core::glam::{Quat, Vec2, Vec3};
use space3d_editor::EditorCamera;
use space3d_platform::{Input, KeyCode, MouseButton};

const SCREEN: Vec2 = Vec2::new(1280.0, 720.0);

/// Three crates in a row, a floor under them, a lamp and an empty thing with nothing in it.
const ROW: &str = r#"(entities: [
    (id: "00000000-0000-0000-0000-000000000001", components: {
        "Name": "left",
        "Transform": {"translation": [-3.0, 0.5, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]},
        "MeshSource": {"Cube": {"size": 1.0}},
    }),
    (id: "00000000-0000-0000-0000-000000000002", components: {
        "Name": "middle",
        "Transform": {"translation": [0.0, 0.5, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]},
        "MeshSource": {"Cube": {"size": 1.0}},
    }),
    (id: "00000000-0000-0000-0000-000000000003", components: {
        "Name": "right",
        "Transform": {"translation": [3.0, 0.5, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]},
        "MeshSource": {"Cube": {"size": 1.0}},
    }),
    (id: "00000000-0000-0000-0000-000000000004", components: {
        "Name": "floor",
        "Transform": {"translation": [0.0, 0.0, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]},
        "MeshSource": {"Plane": {"size": 60.0}},
    }),
    (id: "00000000-0000-0000-0000-000000000005", components: {
        "Name": "lamp",
        "Transform": {"translation": [0.0, 3.0, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]},
        "PointLight": {"color": [1.0, 0.8, 0.5], "intensity": 5.0, "range": 8.0},
    }),
    (id: "00000000-0000-0000-0000-000000000006", components: {
        "Name": "spawn",
        "Transform": {"translation": [3.0, 3.0, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]},
    }),
])"#;

/// The row from the front, a little from above, with everything in view.
fn row() -> Editor {
    let mut editor = Editor::with(ROW);
    let camera = editor.app.resources.expect_mut::<EditorCamera>();
    camera.target = Vec3::new(0.0, 1.5, 0.0);
    (camera.yaw, camera.pitch, camera.distance) = (0.0, -0.2, 12.0);
    editor.quiet();
    editor
}

impl Editor {
    /// Where a point is on the screen.
    fn on_screen(&self, point: Vec3) -> Vec2 {
        let shown = self.camera().view_camera(SCREEN.x / SCREEN.y);
        shown.project(point, SCREEN).expect("in view")
    }

    fn at(&self, name: &str) -> Vec2 {
        self.on_screen(self.component::<Transform>(name).translation)
    }

    fn input(&mut self) -> &mut Input {
        self.app.resources.expect_mut::<Input>()
    }

    fn point(&mut self, to: Vec2) {
        self.input().inject_mouse_move(to);
        self.frames(1);
    }

    fn drag(&mut self, button: MouseButton, from: Vec2, to: Vec2) {
        self.point(from);
        self.input().inject_mouse_button_down(button);
        self.frames(1);
        for i in 1..=4 {
            self.point(from.lerp(to, i as f32 / 4.0));
        }
        self.input().inject_mouse_button_up(button);
        self.frames(2);
    }

    fn click(&mut self, at: Vec2) {
        self.drag(MouseButton::Left, at, at);
    }

    fn holding(&mut self, key: KeyCode, f: impl FnOnce(&mut Self)) {
        self.input().inject_key_down(key);
        self.frames(1);
        f(self);
        self.input().inject_key_up(key);
        self.frames(1);
    }

    fn selected(&mut self) -> Vec<String> {
        let everything = self.everything();
        let ids = Self::last(&everything, "selection")["ids"].as_array().unwrap().clone();
        let mut ids: Vec<String> = ids.iter().map(|id| id.as_str().unwrap().to_owned()).collect();
        ids.sort();
        ids
    }
}

#[test]
fn a_click_selects_and_shift_or_ctrl_adds() {
    let mut editor = row();
    editor.click(editor.at("left"));
    assert_eq!(editor.selected(), [id(1)]);
    let right = editor.at("right");
    editor.holding(KeyCode::ShiftLeft, |e| e.click(right));
    assert_eq!(editor.selected(), [id(1), id(3)]);
    let left = editor.at("left");
    editor.holding(COMMAND_KEY, |e| e.click(left));
    assert_eq!(editor.selected(), [id(3)], "and takes away what is selected");
    editor.click(editor.on_screen(Vec3::new(-6.0, 7.0, 0.0)));
    assert!(editor.selected().is_empty(), "nothing is there");
}

#[test]
fn lights_and_empty_things_are_clicked_by_their_icons() {
    let mut editor = row();
    editor.click(editor.at("lamp") + Vec2::new(6.0, -5.0));
    assert_eq!(editor.selected(), [id(5)]);
    editor.click(editor.at("spawn"));
    assert_eq!(editor.selected(), [id(6)]);
    editor.done(json!({"command": "hide", "ids": [id(5)], "hidden": true}));
    editor.done(json!({"command": "select", "ids": []}));
    editor.click(editor.at("lamp"));
    assert!(editor.selected().is_empty(), "a hidden one is not there");
}

#[test]
fn a_box_selects_what_it_touches_and_not_the_floor_under_it() {
    let mut editor = row();
    let (left, middle) = (editor.at("left"), editor.at("middle"));
    let (from, to) = (left - Vec2::new(60.0, 50.0), middle + Vec2::new(5.0, 40.0));
    editor.drag(MouseButton::Left, from, to);
    assert_eq!(editor.selected(), [id(1), id(2)]);
    // Upwards and to the left, and more of them.
    let right = editor.at("right");
    let lamp = editor.at("lamp");
    editor.holding(KeyCode::ShiftLeft, |e| {
        e.drag(
            MouseButton::Left,
            right + Vec2::new(50.0, 30.0),
            right - Vec2::new(20.0, 30.0),
        );
    });
    assert_eq!(editor.selected(), [id(1), id(2), id(3)]);
    editor.drag(
        MouseButton::Left,
        lamp - Vec2::new(30.0, 30.0),
        lamp + Vec2::new(30.0, 5.0),
    );
    assert_eq!(editor.selected(), [id(5)], "by its icon");
    assert_eq!(editor.state()["canUndo"], false, "nothing was moved");
}

#[test]
fn escape_gives_up_a_box() {
    let mut editor = row();
    editor.click(editor.at("right"));
    let left = editor.at("left");
    editor.point(left - Vec2::new(60.0, 60.0));
    editor.input().inject_mouse_button_down(MouseButton::Left);
    editor.frames(1);
    editor.point(left + Vec2::new(60.0, 60.0));
    editor.tap(&[], KeyCode::Escape);
    editor.input().inject_mouse_button_up(MouseButton::Left);
    editor.frames(2);
    assert_eq!(editor.selected(), [id(3)], "as it was");
}

#[test]
fn a_drag_of_the_gizmo_moves_and_draws_no_box() {
    let mut editor = row();
    editor.click(editor.at("middle"));
    // On the arrow along x.
    let from = editor.on_screen(Vec3::new(0.9, 0.5, 0.0));
    editor.drag(MouseButton::Left, from, from + Vec2::new(80.0, 0.0));
    assert!(editor.x_of("middle") > 0.5, "{}", editor.x_of("middle"));
    assert_eq!(editor.selected(), [id(2)]);
    assert_eq!(editor.state()["undo"], "Move middle");
}

#[test]
fn the_wheel_goes_to_what_is_under_the_pointer() {
    let mut editor = row();
    let right = Vec3::new(3.0, 0.5, 0.0);
    let before = editor.on_screen(right);
    let far = editor.camera().distance;
    editor.point(before);
    for _ in 0..5 {
        editor.input().inject_wheel(Vec2::new(0.0, 1.0));
        editor.frames(1);
    }
    assert!(editor.camera().distance < far * 0.8);
    let after = editor.on_screen(right);
    assert!(after.distance(before) < 12.0, "{before} became {after}");
    for _ in 0..5 {
        editor.input().inject_wheel(Vec2::new(0.0, -1.0));
        editor.frames(1);
    }
    assert!((editor.camera().distance - far).abs() < 0.01);
    assert!(
        editor.camera().target.abs_diff_eq(Vec3::new(0.0, 1.5, 0.0), 0.01),
        "and back"
    );
}

#[test]
fn zooming_in_never_gets_stuck() {
    let mut editor = row();
    editor.point(SCREEN * 0.5);
    let eye = |e: &Editor| e.camera().view_camera(1.0).eye;
    for _ in 0..80 {
        editor.input().inject_wheel(Vec2::new(0.0, 2.0));
        editor.frames(1);
    }
    let near = eye(&editor);
    for _ in 0..20 {
        editor.input().inject_wheel(Vec2::new(0.0, 2.0));
        editor.frames(1);
    }
    assert!(eye(&editor).distance(near) > 0.5, "it goes on");
    assert!(eye(&editor).is_finite());
}

#[test]
fn two_fingers_that_spread_come_nearer() {
    let mut editor = row();
    editor.point(SCREEN * 0.5);
    let far = editor.camera().distance;
    // A browser tells a pinch as a wheel with Ctrl.
    editor.holding(KeyCode::ControlLeft, |e| {
        e.input().inject_wheel(Vec2::new(0.0, 0.25));
        e.frames(1);
    });
    let near = editor.camera().distance;
    assert!((near / far - (-0.1f32).exp()).abs() < 0.01, "{}", near / far);
    editor.holding(KeyCode::ControlLeft, |e| {
        e.input().inject_wheel(Vec2::new(0.0, 50.0));
        e.frames(1);
    });
    assert!(editor.camera().distance > near * 0.7, "one step is never a leap");
}

#[test]
fn right_drag_looks_and_the_keys_fly() {
    let mut editor = row();
    let (yaw, eye) = (editor.camera().yaw, editor.camera().view_camera(1.0).eye);
    let middle = SCREEN * 0.5;
    editor.point(middle);
    editor.input().inject_mouse_button_down(MouseButton::Right);
    editor.frames(1);
    editor.point(middle + Vec2::new(60.0, 0.0));
    assert_ne!(editor.camera().yaw, yaw);
    assert!(
        editor.camera().view_camera(1.0).eye.abs_diff_eq(eye, 1e-3),
        "it turns where it is"
    );
    let speed = editor.camera().fly_speed;
    editor.input().inject_wheel(Vec2::new(0.0, 2.0));
    editor.frames(1);
    assert!(editor.camera().fly_speed > speed, "the wheel makes it faster");
    editor.holding(KeyCode::KeyW, |e| e.frames(20));
    editor.input().inject_mouse_button_up(MouseButton::Right);
    editor.frames(1);
    assert!(editor.camera().view_camera(1.0).eye.distance(eye) > 0.5);
    assert_eq!(editor.state()["tool"], "translate");
    assert!(editor.selected().is_empty());
}

#[test]
fn the_axes_in_the_corner_turn_the_camera_and_select_nothing() {
    let mut editor = row();
    let target = editor.camera().target;
    let view = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(SCREEN.x, SCREEN.y));
    let ends = [0, 1, 2]
        .into_iter()
        .flat_map(|axis| [true, false].map(|positive| End { axis, positive }));
    for end in ends {
        let camera = editor.app.resources.expect_mut::<EditorCamera>();
        (camera.yaw, camera.pitch) = (0.6, -0.45);
        let turned = Quat::from_mat4(&camera.view_camera(1.0).view.inverse());
        let at = AxisWidget::in_corner(view, turned)
            .expect("there is room")
            .place_of(end);
        editor.frames(1);
        editor.click(Vec2::new(at.x, at.y));
        let camera = editor.camera();
        let away = (camera.view_camera(1.0).eye - camera.target).normalize();
        assert!(away.abs_diff_eq(end.direction(), 1e-3), "{end:?}: {away}");
        assert!(camera.target.abs_diff_eq(target, 1e-3));
    }
    assert!(editor.selected().is_empty());
}

#[test]
fn nothing_is_selected_through_the_view_while_the_game_runs() {
    let mut editor = Editor::with(LEVEL);
    editor.command("play");
    let at = editor.at("player");
    editor.click(at);
    editor.drag(MouseButton::Left, at - Vec2::splat(80.0), at + Vec2::splat(80.0));
    assert!(editor.selected().is_empty());
}
