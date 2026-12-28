//! A mouse and a touch screen on the same computer.

use space3d_core::glam::Vec2;
use space3d_platform::touch_pointer::TouchMouse;
use space3d_platform::{Input, MouseButton, TouchPhase};

const REST: Vec2 = Vec2::new(30.0, 40.0);
const FINGER: Vec2 = Vec2::new(200.0, 100.0);

#[test]
fn a_finger_takes_a_resting_mouse_away_until_it_moves() {
    let mut input = Input::default();
    let mut fingers = TouchMouse::default();
    input.inject_mouse_move(REST);
    fingers.touch(&mut input, 1, TouchPhase::Started, FINGER);
    assert_eq!(input.mouse_position(), None);
    assert_eq!(input.touches().len(), 1);
    fingers.touch(&mut input, 1, TouchPhase::Ended, FINGER);
    input.end_frame();
    input.inject_mouse_move(REST);
    assert_eq!(input.mouse_position(), Some(REST));
    assert_eq!(input.mouse_delta(), Vec2::ZERO, "no jump");
}

#[test]
fn a_mouse_that_holds_a_button_stays() {
    let mut input = Input::default();
    input.inject_mouse_move(REST);
    input.inject_mouse_button_down(MouseButton::Left);
    TouchMouse::default().touch(&mut input, 1, TouchPhase::Started, FINGER);
    assert_eq!(input.mouse_position(), Some(REST));
}
