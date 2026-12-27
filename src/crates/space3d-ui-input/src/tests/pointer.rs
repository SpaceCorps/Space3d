//! Pointer coordinates, capture, cancellation and touch events.

use super::*;

#[test]
fn mouse_click_text_and_wheel() {
    let mut t = InputTranslator::default();
    let mut input = Input::default();
    input.inject_mouse_move(Vec2::new(20.0, 40.0));
    input.inject_mouse_button_down(MouseButton::Left);
    input.inject_mouse_button_up(MouseButton::Left);
    input.inject_text("hi\u{8}");
    input.inject_wheel(Vec2::new(0.0, -1.0));
    let mut ev = Vec::new();
    t.translate(&input, 2.0, 0.0, "", &mut ev);
    assert!(ev.contains(&egui::Event::PointerMoved(egui::pos2(10.0, 20.0))));
    let presses: Vec<bool> = ev
        .iter()
        .filter_map(|e| match e {
            egui::Event::PointerButton { pressed, .. } => Some(*pressed),
            _ => None,
        })
        .collect();
    assert_eq!(presses, vec![true, false], "tap = press then release");
    assert!(ev.contains(&egui::Event::Text("hi".into())), "control chars filtered");
    assert!(ev.iter().any(|e| matches!(e, egui::Event::MouseWheel { .. })));
    // Unchanged position: no new move event.
    input.end_frame();
    ev.clear();
    t.translate(&input, 2.0, 0.0, "", &mut ev);
    assert!(ev.is_empty(), "{ev:?}");
    input.inject_mouse_left();
    t.translate(&input, 2.0, 0.0, "", &mut ev);
    assert_eq!(ev, vec![egui::Event::PointerGone]);
}

/// The pointer events of `ev`: moves, gone, `(button, pressed)` at a position.
#[derive(Debug, PartialEq)]
enum P {
    Moved(egui::Pos2),
    Gone,
    Button(egui::PointerButton, bool, egui::Pos2),
    Focused(bool),
}

fn pointer(ev: &[egui::Event]) -> Vec<P> {
    ev.iter()
        .filter_map(|e| match *e {
            egui::Event::PointerMoved(p) => Some(P::Moved(p)),
            egui::Event::PointerGone => Some(P::Gone),
            egui::Event::PointerButton {
                pos, button, pressed, ..
            } => Some(P::Button(button, pressed, pos)),
            egui::Event::WindowFocused(f) => Some(P::Focused(f)),
            _ => None,
        })
        .collect()
}

const PRIMARY: egui::PointerButton = egui::PointerButton::Primary;

#[test]
fn button_events_are_sent_in_order_where_they_happened() {
    let mut t = InputTranslator::default();
    let mut input = Input::default();
    let (a, b, c) = (egui::pos2(10.0, 10.0), egui::pos2(40.0, 10.0), egui::pos2(60.0, 30.0));
    let at = |p: egui::Pos2| Vec2::new(p.x, p.y);
    input.inject_mouse_move(at(a));
    input.inject_mouse_button_down(MouseButton::Left);
    let ev = translate_frame(&mut t, &mut input, "");
    assert_eq!(pointer(&ev), [P::Moved(a), P::Button(PRIMARY, true, a)]);
    // Released after a move, pressed again (double click), then dragged on: all in one frame.
    input.inject_mouse_move(at(b));
    input.inject_mouse_button_up(MouseButton::Left);
    input.inject_mouse_button_down(MouseButton::Left);
    input.inject_mouse_move(at(c));
    let ev = translate_frame(&mut t, &mut input, "");
    assert_eq!(
        pointer(&ev),
        [
            P::Moved(b),
            P::Button(PRIMARY, false, b),
            P::Button(PRIMARY, true, b),
            P::Moved(c),
        ]
    );
    assert!(t.down[0], "egui holds the button, like Input");
    // A tap within one frame.
    input.inject_mouse_button_up(MouseButton::Left);
    let ev = translate_frame(&mut t, &mut input, "");
    assert_eq!(pointer(&ev), [P::Button(PRIMARY, false, c)]);
    input.inject_mouse_button_down(MouseButton::Right);
    input.inject_mouse_button_up(MouseButton::Right);
    let ev = translate_frame(&mut t, &mut input, "");
    let secondary = egui::PointerButton::Secondary;
    assert_eq!(
        pointer(&ev),
        [P::Button(secondary, true, c), P::Button(secondary, false, c)]
    );
}

#[test]
fn buttons_outside_the_window_go_to_the_last_known_position() {
    let mut t = InputTranslator::default();
    let mut input = Input::default();
    let a = egui::pos2(5.0, 7.0);
    input.inject_mouse_move(Vec2::new(10.0, 14.0));
    input.inject_mouse_button_down(MouseButton::Left);
    let mut ev = Vec::new();
    t.translate(&input, 2.0, 0.0, "", &mut ev);
    input.end_frame();
    assert_eq!(pointer(&ev), [P::Moved(a), P::Button(PRIMARY, true, a)]);
    input.inject_mouse_left();
    let mut ev = Vec::new();
    t.translate(&input, 2.0, 0.0, "", &mut ev);
    input.end_frame();
    assert_eq!(pointer(&ev), [P::Gone]);
    // Released outside: where egui last saw the pointer, which is gone again right after,
    // and never a click there (egui's pointer detours first): not a cancel either.
    input.inject_mouse_button_up(MouseButton::Left);
    let mut ev = Vec::new();
    assert!(t.translate(&input, 2.0, 0.0, "", &mut ev), "drops what is dragged");
    assert_eq!(t.cancelled_buttons().0, [None; 5], "a device release");
    input.end_frame();
    assert_eq!(
        pointer(&ev),
        [P::Moved(CANCEL_DETOUR), P::Button(PRIMARY, false, a), P::Gone]
    );
    let mut ev = Vec::new();
    t.translate(&input, 2.0, 0.0, "", &mut ev);
    assert!(ev.is_empty(), "{ev:?}");
    // Back inside.
    input.inject_mouse_move(Vec2::new(20.0, 20.0));
    let mut ev = Vec::new();
    t.translate(&input, 2.0, 0.0, "", &mut ev);
    assert_eq!(pointer(&ev), [P::Moved(egui::pos2(10.0, 10.0))]);
}

#[test]
fn cancelled_releases_detour_off_screen_first() {
    for cause in [MouseButtonCause::FocusLost, MouseButtonCause::OsReconciled] {
        let mut t = InputTranslator::default();
        let mut input = Input::default();
        let a = egui::pos2(30.0, 40.0);
        input.inject_mouse_move(Vec2::new(a.x, a.y));
        input.inject_mouse_button_down(MouseButton::Left);
        input.inject_mouse_button_down(MouseButton::Middle);
        translate_frame(&mut t, &mut input, "");
        if cause == MouseButtonCause::FocusLost {
            input.release_all();
        } else {
            input.release_mouse_button(MouseButton::Left, cause);
            input.release_mouse_button(MouseButton::Middle, cause);
        }
        let mut ev = Vec::new();
        assert!(t.translate(&input, 1.0, 0.0, "", &mut ev), "{cause:?}: a cancel");
        input.end_frame();
        let middle = egui::PointerButton::Middle;
        assert_eq!(
            pointer(&ev),
            [
                P::Moved(CANCEL_DETOUR),
                P::Moved(a),
                P::Button(PRIMARY, false, a),
                P::Moved(CANCEL_DETOUR),
                P::Moved(a),
                P::Button(middle, false, a),
            ],
            "{cause:?}"
        );
        // Then nothing: the pointer is where it was.
        let mut ev = Vec::new();
        assert!(!t.translate(&input, 1.0, 0.0, "", &mut ev));
        assert!(ev.is_empty(), "{ev:?}");
    }
    // The cursor outside: released at the last known position, gone again after.
    let mut t = InputTranslator::default();
    let mut input = Input::default();
    input.inject_mouse_move(Vec2::new(3.0, 4.0));
    input.inject_mouse_button_down(MouseButton::Left);
    input.inject_mouse_left();
    translate_frame(&mut t, &mut input, "");
    input.release_all();
    let ev = translate_frame(&mut t, &mut input, "");
    assert_eq!(
        pointer(&ev),
        [
            P::Moved(CANCEL_DETOUR),
            P::Button(PRIMARY, false, egui::pos2(3.0, 4.0)),
            P::Gone
        ]
    );
    // Device releases inside the window are not cancels.
    input.inject_mouse_move(Vec2::new(3.0, 4.0));
    input.inject_mouse_button_down(MouseButton::Left);
    input.inject_mouse_button_up(MouseButton::Left);
    let mut ev = Vec::new();
    assert!(!t.translate(&input, 1.0, 0.0, "", &mut ev));
    assert!(!ev.contains(&egui::Event::PointerMoved(CANCEL_DETOUR)));
    assert_eq!(t.cancelled_buttons().0, [None; 5]);
}

/// Which buttons a frame cancelled is told apart (a cancel of one is no cancel of another),
/// and the flags are those of the last translated frame only.
#[test]
fn cancelled_buttons_tell_which_button() {
    let mut t = InputTranslator::default();
    let mut input = Input::default();
    input.inject_mouse_move(Vec2::new(30.0, 40.0));
    input.inject_mouse_button_down(MouseButton::Left);
    input.inject_mouse_button_down(MouseButton::Right);
    input.inject_mouse_button_down(MouseButton::Middle);
    translate_frame(&mut t, &mut input, "");
    assert_eq!(t.cancelled_buttons().0, [None; 5]);
    input.release_mouse_button(MouseButton::Right, MouseButtonCause::OsReconciled);
    input.inject_mouse_button_up(MouseButton::Left);
    let mut ev = Vec::new();
    assert!(t.translate(&input, 1.0, 0.0, "", &mut ev));
    input.end_frame();
    assert_eq!(
        t.cancelled_buttons().0,
        [None, Some(MouseButtonCause::OsReconciled), None, None, None]
    );
    // The next frame: the middle button by a focus loss.
    input.release_all();
    translate_frame(&mut t, &mut input, "");
    assert_eq!(
        t.cancelled_buttons().0,
        [None, None, Some(MouseButtonCause::FocusLost), None, None]
    );
    translate_frame(&mut t, &mut input, "");
    assert_eq!(t.cancelled_buttons().0, [None; 5], "nothing this frame");
    // A cancelled pointer touch is the primary button's.
    let mut input2 = Input::default();
    input2.inject_touch(1, space3d_input::TouchPhase::Started, Vec2::new(5.0, 5.0));
    let mut t2 = InputTranslator::default();
    translate_frame(&mut t2, &mut input2, "");
    input2.inject_touch(1, space3d_input::TouchPhase::Cancelled, Vec2::new(5.0, 5.0));
    let mut ev = Vec::new();
    assert!(t2.translate(&input2, 1.0, 0.0, "", &mut ev));
    assert_eq!(
        t2.cancelled_buttons().0,
        [Some(MouseButtonCause::FocusLost), None, None, None, None]
    );
    assert!(ev.iter().any(|e| matches!(
        e,
        egui::Event::Touch {
            phase: egui::TouchPhase::Cancel,
            ..
        }
    )));
}

/// A cancel goes ahead of other buttons' clicks in its frame but keeps its place after its
/// own button's events, other cancels, and the release that closes an earlier click.
#[test]
fn a_cancel_is_ordered_before_other_buttons_clicks() {
    let (l, r, m) = (MouseButton::Left, MouseButton::Right, MouseButton::Middle);
    let order = |t: &mut InputTranslator, input: &Input| {
        t.button_order(input.mouse_button_events());
        t.order.clone()
    };
    let cancel = MouseButtonCause::OsReconciled;
    // Left held from an earlier frame; right clicks; left cancelled (index 2 of 3).
    let mut t = InputTranslator::default();
    let mut input = Input::default();
    input.inject_mouse_move(Vec2::new(10.0, 10.0));
    input.inject_mouse_button_down(l);
    translate_frame(&mut t, &mut input, "");
    input.inject_mouse_button_down(r);
    input.inject_mouse_button_up(r);
    input.release_mouse_button(l, cancel);
    assert_eq!(order(&mut t, &input), [2, 0, 1], "cancel first");
    // Its own button's earlier events stay before it.
    let mut t = InputTranslator::default();
    let mut input = Input::default();
    input.inject_mouse_move(Vec2::new(10.0, 10.0));
    input.inject_mouse_button_down(m);
    input.inject_mouse_button_down(l);
    input.inject_mouse_button_down(r);
    input.release_mouse_button(l, cancel);
    input.inject_mouse_button_up(r);
    assert_eq!(order(&mut t, &input), [0, 1, 3, 2, 4], "after its own press only");
    // The release that closes a click begun in an earlier frame comes first.
    let mut t = InputTranslator::default();
    let mut input = Input::default();
    input.inject_mouse_move(Vec2::new(10.0, 10.0));
    input.inject_mouse_button_down(l);
    input.inject_mouse_button_down(r);
    translate_frame(&mut t, &mut input, "");
    input.inject_mouse_button_up(r);
    input.release_mouse_button(l, cancel);
    assert_eq!(order(&mut t, &input), [0, 1], "right's click is complete");
    // Two cancels keep their order, both ahead of another button's click.
    let mut t = InputTranslator::default();
    let mut input = Input::default();
    input.inject_mouse_move(Vec2::new(10.0, 10.0));
    input.inject_mouse_button_down(l);
    input.inject_mouse_button_down(m);
    translate_frame(&mut t, &mut input, "");
    input.inject_mouse_button_down(r);
    input.inject_mouse_button_up(r);
    input.release_mouse_button(m, cancel);
    input.release_mouse_button(l, cancel);
    assert_eq!(order(&mut t, &input), [2, 3, 0, 1]);
    // Nothing to move: the frame's own order.
    input.end_frame();
    input.inject_mouse_button_down(l);
    input.inject_mouse_button_up(l);
    assert_eq!(order(&mut t, &input), [0, 1]);
}

/// Before any pointer position is known a button event is dropped, its release with it.
#[test]
fn buttons_before_a_position_is_known_are_dropped_as_a_pair() {
    let mut t = InputTranslator::default();
    let mut input = Input::default();
    input.inject_mouse_button_down(MouseButton::Left);
    input.inject_mouse_button_down(MouseButton::Right);
    let ev = translate_frame(&mut t, &mut input, "");
    assert!(pointer(&ev).is_empty(), "{ev:?}");
    assert_eq!(t.down, [false; 5]);
    // The position becomes known while both are held: the release of a dropped press goes
    // nowhere, a new press works.
    input.inject_mouse_move(Vec2::new(4.0, 4.0));
    input.inject_mouse_button_up(MouseButton::Left);
    let ev = translate_frame(&mut t, &mut input, "");
    assert_eq!(pointer(&ev), [P::Moved(egui::pos2(4.0, 4.0))], "no release, no press");
    input.inject_mouse_button_up(MouseButton::Right);
    input.inject_mouse_button_down(MouseButton::Left);
    input.inject_mouse_button_up(MouseButton::Left);
    let ev = translate_frame(&mut t, &mut input, "");
    let at = egui::pos2(4.0, 4.0);
    assert_eq!(
        pointer(&ev),
        [P::Button(PRIMARY, true, at), P::Button(PRIMARY, false, at)]
    );
    // A press before the pointer is known but after egui saw one is not dropped (outside the
    // window: at the last position).
    input.inject_mouse_left();
    input.inject_mouse_button_down(MouseButton::Left);
    let ev = translate_frame(&mut t, &mut input, "");
    assert_eq!(pointer(&ev), [P::Button(PRIMARY, true, at), P::Gone]);
}

#[test]
fn buttons_egui_still_holds_are_released_as_cancels() {
    let mut t = InputTranslator::default();
    let mut input = Input::default();
    input.inject_mouse_move(Vec2::new(8.0, 9.0));
    input.inject_mouse_button_down(MouseButton::Left);
    translate_frame(&mut t, &mut input, "");
    // `Input` replaced mid-press (or egui was not told of the release).
    let mut input = Input::default();
    input.inject_mouse_move(Vec2::new(8.0, 9.0));
    let mut ev = Vec::new();
    assert!(t.translate(&input, 1.0, 0.0, "", &mut ev));
    let a = egui::pos2(8.0, 9.0);
    assert_eq!(
        pointer(&ev),
        [P::Moved(CANCEL_DETOUR), P::Moved(a), P::Button(PRIMARY, false, a)]
    );
    assert!(!t.down[0]);
}

#[test]
fn focus_changes_reach_egui_once() {
    let mut t = InputTranslator::default();
    let mut ev = Vec::new();
    t.focus(true, &mut ev);
    assert!(ev.is_empty(), "egui starts focused");
    t.focus(false, &mut ev);
    t.focus(false, &mut ev);
    assert_eq!(pointer(&ev), [P::Focused(false)]);
    ev.clear();
    t.focus(true, &mut ev);
    t.focus(true, &mut ev);
    assert_eq!(pointer(&ev), [P::Focused(true)]);
}

#[test]
fn keys_modifiers_and_clipboard() {
    let mut t = InputTranslator::default();
    let mut input = Input::default();
    let cmd = if cfg!(any(target_os = "macos", target_os = "ios")) {
        KeyCode::SuperLeft
    } else {
        KeyCode::ControlLeft
    };
    input.inject_key_down(cmd);
    input.inject_key_tap(KeyCode::KeyV);
    let mut ev = Vec::new();
    t.translate(&input, 1.0, 0.0, "pasted", &mut ev);
    assert!(
        ev.iter()
            .any(|e| matches!(e, egui::Event::ModifiersChanged(m) if m.command))
    );
    assert!(ev.contains(&egui::Event::Paste("pasted".into())));
    assert!(
        !ev.iter()
            .any(|e| matches!(e, egui::Event::Key { key: egui::Key::V, .. }))
    );
    input.end_frame();
    input.inject_key_up(cmd);
    input.inject_key_tap(KeyCode::Enter);
    ev.clear();
    t.translate(&input, 1.0, 0.0, "", &mut ev);
    let enter: Vec<bool> = ev
        .iter()
        .filter_map(|e| match e {
            egui::Event::Key {
                key: egui::Key::Enter,
                pressed,
                ..
            } => Some(*pressed),
            _ => None,
        })
        .collect();
    assert_eq!(enter, vec![true, false]);
}

#[test]
fn touch_drives_pointer() {
    let mut t = InputTranslator::default();
    let mut input = Input::default();
    input.inject_touch(7, space3d_input::TouchPhase::Started, Vec2::new(10.0, 10.0));
    let mut ev = Vec::new();
    t.translate(&input, 1.0, 0.0, "", &mut ev);
    assert!(ev.iter().any(|e| matches!(
        e,
        egui::Event::Touch {
            phase: egui::TouchPhase::Start,
            ..
        }
    )));
    assert!(
        ev.iter()
            .any(|e| matches!(e, egui::Event::PointerButton { pressed: true, .. }))
    );
    input.end_frame();
    input.inject_touch(7, space3d_input::TouchPhase::Ended, Vec2::new(12.0, 10.0));
    ev.clear();
    t.translate(&input, 1.0, 0.0, "", &mut ev);
    assert!(
        ev.iter()
            .any(|e| matches!(e, egui::Event::PointerButton { pressed: false, .. }))
    );
    assert_eq!(ev.last(), Some(&egui::Event::PointerGone));
}

#[test]
fn the_host_can_clear_cancellations_when_input_is_unavailable() {
    let ctx = egui::Context::default();
    let mut t = InputTranslator::default();
    let mut input = Input::default();
    input.inject_mouse_move(Vec2::new(30.0, 40.0));
    input.inject_mouse_button_down(MouseButton::Left);
    translate_frame(&mut t, &mut input, "");
    input.release_all();
    translate_frame(&mut t, &mut input, "");
    t.cancelled_buttons().publish(&ctx);
    assert_eq!(
        pointer_cancel_cause(&ctx, egui::PointerButton::Primary),
        Some(MouseButtonCause::FocusLost)
    );
    assert!(pointer_cancelled_this_frame(&ctx));
    PointerCancels::default().publish(&ctx);
    assert!(!pointer_cancelled_this_frame(&ctx));
    assert_eq!(pointer_cancel_cause(&ctx, egui::PointerButton::Primary), None);
}
