use super::PointerAction::*;
use super::*;
use crate::input::MouseButton::{Left, Right};
use TouchPhase::{Cancelled, Ended, Moved, Started};

const P: Vec2 = Vec2::new(100.0, 200.0);

/// A time and what happens at it: a touch, or `None` for a frame.
type Step = (f64, Option<(u64, TouchPhase, Vec2)>);

/// The actions of `steps` (a touch, or `None` for a frame at that time), one list per step.
fn run(t: &mut TouchPointer, steps: &[Step]) -> Vec<Vec<PointerAction>> {
    steps
        .iter()
        .map(|(now, touch)| {
            let mut out = Vec::new();
            match touch {
                Some((id, phase, p)) => t.touch(*id, *phase, *p, *now, &mut out),
                None => t.frame(*now, &mut out),
            }
            out
        })
        .collect()
}

/// A tap whose down and up arrive between two frames (`adb shell input tap`, a quick finger):
/// the pointer is placed, then the press, the release and the leave take a frame each.
#[test]
fn a_tap_is_a_hover_then_a_click_over_three_frames() {
    let mut t = TouchPointer::default();
    let got = run(
        &mut t,
        &[
            (0.0, Some((1, Started, P))),
            (0.001, Some((1, Ended, P))),
            (0.016, None),
            (0.033, None),
            (0.05, None),
            (0.066, None),
        ],
    );
    assert_eq!(
        got,
        vec![
            vec![Place(P)],
            vec![Move(P)],
            vec![Down(Left)],
            vec![Up(Left)],
            vec![Leave],
            vec![]
        ]
    );
    assert!(!t.active());
}

/// The press of a finger that stays down comes on the first frame after it, not with it.
#[test]
fn the_press_waits_for_the_next_frame_and_a_drag_is_a_left_drag() {
    let mut t = TouchPointer::default();
    let to = P + Vec2::new(80.0, 0.0);
    let got = run(
        &mut t,
        &[
            (0.0, Some((7, Started, P))),
            (0.016, None),
            (0.02, Some((7, Moved, to))),
            (0.033, None),
            // Long after: a drag is no long press.
            (2.0, None),
            (2.1, Some((7, Ended, to))),
            (2.116, None),
            (2.133, None),
        ],
    );
    assert_eq!(
        got,
        vec![
            vec![Place(P)],
            vec![Down(Left)],
            vec![Move(to)],
            vec![],
            vec![],
            vec![Move(to)],
            vec![Up(Left)],
            vec![Leave]
        ]
    );
}

/// A still finger: one right click after the long-press time, the left button still down;
/// the lift lets it go without a left click.
#[test]
fn a_long_press_is_one_right_click() {
    let mut t = TouchPointer::default();
    let near = P + Vec2::new(3.0, -4.0);
    let got = run(
        &mut t,
        &[
            (0.0, Some((1, Started, P))),
            (0.016, None),
            (0.2, Some((1, Moved, near))),
            (0.4, None),
            (0.52, None),
            (0.54, None),
            (1.5, None),
            (1.6, Some((1, Ended, near))),
            (1.62, None),
        ],
    );
    assert_eq!(
        got,
        vec![
            vec![Place(P)],
            vec![Down(Left)],
            vec![Move(near)],
            vec![],
            vec![Down(Right)],
            vec![Up(Right)],
            vec![],
            vec![Move(near)],
            vec![Cancel(Left)]
        ]
    );
}

/// The app is suspended with a finger down and its end never comes: after the reset
/// nothing is held, and the next finger (a new id, as on iOS) is a tap, not a pinch.
#[test]
fn a_reset_forgets_the_fingers_that_were_down() {
    let mut t = TouchPointer::default();
    let mut out = Vec::new();
    t.touch(1, Started, P, 0.0, &mut out);
    t.frame(0.016, &mut out);
    out.clear();
    t.reset(&mut out);
    assert_eq!(out, vec![Cancel(Left), Leave]);
    assert!(!t.active());
    // Long after (the time in the background): no long press of the forgotten finger.
    out.clear();
    t.frame(60.0, &mut out);
    assert_eq!(out, vec![]);
    let got = run(
        &mut t,
        &[
            (60.1, Some((2, Started, P))),
            (60.101, Some((2, Ended, P))),
            (60.116, None),
            (60.133, None),
            (60.15, None),
        ],
    );
    assert_eq!(
        got,
        vec![
            vec![Place(P)],
            vec![Move(P)],
            vec![Down(Left)],
            vec![Up(Left)],
            vec![Leave]
        ]
    );
    // A reset in a pinch, and one with nothing down, which does nothing.
    t.touch(3, Started, P, 61.0, &mut out);
    t.touch(4, Started, P + Vec2::X * 100.0, 61.001, &mut out);
    out.clear();
    t.reset(&mut out);
    assert_eq!(out, vec![GestureEnd, Leave]);
    out.clear();
    t.reset(&mut out);
    assert_eq!(out, vec![]);
}

/// Spreading two fingers turns the wheel up, closing them down; the first finger's press is
/// cancelled (no click), and the finger left after the pinch does nothing.
#[test]
fn a_pinch_is_the_wheel_and_never_a_click() {
    let mut t = TouchPointer::default();
    let (a, b) = (Vec2::new(400.0, 300.0), Vec2::new(600.0, 300.0));
    let wide = Vec2::new(820.5, 300.0);
    let mut out = Vec::new();
    t.touch(1, Started, a, 0.0, &mut out);
    t.frame(0.016, &mut out);
    t.touch(2, Started, b, 0.02, &mut out);
    assert_eq!(
        out,
        vec![
            Place(a),
            Down(Left),
            Cancel(Left),
            Place((a + b) * 0.5),
            GestureStart((a + b) * 0.5)
        ]
    );
    out.clear();
    // 200 px apart to 420.5: 1.05^15.2.
    t.touch(2, Moved, wide, 0.05, &mut out);
    let lines: f32 = out
        .iter()
        .filter_map(|a| match a {
            Wheel(l) => Some(*l),
            _ => None,
        })
        .sum();
    assert!((lines - 15.23).abs() < 0.05, "{lines}");
    assert!(out.contains(&Place((a + wide) * 0.5)));
    out.clear();
    t.touch(2, Moved, b, 0.08, &mut out);
    assert!(matches!(out[2], Wheel(l) if (l + 15.23).abs() < 0.05), "{out:?}");
    out.clear();
    // One finger lifts; the other moves about and lifts: no button at all.
    t.touch(2, Ended, b, 0.1, &mut out);
    t.frame(0.116, &mut out);
    t.touch(1, Moved, a + Vec2::splat(90.0), 0.2, &mut out);
    t.frame(1.0, &mut out);
    t.touch(1, Ended, a, 1.1, &mut out);
    t.frame(1.116, &mut out);
    t.frame(1.133, &mut out);
    assert_eq!(out, vec![GestureEnd, Leave]);
    assert!(!t.active());
}

/// A second finger before the first frame: the press that waited never happens.
#[test]
fn a_second_finger_drops_a_press_that_was_still_waiting() {
    let mut t = TouchPointer::default();
    let mut out = Vec::new();
    t.touch(1, Started, P, 0.0, &mut out);
    t.touch(2, Started, P + Vec2::X * 100.0, 0.001, &mut out);
    t.frame(0.016, &mut out);
    assert!(!out.iter().any(|a| matches!(a, Down(_) | Up(_) | Cancel(_))), "{out:?}");
}

/// Two taps faster than the frames: both clicks arrive, each press before its release.
#[test]
fn a_double_tap_keeps_both_clicks_in_order() {
    let mut t = TouchPointer::default();
    let mut out = Vec::new();
    t.touch(1, Started, P, 0.0, &mut out);
    t.touch(1, Ended, P, 0.001, &mut out);
    t.touch(2, Started, P, 0.002, &mut out);
    t.touch(2, Ended, P, 0.003, &mut out);
    for frame in 1..=4 {
        t.frame(frame as f64 * 0.016, &mut out);
    }
    let buttons: Vec<_> = out.iter().filter(|a| matches!(a, Down(_) | Up(_))).copied().collect();
    assert_eq!(buttons, vec![Down(Left), Up(Left), Down(Left), Up(Left)]);
    assert_eq!(out.last(), Some(&Leave));
}

/// A touch the system takes away (a gesture of its own) lets go without a click.
#[test]
fn a_cancelled_touch_is_no_click() {
    let mut t = TouchPointer::default();
    let got = run(
        &mut t,
        &[
            (0.0, Some((1, Started, P))),
            (0.016, None),
            (0.1, Some((1, Cancelled, P))),
            (0.116, None),
            (0.133, None),
        ],
    );
    assert_eq!(got[3], vec![Cancel(Left)]);
    assert_eq!(got[4], vec![Leave]);
    // Cancelled before its press: nothing but the pointer coming and going.
    let got = run(
        &mut t,
        &[
            (1.0, Some((2, Started, P))),
            (1.001, Some((2, Cancelled, P))),
            (1.016, None),
        ],
    );
    assert_eq!(got, vec![vec![Place(P)], vec![Move(P)], vec![Leave]]);
}

/// What two fingers did, summed over `out`: (zoom, turn in radians, pan).
fn gesture(out: &[PointerAction]) -> (f32, f32, Vec2) {
    out.iter().fold((1.0, 0.0, Vec2::ZERO), |(z, r, p), a| match a {
        Gesture { zoom, rotate, pan, .. } => (z * zoom, r + rotate, p + *pan),
        _ => (z, r, p),
    })
}

/// Two fingers down at `a` and `b`, the first one's frame between them.
fn two_fingers(t: &mut TouchPointer, a: Vec2, b: Vec2) {
    let mut out = Vec::new();
    t.touch(1, Started, a, 0.0, &mut out);
    t.frame(0.016, &mut out);
    t.touch(2, Started, b, 0.02, &mut out);
    assert_eq!(out.last(), Some(&GestureStart((a + b) * 0.5)), "{out:?}");
}

/// Both fingers moving apart: the zoom is the ratio of the distances, with no turn and no
/// pan left over; without `pinch_wheel` the wheel stays still.
#[test]
fn a_pinch_is_a_zoom_gesture_and_the_wheel_only_when_asked() {
    let mut t = TouchPointer::new(TouchPointerConfig {
        pinch_wheel: false,
        ..Default::default()
    });
    let (a, b) = (Vec2::new(400.0, 300.0), Vec2::new(600.0, 300.0));
    two_fingers(&mut t, a, b);
    let mut out = Vec::new();
    for step in 1..=10 {
        let d = Vec2::X * 10.0 * step as f32;
        t.touch(1, Moved, a - d, 0.02 + step as f64 * 0.01, &mut out);
        t.touch(2, Moved, b + d, 0.025 + step as f64 * 0.01, &mut out);
    }
    let (zoom, turn, pan) = gesture(&out);
    assert!((zoom - 2.0).abs() < 1e-3, "{zoom}");
    assert!(turn.abs() < 1e-4 && pan.length() < 1e-3, "{turn} {pan}");
    assert!(!out.iter().any(|a| matches!(a, Wheel(_))), "{out:?}");
    out.clear();
    t.touch(1, Ended, a, 0.5, &mut out);
    assert_eq!(out, vec![GestureEnd]);
}

/// The fingers turn a quarter round their middle, clockwise on the screen: a quarter turn,
/// positive, with the zoom and the pan as they were.
#[test]
fn a_twist_is_a_turn_gesture() {
    let mut t = TouchPointer::default();
    let c = Vec2::new(500.0, 300.0);
    let at = |angle: f32| Vec2::new(angle.cos(), angle.sin()) * 100.0;
    two_fingers(&mut t, c - at(0.0), c + at(0.0));
    let mut out = Vec::new();
    for step in 1..=9 {
        // y points down: a growing angle is clockwise to the eye.
        let angle = (step as f32 * 10.0).to_radians();
        t.touch(1, Moved, c - at(angle), step as f64 * 0.01 + 0.02, &mut out);
        t.touch(2, Moved, c + at(angle), step as f64 * 0.01 + 0.025, &mut out);
    }
    let (zoom, turn, pan) = gesture(&out);
    assert!((turn - std::f32::consts::FRAC_PI_2).abs() < 1e-3, "{turn}");
    assert!((zoom - 1.0).abs() < 1e-3 && pan.length() < 1e-2, "{zoom} {pan}");
}

/// Both fingers move the same way: the pan is that way, with no zoom and no turn.
#[test]
fn two_fingers_moving_together_are_a_pan_gesture() {
    let mut t = TouchPointer::default();
    let (a, b) = (Vec2::new(400.0, 300.0), Vec2::new(600.0, 320.0));
    two_fingers(&mut t, a, b);
    let mut out = Vec::new();
    for step in 1..=8 {
        let d = Vec2::new(0.0, -15.0 * step as f32);
        t.touch(1, Moved, a + d, step as f64 * 0.01 + 0.02, &mut out);
        t.touch(2, Moved, b + d, step as f64 * 0.01 + 0.025, &mut out);
    }
    let (zoom, turn, pan) = gesture(&out);
    assert!((pan - Vec2::new(0.0, -120.0)).length() < 1e-2, "{pan}");
    assert!((zoom - 1.0).abs() < 1e-3 && turn.abs() < 1e-3, "{zoom} {turn}");
    assert_eq!(
        out.iter().rev().find_map(|a| match a {
            Gesture { center, .. } => Some(*center),
            _ => None,
        }),
        Some((a + b) * 0.5 + Vec2::new(0.0, -120.0))
    );
}

fn on_move() -> TouchPointer {
    TouchPointer::new(TouchPointerConfig {
        press_on_move: true,
        ..Default::default()
    })
}

/// `press_on_move`: a finger that stays where it is presses nothing. After the long-press
/// time it is one right click, and the lift is no click either.
#[test]
fn with_press_on_move_a_still_finger_is_the_right_click_alone() {
    let mut t = on_move();
    let near = P + Vec2::new(3.0, -4.0);
    let got = run(
        &mut t,
        &[
            (0.0, Some((1, Started, P))),
            (0.016, None),
            (0.2, Some((1, Moved, near))),
            (0.4, None),
            (0.52, None),
            (0.54, None),
            (1.5, None),
            (1.6, Some((1, Ended, near))),
            (1.62, None),
            (1.64, None),
        ],
    );
    assert_eq!(
        got,
        vec![
            vec![Place(P)],
            vec![],
            vec![Move(near)],
            vec![],
            vec![Down(Right)],
            vec![Up(Right)],
            vec![],
            vec![Move(near)],
            vec![],
            vec![Leave]
        ]
    );
    assert!(!t.active());
}

/// `press_on_move`: a tap is still a click, made when the finger lifts.
#[test]
fn with_press_on_move_a_tap_clicks_on_the_lift() {
    let mut t = on_move();
    let got = run(
        &mut t,
        &[
            (0.0, Some((1, Started, P))),
            (0.016, None),
            (0.033, None),
            (0.1, Some((1, Ended, P))),
            (0.116, None),
            (0.133, None),
            (0.15, None),
        ],
    );
    assert_eq!(
        got,
        vec![
            vec![Place(P)],
            vec![],
            vec![],
            vec![Move(P)],
            vec![Down(Left)],
            vec![Up(Left)],
            vec![Leave]
        ]
    );
    // Two taps faster than the frames: both clicks, in order.
    let mut out = Vec::new();
    t.touch(1, Started, P, 1.0, &mut out);
    t.touch(1, Ended, P, 1.001, &mut out);
    t.touch(2, Started, P, 1.002, &mut out);
    t.touch(2, Ended, P, 1.003, &mut out);
    for frame in 1..=4 {
        t.frame(1.0 + frame as f64 * 0.016, &mut out);
    }
    let buttons: Vec<_> = out.iter().filter(|a| matches!(a, Down(_) | Up(_))).copied().collect();
    assert_eq!(buttons, vec![Down(Left), Up(Left), Down(Left), Up(Left)]);
}

/// `press_on_move`: a finger that leaves the slop presses where it went down, on the next
/// frame, and drags from there; however long it then rests, that is no long press.
#[test]
fn with_press_on_move_a_drag_presses_where_the_finger_went_down() {
    let mut t = on_move();
    let (near, far, farther) = (P + Vec2::X * 6.0, P + Vec2::X * 40.0, P + Vec2::X * 90.0);
    let got = run(
        &mut t,
        &[
            (0.0, Some((7, Started, P))),
            (0.016, None),
            (0.02, Some((7, Moved, near))),
            (0.03, Some((7, Moved, far))),
            (0.031, Some((7, Moved, farther))),
            (0.033, None),
            (0.04, Some((7, Moved, far))),
            (2.0, None),
            (2.1, Some((7, Ended, far))),
            (2.116, None),
            (2.133, None),
        ],
    );
    assert_eq!(
        got,
        vec![
            vec![Place(P)],
            vec![],
            vec![Move(near)],
            vec![Move(P)],
            vec![],
            vec![Down(Left), Move(farther)],
            vec![Move(far)],
            vec![],
            vec![Move(far)],
            vec![Up(Left)],
            vec![Leave]
        ]
    );
    // A flick that is over before its press: the press, the place it ended, the release.
    let got = run(
        &mut t,
        &[
            (3.0, Some((8, Started, P))),
            (3.001, Some((8, Moved, far))),
            (3.002, Some((8, Ended, farther))),
            (3.016, None),
            (3.033, None),
        ],
    );
    assert_eq!(
        got,
        vec![
            vec![Place(P)],
            vec![Move(P)],
            vec![],
            vec![Down(Left), Move(farther)],
            vec![Up(Left)]
        ]
    );
    // A second finger before the press: no button at all.
    let mut out = Vec::new();
    t.touch(1, Started, P, 4.0, &mut out);
    t.touch(1, Moved, far, 4.001, &mut out);
    t.touch(2, Started, farther, 4.002, &mut out);
    t.frame(4.016, &mut out);
    assert!(!out.iter().any(|a| matches!(a, Down(_) | Up(_) | Cancel(_))), "{out:?}");
}

/// [`TouchMouse`] is the path of a finger into [`Input`]: off, a touch is only a touch;
/// on, the same calls move the mouse, and two fingers are [`Input::gesture`] with this
/// frame's zoom, until the frame after they lift.
#[test]
fn touch_mouse_feeds_the_mouse_and_the_gesture_of_input() {
    let mut input = Input::default();
    let mut mouse = TouchMouse::default();
    mouse.touch_at(&mut input, 1, Started, P, 0.0);
    assert_eq!(input.touches().len(), 1);
    assert_eq!(input.mouse_position(), None);
    mouse.touch_at(&mut input, 1, Ended, P, 0.01);
    input.end_frame();

    mouse.enabled = true;
    mouse.scale = 2.0;
    mouse.pointer.config.pinch_wheel = false;
    let (a, b) = (Vec2::new(400.0, 300.0), Vec2::new(600.0, 300.0));
    mouse.touch_at(&mut input, 1, Started, a, 1.0);
    assert_eq!(mouse.pointer.config.slop, 20.0);
    assert_eq!(input.mouse_position(), Some(a));
    mouse.frame_at(&mut input, 1.016);
    assert!(input.mouse_pressed(MouseButton::Left));
    input.end_frame();
    mouse.touch_at(&mut input, 2, Started, b, 1.02);
    assert!(!input.mouse_pressed(MouseButton::Left));
    let g = *input.gesture().expect("two fingers are a gesture");
    assert!(g.just_started && g.start == (a + b) * 0.5 && g.zoom == 1.0);
    mouse.frame_at(&mut input, 1.033);
    input.end_frame();
    mouse.touch_at(&mut input, 2, Moved, Vec2::new(700.0, 300.0), 1.04);
    mouse.touch_at(&mut input, 2, Moved, Vec2::new(800.0, 300.0), 1.045);
    let g = *input.gesture().unwrap();
    assert!(!g.just_started && (g.zoom - 2.0).abs() < 1e-4, "{g:?}");
    assert_eq!((g.pan, g.center), (Vec2::new(100.0, 0.0), Vec2::new(600.0, 300.0)));
    assert_eq!(input.wheel_delta(), Vec2::ZERO);
    input.end_frame();
    // A frame with still fingers: the gesture is there and did nothing.
    let g = *input.gesture().unwrap();
    assert_eq!((g.zoom, g.rotate, g.pan), (1.0, 0.0, Vec2::ZERO));
    mouse.touch_at(&mut input, 2, Moved, Vec2::new(600.0, 300.0), 1.06);
    mouse.touch_at(&mut input, 2, Ended, Vec2::new(600.0, 300.0), 1.07);
    // The frame of the lift still has what the fingers did last.
    assert!((input.gesture().unwrap().zoom - 0.5).abs() < 1e-4);
    input.end_frame();
    assert_eq!(input.gesture(), None);
    // A reset in a gesture ends it too.
    mouse.touch_at(&mut input, 1, Ended, a, 1.1);
    mouse.touch_at(&mut input, 3, Started, a, 2.0);
    mouse.touch_at(&mut input, 4, Started, b, 2.01);
    assert!(input.gesture().is_some());
    mouse.reset(&mut input);
    input.end_frame();
    assert_eq!(input.gesture(), None);
    assert!(input.touches().is_empty() && input.mouse_position().is_none());
}

/// `press_on_move`: a finger that rests through the long press and then goes is a drag
/// all the same (the right click came first): the press where it went down, the release
/// when it lifts.
#[test]
fn with_press_on_move_a_hold_and_then_a_drag_is_a_drag() {
    let mut t = on_move();
    let far = P + Vec2::X * 60.0;
    let got = run(
        &mut t,
        &[
            (0.0, Some((1, Started, P))),
            (0.52, None),
            (0.54, None),
            (0.8, Some((1, Moved, far))),
            (0.816, None),
            (0.9, Some((1, Moved, P + Vec2::X * 90.0))),
            (1.6, Some((1, Ended, far))),
            (1.62, None),
            (1.64, None),
        ],
    );
    assert_eq!(
        got,
        vec![
            vec![Place(P)],
            vec![Down(Right)],
            vec![Up(Right)],
            vec![Move(P)],
            vec![Down(Left), Move(far)],
            vec![Move(P + Vec2::X * 90.0)],
            vec![Move(far)],
            vec![Up(Left)],
            vec![Leave]
        ]
    );
    assert!(!t.active());
}

fn two_thumbs() -> TouchPointer {
    let mut t = TouchPointer::new(TouchPointerConfig {
        press_on_move: true,
        pinch_wheel: false,
        side_tap: true,
        ..Default::default()
    });
    t.tap_zones = vec![[Vec2::new(1400.0, 600.0), Vec2::new(1600.0, 700.0)]];
    t
}

const BUTTON: Vec2 = Vec2::new(1500.0, 650.0);

/// One thumb steers (a drag), the other taps a button: the mouse lets go without a click,
/// clicks the button, and comes back to the steering thumb, pressed again where that thumb
/// is by then. No gesture, and the steering goes on.
#[test]
fn a_side_tap_clicks_and_the_first_fingers_drag_goes_on() {
    let mut t = two_thumbs();
    let (a, b, c, d) = (
        Vec2::new(300.0, 400.0),
        Vec2::new(400.0, 400.0),
        Vec2::new(420.0, 380.0),
        Vec2::new(450.0, 380.0),
    );
    let got = run(
        &mut t,
        &[
            (0.0, Some((1, Started, a))),
            (0.01, Some((1, Moved, b))),
            (0.016, None),
            (1.0, Some((2, Started, BUTTON))),
            (1.01, Some((2, Moved, BUTTON + Vec2::splat(30.0)))),
            (1.02, Some((1, Moved, c))),
            (1.08, Some((2, Ended, BUTTON + Vec2::splat(30.0)))),
            (1.09, Some((1, Moved, d))),
            (1.1, None),
            (1.116, None),
            (1.133, None),
            (1.14, Some((1, Moved, c))),
            (1.15, None),
        ],
    );
    assert!(t.press_resumed(), "the press after the visit is the old drag's");
    let mut got = got;
    got.extend(run(
        &mut t,
        &[
            (1.2, Some((1, Moved, d))),
            (2.0, Some((1, Ended, d))),
            (2.016, None),
            (2.033, None),
        ],
    ));
    assert!(!t.press_resumed());
    assert_eq!(
        got,
        vec![
            vec![Place(a)],
            vec![Move(a)],
            vec![Down(Left), Move(b)],
            vec![],
            vec![],
            vec![Move(c)],
            vec![Cancel(Left), Place(BUTTON)],
            vec![],
            vec![Down(Left)],
            vec![Up(Left)],
            vec![Place(d)],
            vec![],
            vec![Down(Left), Move(c)],
            vec![Move(d)],
            vec![Move(d)],
            vec![Up(Left)],
            vec![Leave]
        ]
    );
    assert!(!t.active());
}

/// Off the buttons: while the first finger drags, a second that taps is a click there (a
/// target picked while steering); one that travels is a pinch after all, and two fingers
/// that land together are a pinch as before.
#[test]
fn off_the_zones_a_side_finger_taps_only_while_the_first_drags() {
    let world = Vec2::new(900.0, 300.0);
    let (a, b) = (Vec2::new(300.0, 400.0), Vec2::new(400.0, 400.0));
    let drag = |t: &mut TouchPointer| {
        let mut out = Vec::new();
        t.touch(1, Started, a, 0.0, &mut out);
        t.touch(1, Moved, b, 0.01, &mut out);
        t.frame(0.016, &mut out);
    };
    // A tap on the world.
    let mut t = two_thumbs();
    drag(&mut t);
    let mut out = Vec::new();
    t.touch(2, Started, world, 1.0, &mut out);
    t.touch(2, Ended, world, 1.05, &mut out);
    for frame in 1..=5 {
        t.frame(1.05 + frame as f64 * 0.016, &mut out);
    }
    assert_eq!(
        out,
        vec![Cancel(Left), Place(world), Down(Left), Up(Left), Place(b), Down(Left)]
    );
    // It travels: a pinch.
    let mut t = two_thumbs();
    drag(&mut t);
    let mut out = Vec::new();
    t.touch(2, Started, world, 1.0, &mut out);
    assert_eq!(out, vec![]);
    t.touch(2, Moved, world + Vec2::X * 40.0, 1.02, &mut out);
    let mid = (b + world + Vec2::X * 40.0) * 0.5;
    assert_eq!(out, vec![Cancel(Left), Place(mid), GestureStart(mid)]);
    // Together, the first one still: a pinch at once.
    let mut t = two_thumbs();
    let mut out = Vec::new();
    t.touch(1, Started, a, 0.0, &mut out);
    t.touch(2, Started, world, 0.03, &mut out);
    assert_eq!(out.last(), Some(&GestureStart((a + world) * 0.5)));
    // A still first finger and a second on a button: the button's click, and no press of
    // the first.
    let mut t = two_thumbs();
    let mut out = Vec::new();
    t.touch(1, Started, a, 0.0, &mut out);
    t.frame(0.016, &mut out);
    t.touch(2, Started, BUTTON, 0.1, &mut out);
    t.touch(2, Ended, BUTTON, 0.15, &mut out);
    for frame in 1..=5 {
        t.frame(0.15 + frame as f64 * 0.016, &mut out);
    }
    assert_eq!(out, vec![Place(a), Place(BUTTON), Down(Left), Up(Left), Place(a)]);
    // Without `side_tap` a second finger is a gesture wherever it lands.
    let mut t = on_move();
    t.tap_zones = vec![[Vec2::new(1400.0, 600.0), Vec2::new(1600.0, 700.0)]];
    drag(&mut t);
    let mut out = Vec::new();
    t.touch(2, Started, BUTTON, 1.0, &mut out);
    assert_eq!(out.last(), Some(&GestureStart((b + BUTTON) * 0.5)));
}

/// The ends of a side tap that come in another order: the first finger lifts while the
/// second is down (the second is the pointer from there and its lift a tap), the first
/// lifts while the mouse is at the tap (the click is made, nothing is pressed again, and
/// the lift of a drag is no click on the world), and a reset in the middle holds nothing.
#[test]
fn a_side_tap_survives_the_first_finger_lifting() {
    let (a, b) = (Vec2::new(300.0, 400.0), Vec2::new(400.0, 400.0));
    let mut t = two_thumbs();
    let mut out = Vec::new();
    t.touch(1, Started, a, 0.0, &mut out);
    t.touch(1, Moved, b, 0.01, &mut out);
    t.frame(0.016, &mut out);
    t.touch(2, Started, BUTTON, 1.0, &mut out);
    out.clear();
    t.touch(1, Ended, b, 1.02, &mut out);
    t.frame(1.033, &mut out);
    t.touch(2, Ended, BUTTON, 1.05, &mut out);
    for frame in 1..=3 {
        t.frame(1.05 + frame as f64 * 0.016, &mut out);
    }
    assert_eq!(
        out,
        vec![
            Move(b),
            Up(Left),
            Place(BUTTON),
            Move(BUTTON),
            Down(Left),
            Up(Left),
            Leave
        ]
    );
    assert!(!t.active());

    let mut out = Vec::new();
    t.touch(1, Started, a, 2.0, &mut out);
    t.touch(1, Moved, b, 2.01, &mut out);
    t.frame(2.016, &mut out);
    t.touch(2, Started, BUTTON, 3.0, &mut out);
    t.touch(2, Ended, BUTTON, 3.05, &mut out);
    out.clear();
    t.touch(1, Ended, b, 3.06, &mut out);
    for frame in 1..=3 {
        t.frame(3.06 + frame as f64 * 0.016, &mut out);
    }
    assert_eq!(out, vec![Down(Left), Up(Left), Move(b), Leave]);
    assert!(!t.active());

    let mut out = Vec::new();
    t.touch(1, Started, a, 4.0, &mut out);
    t.touch(1, Moved, b, 4.01, &mut out);
    t.frame(4.016, &mut out);
    t.touch(2, Started, BUTTON, 5.0, &mut out);
    t.touch(2, Ended, BUTTON, 5.05, &mut out);
    t.frame(5.066, &mut out);
    out.clear();
    t.reset(&mut out);
    assert_eq!(out, vec![Cancel(Left), Leave]);
    out.clear();
    t.frame(6.0, &mut out);
    assert_eq!(out, vec![]);
    assert!(!t.active());
}

/// One finger of a pinch lifts: the pointer leaves on the next frame though a finger is
/// still down, and a finger put down again makes a new gesture with the one that stayed,
/// from where that one is by now.
#[test]
fn a_finger_put_back_after_a_pinch_is_a_new_gesture() {
    let mut t = TouchPointer::default();
    let (a, b) = (Vec2::new(400.0, 300.0), Vec2::new(600.0, 300.0));
    two_fingers(&mut t, a, b);
    let mut out = Vec::new();
    t.touch(2, Ended, b, 0.1, &mut out);
    t.frame(0.116, &mut out);
    assert_eq!(out, vec![GestureEnd, Leave]);
    out.clear();
    let moved = a + Vec2::Y * 50.0;
    t.touch(1, Moved, moved, 0.2, &mut out);
    t.touch(3, Started, b, 0.3, &mut out);
    assert_eq!(out, vec![Place((moved + b) * 0.5), GestureStart((moved + b) * 0.5)]);
    out.clear();
    t.touch(1, Ended, moved, 0.4, &mut out);
    t.touch(3, Ended, b, 0.41, &mut out);
    t.frame(0.416, &mut out);
    assert_eq!(out, vec![GestureEnd, Leave]);
    assert!(!t.active());
}
