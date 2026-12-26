use super::*;
use crate::layout::NamedKey;

#[test]
fn key_edges_and_end_frame() {
    let mut i = Input::default();
    i.inject_key_down(KeyCode::KeyW);
    i.inject_key_down(KeyCode::KeyW); // OS repeat ignored
    assert!(i.pressed(KeyCode::KeyW) && i.just_pressed(KeyCode::KeyW));
    i.end_frame();
    assert!(i.pressed(KeyCode::KeyW) && !i.just_pressed(KeyCode::KeyW));
    i.inject_key_up(KeyCode::KeyW);
    assert!(!i.pressed(KeyCode::KeyW) && i.just_released(KeyCode::KeyW));
    i.inject_key_tap(KeyCode::Space);
    assert!(i.just_pressed(KeyCode::Space) && i.just_released(KeyCode::Space) && !i.pressed(KeyCode::Space));
}

fn ch(s: &str) -> LogicalKey {
    LogicalKey::Character(s.into())
}

#[test]
fn key_events_press_record_and_learn() {
    let mut i = Input::default();
    // AZERTY: QWERTY's A position types "q"; the physical key is what is held.
    i.inject_key_down_logical(KeyCode::KeyA, ch("q"));
    assert!(i.pressed(KeyCode::KeyA) && i.just_pressed(KeyCode::KeyA));
    assert_eq!(i.text(), "q");
    assert_eq!(i.key_events().len(), 1);
    assert_eq!(i.key_events()[0].physical, KeyCode::KeyA);
    assert_eq!(i.logical_key(KeyCode::KeyA), Some(&ch("q")));
    assert_eq!(i.key_label(KeyCode::KeyA).as_deref(), Some("q"));
    assert_eq!(i.key_label_info(KeyCode::KeyA).unwrap().source, KeyLabelSource::Learned);
    i.inject_key_event(KeyEvent::press(KeyCode::KeyA, ch("q")).with_repeat(true));
    assert_eq!(i.text(), "qq", "OS repeats type");
    i.end_frame();
    assert!(i.key_events().is_empty() && i.text().is_empty());
    assert!(i.pressed(KeyCode::KeyA), "held");
    i.inject_key_up_logical(KeyCode::KeyA, ch("q"));
    assert!(i.just_released(KeyCode::KeyA));
    assert!(!i.key_events()[0].pressed);
    assert_eq!(i.text(), "", "releases type nothing");
    assert_eq!(i.logical_key(KeyCode::KeyA), Some(&ch("q")), "kept after release");
    // Legacy injection adds no event and keeps the learned label.
    i.end_frame();
    i.inject_key_tap(KeyCode::KeyA);
    assert!(i.key_events().is_empty());
    assert_eq!(i.key_cap(KeyCode::KeyA), "Q");
}

#[test]
fn shifted_and_modified_presses() {
    let mut i = Input::default();
    // Desktop AZERTY, Shift held: the modifier-free key is still "é", the logical key "2".
    i.inject_key_down(KeyCode::ShiftLeft);
    i.inject_key_event(KeyEvent::press(KeyCode::Digit2, ch("é")).with_logical_key(ch("2")));
    let l = i.key_label_info(KeyCode::Digit2).unwrap();
    assert_eq!((l.text.as_str(), l.shifted.as_deref()), ("é", Some("2")));
    assert_eq!(i.key_cap(KeyCode::Digit2), "é", "shift types a digit, not É");
    // Web/mobile (no modifier-free key): a shifted press only teaches the shifted value.
    i.inject_key_event(
        KeyEvent::press(KeyCode::KeyQ, ch("A"))
            .with_key_without_modifiers(None)
            .with_text(Some("A")),
    );
    assert_eq!(i.key_label(KeyCode::KeyQ), None, "unshifted still unknown");
    assert_eq!(i.key_cap(KeyCode::KeyQ), "Q", "US fallback for the position");
    i.inject_key_up(KeyCode::ShiftLeft);
    i.inject_key_event(KeyEvent::press(KeyCode::KeyQ, ch("a")).with_key_without_modifiers(None));
    let l = i.key_label_info(KeyCode::KeyQ).unwrap();
    assert_eq!((l.text.as_str(), l.shifted.as_deref()), ("a", Some("A")));
    // Option/AltGr characters are not labels (macOS Option+Z = "Ω").
    i.inject_key_down(KeyCode::AltLeft);
    i.inject_key_event(KeyEvent::press(KeyCode::KeyZ, ch("Ω")).with_key_without_modifiers(None));
    assert_eq!(i.key_label(KeyCode::KeyZ), None);
    // Dead keys learn their base character.
    i.inject_key_up(KeyCode::AltLeft);
    i.inject_key_event(
        KeyEvent::press(KeyCode::BracketLeft, LogicalKey::Dead(Some('^')))
            .with_key_without_modifiers(None)
            .with_text(None),
    );
    assert_eq!(i.key_label(KeyCode::BracketLeft).as_deref(), Some("^"));
}

#[test]
fn caps_lock_does_not_teach_upper_case_labels() {
    let mut i = Input::default();
    // Web/mobile (no modifier-free key), Caps Lock on: "A" is typed, "a" is the label.
    i.inject_key_event(KeyEvent::press(KeyCode::KeyA, ch("A")).with_key_without_modifiers(None));
    assert_eq!(i.text(), "A");
    assert_eq!(i.key_label(KeyCode::KeyA).as_deref(), Some("a"));
    assert_eq!(i.key_cap(KeyCode::KeyA), "A");
    // AZERTY on the web, Caps Lock on: "É" on the digit row is still the "é" key.
    i.inject_key_event(KeyEvent::press(KeyCode::Digit2, ch("É")).with_key_without_modifiers(None));
    assert_eq!(i.key_label(KeyCode::Digit2).as_deref(), Some("é"));
    // Windows/Linux/web, Caps Lock + Shift types "q": Shift's character is "Q".
    i.inject_key_down(KeyCode::ShiftLeft);
    i.inject_key_event(KeyEvent::press(KeyCode::KeyQ, ch("q")).with_logical_key(ch("q")));
    let q = i.key_label_info(KeyCode::KeyQ).unwrap();
    assert_eq!((q.text.as_str(), q.shifted.as_deref()), ("q", Some("Q")));
    assert_eq!(i.key_cap(KeyCode::KeyQ), "Q");
    // Desktop reports the modifier-free key: taken as is.
    i.inject_key_up(KeyCode::ShiftLeft);
    i.inject_key_event(KeyEvent::press(KeyCode::KeyW, ch("w")).with_logical_key(ch("W")));
    assert_eq!(i.key_label(KeyCode::KeyW).as_deref(), Some("w"));
}

#[test]
fn named_keys_and_fallbacks() {
    let mut i = Input::default();
    assert_eq!(i.key_label(KeyCode::Space).as_deref(), Some("Space"));
    assert_eq!(i.key_label(KeyCode::F1).as_deref(), Some("F1"));
    assert_eq!(i.key_label(KeyCode::Enter).as_deref(), Some("Enter"));
    assert_eq!(i.key_label(KeyCode::KeyW), None, "unknown layout");
    assert_eq!(i.key_cap(KeyCode::KeyW), "W");
    assert_eq!(i.key_cap(KeyCode::Semicolon), ";");
    assert_eq!(i.key_cap(KeyCode::Lang5), "Lang5");
    // Named keys are never learned (Space types " ").
    i.inject_key_tap_logical(KeyCode::Space, LogicalKey::Named(NamedKey::Space));
    assert_eq!(i.text(), " ");
    assert_eq!(i.key_label(KeyCode::Space).as_deref(), Some("Space"));
    assert_eq!(i.key_events()[0].location, KeyLocation::Standard);
    i.inject_key_tap_logical(KeyCode::Numpad1, ch("1"));
    assert_eq!(i.key_events()[2].location, KeyLocation::Numpad);
    assert_eq!(i.key_label(KeyCode::Numpad1).as_deref(), Some("Numpad 1"));
}

#[test]
fn key_event_list_is_bounded() {
    let mut i = Input::default();
    for _ in 0..(MAX_KEY_EVENTS + 10) {
        i.inject_key_tap_logical(KeyCode::KeyB, ch("b"));
    }
    assert_eq!(i.key_events().len(), MAX_KEY_EVENTS);
}

#[test]
fn mouse_and_wheel() {
    let mut i = Input::default();
    i.inject_mouse_move(Vec2::new(10.0, 10.0));
    i.inject_mouse_move(Vec2::new(15.0, 7.0));
    i.inject_mouse_motion(Vec2::new(1.0, 1.0));
    i.inject_wheel(Vec2::new(0.0, 2.0));
    i.inject_mouse_button_down(MouseButton::Left);
    assert_eq!(i.mouse_delta(), Vec2::new(6.0, -2.0));
    assert_eq!(i.wheel_delta(), Vec2::new(0.0, 2.0));
    assert!(i.mouse_just_pressed(MouseButton::Left));
    i.end_frame();
    assert_eq!(i.mouse_delta(), Vec2::ZERO);
    assert_eq!(i.mouse_position(), Some(Vec2::new(15.0, 7.0)));
    i.release_all();
    assert!(i.mouse_just_released(MouseButton::Left));
}

#[test]
fn mouse_button_events_keep_order_position_and_cause() {
    let mut i = Input::default();
    let (a, b) = (Vec2::new(10.0, 10.0), Vec2::new(20.0, 20.0));
    i.inject_mouse_move(a);
    i.inject_mouse_button_down(MouseButton::Left);
    i.end_frame();
    // A fast double click's second click: up, then down again, then a drag.
    i.inject_mouse_move(b);
    i.inject_mouse_button_up(MouseButton::Left);
    i.inject_mouse_button_down(MouseButton::Left);
    i.inject_mouse_button_down(MouseButton::Left); // held: nothing
    i.inject_mouse_button_up(MouseButton::Right); // up: nothing
    let ev = |button, pressed, position, cause| MouseButtonEvent {
        button,
        pressed,
        position,
        cause,
    };
    let device = MouseButtonCause::Device;
    assert_eq!(
        i.mouse_button_events(),
        [
            ev(MouseButton::Left, false, Some(b), device),
            ev(MouseButton::Left, true, Some(b), device),
        ]
    );
    assert!(i.mouse_just_pressed(MouseButton::Left) && i.mouse_just_released(MouseButton::Left));
    assert!(i.mouse_pressed(MouseButton::Left), "the edges alone lose the order");
    assert!(!i.mouse_button_events().iter().any(MouseButtonEvent::cancelled));
    i.end_frame();
    assert!(i.mouse_button_events().is_empty());

    // Focus lost with buttons held, the cursor outside: cancels, in button order.
    i.inject_mouse_button_down(MouseButton::Other(7));
    i.inject_mouse_button_down(MouseButton::Right);
    i.inject_mouse_left();
    i.end_frame();
    i.release_all();
    let focus = MouseButtonCause::FocusLost;
    assert_eq!(
        i.mouse_button_events(),
        [
            ev(MouseButton::Left, false, None, focus),
            ev(MouseButton::Right, false, None, focus),
            ev(MouseButton::Other(7), false, None, focus),
        ]
    );
    assert!(i.mouse_button_events().iter().all(MouseButtonEvent::cancelled));
    assert!(i.mouse_just_released(MouseButton::Right) && !i.mouse_pressed(MouseButton::Right));
    i.release_all();
    assert_eq!(i.mouse_button_events().len(), 3, "nothing left to release");

    // A release only the OS saw.
    i.end_frame();
    i.inject_mouse_move(a);
    i.inject_mouse_button_down(MouseButton::Middle);
    i.release_mouse_button(MouseButton::Middle, MouseButtonCause::OsReconciled);
    i.release_mouse_button(MouseButton::Middle, MouseButtonCause::OsReconciled);
    assert_eq!(
        i.mouse_button_events(),
        [
            ev(MouseButton::Middle, true, Some(a), device),
            ev(MouseButton::Middle, false, Some(a), MouseButtonCause::OsReconciled),
        ]
    );
    assert!(!i.mouse_button_events()[0].cancelled(), "presses never are");
    assert!(i.mouse_button_events()[1].cancelled());
    assert!(!MouseButtonCause::Device.is_cancel());
    // `Device` is a plain release.
    i.inject_mouse_button_down(MouseButton::Middle);
    i.release_mouse_button(MouseButton::Middle, device);
    assert!(!i.mouse_button_events()[3].cancelled());

    // Bounded when `end_frame` never runs.
    for _ in 0..(MAX_MOUSE_BUTTON_EVENTS + 10) {
        i.inject_mouse_button_down(MouseButton::Left);
        i.inject_mouse_button_up(MouseButton::Left);
    }
    assert_eq!(i.mouse_button_events().len(), MAX_MOUSE_BUTTON_EVENTS);
}

#[test]
fn only_presses_of_the_os_window_are_the_os_s() {
    let mut i = Input::default();
    i.inject_mouse_button_down(MouseButton::Left);
    i.os_mouse_button(MouseButton::Right, true);
    assert!(i.mouse_pressed(MouseButton::Left) && i.mouse_pressed(MouseButton::Right));
    assert!(!i.mouse_press_from_os(MouseButton::Left), "injected");
    assert!(i.mouse_press_from_os(MouseButton::Right), "the window's");
    // The same events either way.
    assert_eq!(i.mouse_button_events().len(), 2);
    assert!(i.mouse_button_events().iter().all(|e| e.pressed && !e.cancelled()));
    // A held button stays what its press was, whoever repeats the press.
    i.os_mouse_button(MouseButton::Left, true);
    i.inject_mouse_button_down(MouseButton::Right);
    assert!(!i.mouse_press_from_os(MouseButton::Left) && i.mouse_press_from_os(MouseButton::Right));
    // Any release ends it: the next press is judged on its own.
    i.inject_mouse_button_up(MouseButton::Right);
    assert!(!i.mouse_press_from_os(MouseButton::Right));
    i.inject_mouse_button_down(MouseButton::Right);
    assert!(!i.mouse_press_from_os(MouseButton::Right), "injected now");
    i.os_mouse_button(MouseButton::Left, false);
    i.os_mouse_button(MouseButton::Left, true);
    assert!(i.mouse_press_from_os(MouseButton::Left));
    i.release_all();
    assert!(!i.mouse_press_from_os(MouseButton::Left), "released by a cancel");
    i.os_mouse_button(MouseButton::Left, true);
    assert!(i.mouse_press_from_os(MouseButton::Left));
}

#[test]
fn multi_touch() {
    let mut i = Input::default();
    i.inject_touch(1, TouchPhase::Started, Vec2::new(0.0, 0.0));
    i.inject_touch(2, TouchPhase::Started, Vec2::new(100.0, 0.0));
    i.inject_touch(1, TouchPhase::Moved, Vec2::new(5.0, 5.0));
    assert_eq!(i.touches().len(), 2);
    assert_eq!(i.touch(1).unwrap().delta, Vec2::new(5.0, 5.0));
    assert_eq!(i.just_started_touches(), &[1, 2]);
    i.end_frame();
    i.inject_touch(2, TouchPhase::Ended, Vec2::new(100.0, 0.0));
    assert_eq!(i.touches().len(), 1);
    assert_eq!(i.just_ended_touches()[0].id, 2);
    assert!(i.just_cancelled_touches().is_empty(), "lifted, not cancelled");
}

#[test]
fn a_cancelled_touch_ends_but_is_told_apart() {
    let mut i = Input::default();
    i.inject_touch(1, TouchPhase::Started, Vec2::new(0.0, 0.0));
    i.inject_touch(2, TouchPhase::Started, Vec2::new(10.0, 0.0));
    i.end_frame();
    i.inject_touch(1, TouchPhase::Cancelled, Vec2::new(3.0, 0.0));
    i.inject_touch(2, TouchPhase::Ended, Vec2::new(10.0, 0.0));
    i.inject_touch(3, TouchPhase::Cancelled, Vec2::ONE); // never started: nothing
    assert!(i.touches().is_empty());
    let ended: Vec<u64> = i.just_ended_touches().iter().map(|t| t.id).collect();
    assert_eq!(ended, [1, 2], "both end");
    let cancelled = i.just_cancelled_touches();
    assert_eq!(cancelled.len(), 1);
    assert_eq!((cancelled[0].id, cancelled[0].position), (1, Vec2::new(3.0, 0.0)));
    assert_eq!(cancelled[0].start, Vec2::ZERO);
    i.end_frame();
    assert!(i.just_ended_touches().is_empty() && i.just_cancelled_touches().is_empty());
}

#[test]
fn actions_combine_bindings() {
    let mut map = ActionMap::default();
    map.bind("fire", Binding::Key(KeyCode::KeyF))
        .bind("fire", Binding::Mouse(MouseButton::Left))
        .bind("fire", Binding::GamepadButton(GamepadButton::South))
        .bind(
            "left",
            Binding::GamepadAxis {
                axis: GamepadAxis::LeftStickX,
                threshold: -0.2,
            },
        )
        .bind(
            "button",
            Binding::TouchRegion {
                min: Vec2::new(0.5, 0.5),
                max: Vec2::ONE,
            },
        );
    let mut input = Input::default();
    input.set_window_size(Vec2::new(200.0, 100.0));
    let mut state = ActionState::default();

    input.inject_mouse_button_down(MouseButton::Left);
    input.inject_gamepad_axis(0, GamepadAxis::LeftStickX, -0.8);
    input.inject_touch(7, TouchPhase::Started, Vec2::new(150.0, 80.0));
    state.update(&map, &input);
    assert!(state.just_pressed("fire") && state.pressed("fire"));
    assert!((state.value("left") - 0.8).abs() < 1e-6);
    assert!(state.just_pressed("button"));
    input.end_frame();
    state.update(&map, &input);
    assert!(state.pressed("fire") && !state.just_pressed("fire"));
    input.inject_mouse_button_up(MouseButton::Left);
    input.inject_gamepad_button(0, GamepadButton::South, true);
    state.update(&map, &input);
    assert!(state.pressed("fire"), "gamepad keeps it held");
    assert!(!state.just_released("fire") || state.pressed("fire"));
    assert_eq!(state.axis("left", "fire"), 1.0 - 0.8);
}
