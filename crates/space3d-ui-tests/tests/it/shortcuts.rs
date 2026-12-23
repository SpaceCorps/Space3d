//! Shortcuts whose keys go down and up between two frames, as they do when a page draws slowly.

use space3d_core::{App, Stage};
use space3d_platform::{Input, InputPlugin, KeyCode, KeyEvent, LogicalKey, NamedKey};
use space3d_ui::egui::{Event, Key, KeyboardShortcut, Modifiers};
use space3d_ui::{EguiContext, UiPlugin};
use std::sync::{Arc, Mutex};

const MAC: bool = cfg!(any(target_os = "macos", target_os = "ios"));
const COMMAND_KEY: KeyCode = if MAC {
    KeyCode::SuperLeft
} else {
    KeyCode::ControlLeft
};

struct Ui {
    app: App,
    events: Arc<Mutex<Vec<Event>>>,
}

impl Ui {
    fn new() -> Self {
        let mut app = App::new();
        app.add_plugin(InputPlugin);
        app.add_plugin(UiPlugin {
            install_tracing: false,
            fallback_size: (640, 480),
            ..UiPlugin::deterministic()
        });
        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = events.clone();
        app.add_system(Stage::Update, move |sys| {
            if let Some(ctx) = EguiContext::active_context(sys) {
                seen.lock().unwrap().extend(ctx.input(|i| i.events.clone()));
            }
        });
        app.step_ticks(1);
        events.lock().unwrap().clear();
        Self { app, events }
    }

    fn input(&mut self) -> &mut Input {
        self.app.resources.expect_mut::<Input>()
    }

    /// Run the frame the keys above went into; what egui got.
    fn frame(&mut self) -> Vec<Event> {
        self.app.step_ticks(1);
        std::mem::take(&mut self.events.lock().unwrap())
    }
}

fn modifier(key: KeyCode) -> LogicalKey {
    LogicalKey::Named(match key {
        KeyCode::ShiftLeft => NamedKey::Shift,
        KeyCode::ControlLeft => NamedKey::Control,
        KeyCode::AltRight => NamedKey::AltGraph,
        _ => NamedKey::Super,
    })
}

/// `held` go down, `key` (which types `text`) goes down and up, `held` come up.
fn chord(input: &mut Input, held: &[KeyCode], key: KeyCode, text: &str) {
    for &k in held {
        input.inject_key_event(KeyEvent::press(k, modifier(k)));
    }
    let logical = LogicalKey::Character(text.into());
    input.inject_key_event(KeyEvent::press(key, logical.clone()));
    input.inject_key_event(KeyEvent::release(key, logical));
    for &k in held.iter().rev() {
        input.inject_key_event(KeyEvent::release(k, modifier(k)));
    }
}

/// How often `shortcut` was pressed.
fn presses(events: &[Event], shortcut: KeyboardShortcut) -> usize {
    events
        .iter()
        .filter(|e| {
            matches!(e, Event::Key { key, pressed: true, modifiers, .. }
                if *key == shortcut.logical_key && modifiers.matches_exact(shortcut.modifiers))
        })
        .count()
}

fn typed(events: &[Event]) -> String {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);

#[test]
fn a_shortcut_within_one_frame_is_the_shortcut() {
    let mut ui = Ui::new();
    chord(ui.input(), &[COMMAND_KEY], KeyCode::KeyS, "s");
    let events = ui.frame();
    assert_eq!(presses(&events, SAVE), 1, "{events:?}");
    assert_eq!(typed(&events), "", "its letter is not typed");

    let redo = KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    chord(ui.input(), &[COMMAND_KEY, KeyCode::ShiftLeft], KeyCode::KeyZ, "Z");
    let events = ui.frame();
    assert_eq!(presses(&events, redo), 1, "{events:?}");
}

#[test]
fn keys_beside_a_shortcut_are_plain_keys() {
    let mut ui = Ui::new();
    chord(ui.input(), &[], KeyCode::KeyA, "a");
    chord(ui.input(), &[COMMAND_KEY], KeyCode::KeyS, "s");
    chord(ui.input(), &[], KeyCode::KeyB, "b");
    let events = ui.frame();
    assert_eq!(presses(&events, SAVE), 1, "{events:?}");
    for key in [Key::A, Key::B] {
        let plain = KeyboardShortcut::new(Modifiers::NONE, key);
        assert_eq!(presses(&events, plain), 1, "{key:?} in {events:?}");
    }
    assert_eq!(typed(&events), "ab");
}

#[test]
fn a_modifier_from_an_earlier_frame_counts_until_it_comes_up() {
    let mut ui = Ui::new();
    let input = ui.input();
    input.inject_key_event(KeyEvent::press(COMMAND_KEY, modifier(COMMAND_KEY)));
    ui.frame();
    let input = ui.input();
    // (Windows repeats a held Ctrl; it is still the one press)
    input.inject_key_event(KeyEvent::press(COMMAND_KEY, modifier(COMMAND_KEY)).with_repeat(true));
    chord(input, &[], KeyCode::KeyS, "s");
    input.inject_key_event(KeyEvent::press(COMMAND_KEY, modifier(COMMAND_KEY)).with_repeat(true));
    input.inject_key_event(KeyEvent::release(COMMAND_KEY, modifier(COMMAND_KEY)));
    chord(input, &[], KeyCode::KeyS, "s");
    chord(input, &[], KeyCode::KeyA, "a");
    let events = ui.frame();
    // S is one key: its last press is the one egui gets.
    let plain = KeyboardShortcut::new(Modifiers::NONE, Key::S);
    assert_eq!((presses(&events, SAVE), presses(&events, plain)), (0, 1), "{events:?}");
    assert_eq!(typed(&events), "sa");
}

#[test]
fn altgr_types_its_character_within_one_frame() {
    let mut ui = Ui::new();
    chord(
        ui.input(),
        &[KeyCode::ControlLeft, KeyCode::AltRight],
        KeyCode::KeyQ,
        "@",
    );
    let events = ui.frame();
    assert_eq!(typed(&events), "@", "{events:?}");
}

/// Tests and scripts that press keys without events give no order: the end of the frame counts.
#[test]
fn keys_without_events_have_the_modifiers_held_at_the_end() {
    let mut ui = Ui::new();
    ui.input().inject_key_down(COMMAND_KEY);
    ui.input().inject_key_tap(KeyCode::KeyS);
    ui.input().inject_text("s");
    let events = ui.frame();
    assert_eq!(presses(&events, SAVE), 1, "{events:?}");
    assert_eq!(typed(&events), "");
    ui.input().inject_key_up(COMMAND_KEY);
    ui.input().inject_text("ü");
    assert_eq!(typed(&ui.frame()), "ü");
}
