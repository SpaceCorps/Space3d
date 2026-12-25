//! Keys and mouse buttons by the name that C# uses for them.

use space3d::platform::{Binding, Input, KeyCode, MouseButton};

macro_rules! keys {
    ($($name:ident)*) => {
        fn key(name: &str) -> Option<KeyCode> {
            match name {
                $(stringify!($name) => Some(KeyCode::$name),)*
                _ => None,
            }
        }
    };
}

keys! {
    KeyA KeyB KeyC KeyD KeyE KeyF KeyG KeyH KeyI KeyJ KeyK KeyL KeyM
    KeyN KeyO KeyP KeyQ KeyR KeyS KeyT KeyU KeyV KeyW KeyX KeyY KeyZ
    Digit0 Digit1 Digit2 Digit3 Digit4 Digit5 Digit6 Digit7 Digit8 Digit9
    ArrowLeft ArrowRight ArrowUp ArrowDown Space Enter Escape Tab Backspace ShiftLeft ControlLeft
}

/// The key or mouse button with this name.
pub fn binding(name: &str) -> Option<Binding> {
    let button = match name {
        "MouseLeft" => MouseButton::Left,
        "MouseRight" => MouseButton::Right,
        "MouseMiddle" => MouseButton::Middle,
        _ => return key(name).map(Binding::Key),
    };
    Some(Binding::Mouse(button))
}

/// Press or release the key or mouse button with this name before the next tick, as a player would.
/// False when there is none of this name.
pub fn press(input: &mut Input, name: &str, down: bool) -> bool {
    match binding(name) {
        Some(Binding::Key(key)) if down => input.inject_key_down(key),
        Some(Binding::Key(key)) => input.inject_key_up(key),
        Some(Binding::Mouse(button)) if down => input.inject_mouse_button_down(button),
        Some(Binding::Mouse(button)) => input.inject_mouse_button_up(button),
        _ => return false,
    }
    true
}
