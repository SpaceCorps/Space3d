//! Matching physical and layout-dependent platform keys to egui keys.

use space3d_platform::{Input, KeyCode, LogicalKey, NamedKey, is_writing_system_key};

/// Map a logical (layout) key to an egui key — the mapping egui-winit uses: characters by
/// [`egui::Key::from_name`] (`"z"` → `Z`, `"?"` → `Questionmark`), named keys (Enter, arrows,
/// F-keys, ...) directly; `None` for dead keys, modifiers and characters egui has no key for
/// (`"é"`, `"я"`).
pub fn egui_logical_key(key: &LogicalKey) -> Option<egui::Key> {
    match key {
        LogicalKey::Named(named) => egui_named_key(*named),
        LogicalKey::Character(s) => egui::Key::from_name(s.as_str()),
        LogicalKey::Unidentified(_) | LogicalKey::Dead(_) => None,
    }
}

fn egui_named_key(key: NamedKey) -> Option<egui::Key> {
    use NamedKey as N;
    use egui::Key as E;
    Some(match key {
        N::Enter => E::Enter,
        N::Tab => E::Tab,
        N::ArrowDown => E::ArrowDown,
        N::ArrowLeft => E::ArrowLeft,
        N::ArrowRight => E::ArrowRight,
        N::ArrowUp => E::ArrowUp,
        N::End => E::End,
        N::Home => E::Home,
        N::PageDown => E::PageDown,
        N::PageUp => E::PageUp,
        N::Backspace => E::Backspace,
        N::Delete => E::Delete,
        N::Insert => E::Insert,
        N::Escape => E::Escape,
        N::Cut => E::Cut,
        N::Copy => E::Copy,
        N::Paste => E::Paste,
        N::Space => E::Space,
        N::F1 => E::F1,
        N::F2 => E::F2,
        N::F3 => E::F3,
        N::F4 => E::F4,
        N::F5 => E::F5,
        N::F6 => E::F6,
        N::F7 => E::F7,
        N::F8 => E::F8,
        N::F9 => E::F9,
        N::F10 => E::F10,
        N::F11 => E::F11,
        N::F12 => E::F12,
        N::F13 => E::F13,
        N::F14 => E::F14,
        N::F15 => E::F15,
        N::F16 => E::F16,
        N::F17 => E::F17,
        N::F18 => E::F18,
        N::F19 => E::F19,
        N::F20 => E::F20,
        N::F21 => E::F21,
        N::F22 => E::F22,
        N::F23 => E::F23,
        N::F24 => E::F24,
        N::F25 => E::F25,
        N::F26 => E::F26,
        N::F27 => E::F27,
        N::F28 => E::F28,
        N::F29 => E::F29,
        N::F30 => E::F30,
        N::F31 => E::F31,
        N::F32 => E::F32,
        N::F33 => E::F33,
        N::F34 => E::F34,
        N::F35 => E::F35,
        N::BrowserBack => E::BrowserBack,
        _ => return None,
    })
}

/// The egui key for a press of physical `code`: the logical key of the frame's last press
/// event of `code` (winit's logical key first, like egui-winit, then the modifier-free key —
/// which still names the layout's letter when Option/AltGr changed the character), else the
/// physical key.
pub(super) fn press_key(input: &Input, code: KeyCode) -> Option<egui::Key> {
    let event = input
        .key_events()
        .iter()
        .rev()
        .find(|e| e.physical == code && e.pressed);
    event
        .and_then(|e| {
            egui_logical_key(&e.logical_key).or_else(|| e.key_without_modifiers.as_ref().and_then(egui_logical_key))
        })
        .or_else(|| egui_key(code))
}

/// The physical key that sends `key` to egui on the player's current layout when pressed
/// without modifiers — the inverse of the translation above. Relates egui key reads
/// (`i.key_pressed(egui::Key::M)`) to physical-key bindings ([`space3d_platform::Binding::Key`],
/// [`Input::pressed`]): on AZERTY egui's `M` is `KeyCode::Semicolon`, on Dvorak `G` is
/// `KeyCode::KeyU`, on QWERTY and QWERTZ it is `KeyCode::KeyM`.
///
/// It is the writing-system key whose layout label ([`Input::key_label`]) egui reads as
/// `key` (the first in keyboard order when several are); else the physical key [`egui_key`]
/// maps to `key`, unless the layout makes that key send another egui key (a label egui has no
/// key for, such as Cyrillic `я` in Z's position, still sends the physical key's). `None` when
/// the layout moved `key` to a position whose label is still unknown (no OS table, key not
/// pressed yet), or no key sends it.
///
/// Cheap enough for every frame: it walks the layout's cached reverse map
/// ([`KeyboardLayout::key_for_label_matching`](space3d_platform::KeyboardLayout::key_for_label_matching)),
/// which is rebuilt only when the labels change, and does not allocate otherwise.
pub fn physical_key_for_egui_key(input: &Input, key: egui::Key) -> Option<KeyCode> {
    // What egui reads for a typed character: `egui_logical_key(&LogicalKey::Character(label))`.
    let sends = egui::Key::from_name;
    let layout = input.keyboard_layout();
    if let Some(code) = layout.key_for_label_matching(|label| sends(label) == Some(key)) {
        return Some(code);
    }
    KEYS.iter().copied().find(|&code| {
        egui_key(code) == Some(key)
            && (!is_writing_system_key(code) || layout.label_text(code).and_then(sends).is_none())
    })
}

/// Map a physical key to the egui key it produces (US layout for punctuation).
pub fn egui_key(code: KeyCode) -> Option<egui::Key> {
    use KeyCode as K;
    use egui::Key as E;
    Some(match code {
        K::ArrowDown => E::ArrowDown,
        K::ArrowLeft => E::ArrowLeft,
        K::ArrowRight => E::ArrowRight,
        K::ArrowUp => E::ArrowUp,
        K::Escape => E::Escape,
        K::Tab => E::Tab,
        K::Backspace => E::Backspace,
        K::Enter | K::NumpadEnter => E::Enter,
        K::Space => E::Space,
        K::Insert => E::Insert,
        K::Delete => E::Delete,
        K::Home => E::Home,
        K::End => E::End,
        K::PageUp => E::PageUp,
        K::PageDown => E::PageDown,
        K::Copy => E::Copy,
        K::Cut => E::Cut,
        K::Paste => E::Paste,
        K::Comma => E::Comma,
        K::Backslash => E::Backslash,
        // The ISO key right of left Shift (`<` on AZERTY/QWERTZ), as egui-winit maps it.
        K::IntlBackslash => E::IntlBackslash,
        K::Slash | K::NumpadDivide => E::Slash,
        K::BracketLeft => E::OpenBracket,
        K::BracketRight => E::CloseBracket,
        K::Backquote => E::Backtick,
        K::Minus | K::NumpadSubtract => E::Minus,
        K::Period | K::NumpadDecimal => E::Period,
        K::NumpadAdd => E::Plus,
        K::Equal | K::NumpadEqual => E::Equals,
        K::Semicolon => E::Semicolon,
        K::Quote => E::Quote,
        K::Digit0 | K::Numpad0 => E::Num0,
        K::Digit1 | K::Numpad1 => E::Num1,
        K::Digit2 | K::Numpad2 => E::Num2,
        K::Digit3 | K::Numpad3 => E::Num3,
        K::Digit4 | K::Numpad4 => E::Num4,
        K::Digit5 | K::Numpad5 => E::Num5,
        K::Digit6 | K::Numpad6 => E::Num6,
        K::Digit7 | K::Numpad7 => E::Num7,
        K::Digit8 | K::Numpad8 => E::Num8,
        K::Digit9 | K::Numpad9 => E::Num9,
        K::KeyA => E::A,
        K::KeyB => E::B,
        K::KeyC => E::C,
        K::KeyD => E::D,
        K::KeyE => E::E,
        K::KeyF => E::F,
        K::KeyG => E::G,
        K::KeyH => E::H,
        K::KeyI => E::I,
        K::KeyJ => E::J,
        K::KeyK => E::K,
        K::KeyL => E::L,
        K::KeyM => E::M,
        K::KeyN => E::N,
        K::KeyO => E::O,
        K::KeyP => E::P,
        K::KeyQ => E::Q,
        K::KeyR => E::R,
        K::KeyS => E::S,
        K::KeyT => E::T,
        K::KeyU => E::U,
        K::KeyV => E::V,
        K::KeyW => E::W,
        K::KeyX => E::X,
        K::KeyY => E::Y,
        K::KeyZ => E::Z,
        K::F1 => E::F1,
        K::F2 => E::F2,
        K::F3 => E::F3,
        K::F4 => E::F4,
        K::F5 => E::F5,
        K::F6 => E::F6,
        K::F7 => E::F7,
        K::F8 => E::F8,
        K::F9 => E::F9,
        K::F10 => E::F10,
        K::F11 => E::F11,
        K::F12 => E::F12,
        K::BrowserBack => E::BrowserBack,
        K::ShiftLeft => E::ShiftLeft,
        K::ShiftRight => E::ShiftRight,
        K::ControlLeft => E::ControlLeft,
        K::ControlRight => E::ControlRight,
        K::AltLeft => E::AltLeft,
        K::AltRight => E::AltRight,
        K::SuperLeft => E::SuperLeft,
        K::SuperRight => E::SuperRight,
        _ => return None,
    })
}

/// Every key [`egui_key`] maps (scanned for edges each frame).
pub(super) const KEYS: &[KeyCode] = {
    use KeyCode as K;
    &[
        K::ArrowDown,
        K::ArrowLeft,
        K::ArrowRight,
        K::ArrowUp,
        K::Escape,
        K::Tab,
        K::Backspace,
        K::Enter,
        K::NumpadEnter,
        K::Space,
        K::Insert,
        K::Delete,
        K::Home,
        K::End,
        K::PageUp,
        K::PageDown,
        K::Copy,
        K::Cut,
        K::Paste,
        K::Comma,
        K::Backslash,
        K::IntlBackslash,
        K::Slash,
        K::NumpadDivide,
        K::BracketLeft,
        K::BracketRight,
        K::Backquote,
        K::Minus,
        K::NumpadSubtract,
        K::Period,
        K::NumpadDecimal,
        K::NumpadAdd,
        K::Equal,
        K::NumpadEqual,
        K::Semicolon,
        K::Quote,
        K::Digit0,
        K::Digit1,
        K::Digit2,
        K::Digit3,
        K::Digit4,
        K::Digit5,
        K::Digit6,
        K::Digit7,
        K::Digit8,
        K::Digit9,
        K::Numpad0,
        K::Numpad1,
        K::Numpad2,
        K::Numpad3,
        K::Numpad4,
        K::Numpad5,
        K::Numpad6,
        K::Numpad7,
        K::Numpad8,
        K::Numpad9,
        K::KeyA,
        K::KeyB,
        K::KeyC,
        K::KeyD,
        K::KeyE,
        K::KeyF,
        K::KeyG,
        K::KeyH,
        K::KeyI,
        K::KeyJ,
        K::KeyK,
        K::KeyL,
        K::KeyM,
        K::KeyN,
        K::KeyO,
        K::KeyP,
        K::KeyQ,
        K::KeyR,
        K::KeyS,
        K::KeyT,
        K::KeyU,
        K::KeyV,
        K::KeyW,
        K::KeyX,
        K::KeyY,
        K::KeyZ,
        K::F1,
        K::F2,
        K::F3,
        K::F4,
        K::F5,
        K::F6,
        K::F7,
        K::F8,
        K::F9,
        K::F10,
        K::F11,
        K::F12,
        K::BrowserBack,
        K::ShiftLeft,
        K::ShiftRight,
        K::ControlLeft,
        K::ControlRight,
        K::AltLeft,
        K::AltRight,
        K::SuperLeft,
        K::SuperRight,
    ]
};
