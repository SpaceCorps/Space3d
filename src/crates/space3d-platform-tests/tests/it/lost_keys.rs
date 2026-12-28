//! Key events a browser never sends: releases while Cmd is down on a Mac, and a modifier that
//! went down while the page around a frame had the keyboard.

use space3d_platform::{Input, KeyCode, KeyEvent, LogicalKey, ModifiersState};

fn press(key: KeyCode, text: &str) -> KeyEvent {
    KeyEvent::press(key, LogicalKey::Character(text.into()))
}

fn release(key: KeyCode, text: &str) -> KeyEvent {
    KeyEvent::release(key, LogicalKey::Character(text.into()))
}

#[test]
fn a_second_press_without_a_release_is_a_new_press() {
    let mut input = Input::default();
    input.inject_key_event(press(KeyCode::KeyZ, "z"));
    assert!(input.just_pressed(KeyCode::KeyZ));
    input.end_frame();
    assert!(input.pressed(KeyCode::KeyZ) && !input.just_pressed(KeyCode::KeyZ));
    input.inject_key_event(press(KeyCode::KeyZ, "z"));
    assert!(input.just_pressed(KeyCode::KeyZ) && input.pressed(KeyCode::KeyZ));
    input.end_frame();
    input.inject_key_event(release(KeyCode::KeyZ, "z"));
    assert!(input.just_released(KeyCode::KeyZ) && !input.pressed(KeyCode::KeyZ));
}

#[test]
fn a_repeat_is_no_new_press() {
    let mut input = Input::default();
    input.inject_key_event(press(KeyCode::KeyZ, "z"));
    input.end_frame();
    input.inject_key_event(press(KeyCode::KeyZ, "z").with_repeat(true));
    assert!(input.pressed(KeyCode::KeyZ));
    assert!(!input.just_pressed(KeyCode::KeyZ) && !input.just_released(KeyCode::KeyZ));
}

#[test]
fn a_modifier_the_system_names_is_held_until_it_no_longer_does() {
    let mut input = Input::default();
    input.inject_modifiers(ModifiersState::CONTROL | ModifiersState::SHIFT);
    assert!(input.pressed(KeyCode::ControlLeft) && input.pressed(KeyCode::ShiftLeft));
    assert!(input.key_events().is_empty(), "no key event was seen");
    input.end_frame();
    input.inject_modifiers(ModifiersState::SHIFT);
    assert!(!input.pressed(KeyCode::ControlLeft) && input.pressed(KeyCode::ShiftLeft));
    // The person held the right one: its release names a key that is not down here.
    input.inject_key_event(KeyEvent::release(
        KeyCode::ShiftRight,
        LogicalKey::Named(space3d_platform::NamedKey::Shift),
    ));
    input.inject_modifiers(ModifiersState::empty());
    assert!(!input.pressed(KeyCode::ShiftLeft));
}

#[test]
fn a_modifier_that_told_of_itself_stays_as_it_is() {
    let mut input = Input::default();
    input.inject_key_down(KeyCode::AltRight);
    input.inject_modifiers(ModifiersState::ALT);
    assert!(!input.pressed(KeyCode::AltLeft), "it is down already");
    // (some browsers name neither Ctrl nor Alt while AltGr is held)
    input.inject_modifiers(ModifiersState::empty());
    assert!(input.pressed(KeyCode::AltRight));
}

#[test]
fn losing_the_focus_forgets_the_named_modifiers() {
    let mut input = Input::default();
    input.inject_modifiers(ModifiersState::CONTROL);
    input.release_all();
    assert!(!input.pressed(KeyCode::ControlLeft));
    input.end_frame();
    input.inject_key_down(KeyCode::ControlLeft);
    input.inject_modifiers(ModifiersState::empty());
    assert!(
        input.pressed(KeyCode::ControlLeft),
        "this one has a key event of its own"
    );
}

#[test]
fn the_plain_keys_come_up_and_the_modifiers_stay() {
    let mut input = Input::default();
    for key in [KeyCode::KeyS, KeyCode::KeyD, KeyCode::ShiftLeft, KeyCode::SuperRight] {
        input.inject_key_down(key);
    }
    input.end_frame();
    input.release_plain_keys();
    assert!(input.just_released(KeyCode::KeyS) && input.just_released(KeyCode::KeyD));
    assert!(input.pressed(KeyCode::ShiftLeft) && input.pressed(KeyCode::SuperRight));
}
