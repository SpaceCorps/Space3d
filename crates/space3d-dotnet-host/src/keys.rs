//! Keys by the name that C# uses for them.

use space3d::platform::KeyCode;

macro_rules! keys {
    ($($name:ident)*) => {
        /// The key with this name.
        pub fn key(name: &str) -> Option<KeyCode> {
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
