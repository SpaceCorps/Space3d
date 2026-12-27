//! Input state ([`Input`]), injectable for tests, plus named actions ([`ActionMap`]).
//!
//! Mouse buttons also keep their order within a frame: [`Input::mouse_button_events`] lists
//! each press and release with the cursor position at the time and its cause
//! ([`MouseButtonCause`]). Buttons released without a release event — the window lost the focus
//! ([`Input::release_all`]), or the OS reports the button up although its release never arrived
//! (the window runner checks once per frame on macOS and Windows) — are marked as cancels
//! ([`MouseButtonEvent::cancelled`]): the UI registers no click and no drop for them, and games
//! can tell them apart too.
//!
//! Keys are **physical** ([`KeyCode`]: the key's position). The runner also records what each
//! key means on the player's layout ([`KeyEvent`], [`Input::key_events`],
//! [`Input::logical_key`]) and what it prints ([`Input::key_label`]); see
//! [`crate::layout`]. Tests inject layout-aware events with [`Input::inject_key_event`]:
//!
//! ```
//! use space3d_input::*;
//! let mut input = Input::default();
//! // AZERTY: the key in QWERTY's `A` position types "q".
//! input.inject_key_tap_logical(KeyCode::KeyA, LogicalKey::Character("q".into()));
//! assert!(input.just_pressed(KeyCode::KeyA));
//! assert_eq!(input.key_label(KeyCode::KeyA).as_deref(), Some("q"));
//! assert_eq!(input.key_cap(KeyCode::KeyA), "Q");
//! assert_eq!(input.text(), "q");
//! ```

mod inject;

use crate::ime::ImeEvent;
use crate::layout::{KeyLabel, KeyLabelSource, KeyLocation, KeyboardLayout, LogicalKey, english_key_name};
use glam::Vec2;
use space3d_core::{App, Plugin, Stage};
use std::collections::{HashMap, HashSet};
use std::hash::Hash;

pub use winit::keyboard::{KeyCode, ModifiersState};

/// Upper bound on [`Input::key_events`] kept per frame (a frame never sees this many; it only
/// bounds memory when `end_frame` is not called).
const MAX_KEY_EVENTS: usize = 256;
/// Upper bound on [`Input::mouse_button_events`] kept per frame (same purpose).
const MAX_MOUSE_BUTTON_EVENTS: usize = 64;

/// One keyboard event as the OS reported it: the physical key plus what it means on the
/// player's keyboard layout. Recorded by the runner (and [`Input::inject_key_event`]) in
/// [`Input::key_events`]; see [`crate::layout`] for physical vs logical keys. Build one with
/// [`KeyEvent::press`] / [`KeyEvent::release`] and the `with_*` methods.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct KeyEvent {
    /// The physical key (its position; layout-independent). What [`Input::pressed`] and
    /// [`Binding::Key`] use.
    pub physical: KeyCode,
    /// What the key means on the current layout, with Shift / AltGr / Option applied (not
    /// Ctrl): winit's `logical_key`. `Dead` for dead keys.
    pub logical_key: LogicalKey,
    /// The layout's key ignoring every modifier (winit's `key_without_modifiers`; never
    /// `Dead`). Desktop only: `None` on the web, Android and iOS.
    pub key_without_modifiers: Option<LogicalKey>,
    /// Text the press produced, if any.
    pub text: Option<String>,
    /// Left/right/numpad variant of keys that exist more than once.
    pub location: KeyLocation,
    /// Key went down (`false`: up).
    pub pressed: bool,
    /// OS auto-repeat of a held key.
    pub repeat: bool,
}

/// winit's `key_without_modifiers` where the platform has it (Windows, macOS, X11, Wayland).
#[cfg(any(
    target_os = "windows",
    target_os = "macos",
    all(
        unix,
        not(any(
            target_os = "ios",
            target_os = "android",
            target_os = "emscripten",
            target_os = "redox"
        ))
    )
))]
fn key_without_modifiers(event: &winit::event::KeyEvent) -> Option<winit::keyboard::Key> {
    use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
    Some(event.key_without_modifiers())
}

/// Web, Android, iOS: not reported (the logical key is used instead).
#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    all(
        unix,
        not(any(
            target_os = "ios",
            target_os = "android",
            target_os = "emscripten",
            target_os = "redox"
        ))
    )
)))]
fn key_without_modifiers(_event: &winit::event::KeyEvent) -> Option<winit::keyboard::Key> {
    None
}

impl KeyEvent {
    /// Convert a window event using the physical key resolved by the platform runner.
    /// This keeps the OS text and modifier-free key distinct on international layouts.
    pub fn from_winit(physical: KeyCode, event: winit::event::KeyEvent) -> Self {
        Self {
            physical,
            key_without_modifiers: key_without_modifiers(&event),
            logical_key: event.logical_key,
            text: event.text.map(|t| t.to_string()),
            location: event.location,
            pressed: event.state == winit::event::ElementState::Pressed,
            repeat: event.repeat,
        }
    }

    /// A press of `physical` that types `key` on the current layout (both
    /// [`logical_key`](Self::logical_key) and [`key_without_modifiers`](Self::key_without_modifiers);
    /// the text is the key's text, e.g. `"q"`, `" "` for Space).
    pub fn press(physical: KeyCode, key: LogicalKey) -> Self {
        Self {
            physical,
            text: key.to_text().map(str::to_owned),
            key_without_modifiers: Some(key.clone()),
            logical_key: key,
            location: default_location(physical),
            pressed: true,
            repeat: false,
        }
    }

    /// A release of `physical` (see [`KeyEvent::press`]; no text).
    pub fn release(physical: KeyCode, key: LogicalKey) -> Self {
        Self {
            pressed: false,
            text: None,
            ..Self::press(physical, key)
        }
    }

    /// Replace the logical key (e.g. the shifted character, or `Dead`).
    pub fn with_logical_key(mut self, key: LogicalKey) -> Self {
        self.logical_key = key;
        self
    }

    /// Replace the modifier-free key (`None`: platform without it).
    pub fn with_key_without_modifiers(mut self, key: Option<LogicalKey>) -> Self {
        self.key_without_modifiers = key;
        self
    }

    /// Replace the produced text.
    pub fn with_text(mut self, text: Option<&str>) -> Self {
        self.text = text.map(str::to_owned);
        self
    }

    /// Replace the key location.
    pub fn with_location(mut self, location: KeyLocation) -> Self {
        self.location = location;
        self
    }

    /// Mark as an OS auto-repeat.
    pub fn with_repeat(mut self, repeat: bool) -> Self {
        self.repeat = repeat;
        self
    }

    /// The layout's key for bindings and shortcuts: [`key_without_modifiers`](Self::key_without_modifiers)
    /// where the platform reports it, else [`logical_key`](Self::logical_key).
    pub fn key(&self) -> &LogicalKey {
        self.key_without_modifiers.as_ref().unwrap_or(&self.logical_key)
    }
}

fn default_location(key: KeyCode) -> KeyLocation {
    use KeyCode as K;
    match key {
        K::ShiftLeft | K::ControlLeft | K::AltLeft | K::SuperLeft => KeyLocation::Left,
        K::ShiftRight | K::ControlRight | K::AltRight | K::SuperRight => KeyLocation::Right,
        K::NumLock
        | K::Numpad0
        | K::Numpad1
        | K::Numpad2
        | K::Numpad3
        | K::Numpad4
        | K::Numpad5
        | K::Numpad6
        | K::Numpad7
        | K::Numpad8
        | K::Numpad9
        | K::NumpadAdd
        | K::NumpadSubtract
        | K::NumpadMultiply
        | K::NumpadDivide
        | K::NumpadDecimal
        | K::NumpadComma
        | K::NumpadEqual
        | K::NumpadEnter => KeyLocation::Numpad,
        _ => KeyLocation::Standard,
    }
}

/// Mouse buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseButton {
    /// Primary.
    Left,
    /// Secondary.
    Right,
    /// Wheel click.
    Middle,
    /// Browser back.
    Back,
    /// Browser forward.
    Forward,
    /// Anything else.
    Other(u16),
}

impl From<winit::event::MouseButton> for MouseButton {
    fn from(b: winit::event::MouseButton) -> Self {
        use winit::event::MouseButton as W;
        match b {
            W::Left => Self::Left,
            W::Right => Self::Right,
            W::Middle => Self::Middle,
            W::Back => Self::Back,
            W::Forward => Self::Forward,
            W::Other(n) => Self::Other(n),
        }
    }
}

impl MouseButton {
    /// Order of the buttons in [`Input::release_all`]'s events: `Left`, `Right`, `Middle`,
    /// `Back`, `Forward`, then `Other` by number.
    fn order(self) -> (u8, u16) {
        match self {
            Self::Left => (0, 0),
            Self::Right => (1, 0),
            Self::Middle => (2, 0),
            Self::Back => (3, 0),
            Self::Forward => (4, 0),
            Self::Other(n) => (5, n),
        }
    }
}

/// Why a mouse button went down or up ([`MouseButtonEvent::cause`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MouseButtonCause {
    /// The device: the OS delivered the press or release (the window runner), or a test or
    /// replay injected it ([`Input::inject_mouse_button_down`], [`Input::inject_mouse_button_up`]).
    #[default]
    Device,
    /// A release because the window lost the focus (or the app was suspended) while the button
    /// was held ([`Input::release_all`]): the OS sends the release elsewhere, if at all.
    FocusLost,
    /// A release because the OS reports the button up although its release event never
    /// arrived (e.g. macOS Mission Control or a Spaces swipe took the pointer mid-press while
    /// the window kept the focus). The window runner checks the OS's buttons once per frame on
    /// macOS and Windows.
    OsReconciled,
}

impl MouseButtonCause {
    /// A synthetic release that cancels what the press started (every cause but
    /// [`Device`](Self::Device)): like switching away from a native app mid-drag, it is neither
    /// a click nor a drop. The engine's UI treats it so; game code can too.
    pub fn is_cancel(self) -> bool {
        self != Self::Device
    }
}

/// One mouse button press or release, in the order of the frame's events
/// ([`Input::mouse_button_events`]).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct MouseButtonEvent {
    /// The button.
    pub button: MouseButton,
    /// Went down (`false`: up).
    pub pressed: bool,
    /// Cursor position in physical pixels when it happened (`None`: outside the window).
    pub position: Option<Vec2>,
    /// Why (device event, focus loss, OS state).
    pub cause: MouseButtonCause,
}

impl MouseButtonEvent {
    /// A release that cancels the press ([`MouseButtonCause::is_cancel`]): no click, no drop.
    pub fn cancelled(&self) -> bool {
        !self.pressed && self.cause.is_cancel()
    }
}

/// Touch lifecycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TouchPhase {
    /// Finger down.
    Started,
    /// Finger moved.
    Moved,
    /// Finger lifted.
    Ended,
    /// System cancelled the touch (an incoming call, the palm rejected, a system gesture took
    /// the finger): it ends like [`Ended`](Self::Ended) but is no tap, no click — see
    /// [`Input::just_cancelled_touches`].
    Cancelled,
}

impl From<winit::event::TouchPhase> for TouchPhase {
    fn from(p: winit::event::TouchPhase) -> Self {
        use winit::event::TouchPhase as W;
        match p {
            W::Started => Self::Started,
            W::Moved => Self::Moved,
            W::Ended => Self::Ended,
            W::Cancelled => Self::Cancelled,
        }
    }
}

/// One active finger.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Touch {
    /// Stable id while the finger is down.
    pub id: u64,
    /// Position in physical pixels.
    pub position: Vec2,
    /// Position when the touch started.
    pub start: Vec2,
    /// Movement since last frame.
    pub delta: Vec2,
}

/// Two fingers on the screen ([`Input::gesture`]): where they are and what they did this frame.
/// The window runner fills it from the fingers when [`crate::touch_pointer::TouchMouse`] is on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TouchGesture {
    /// The point between the fingers when the second one came down (physical pixels).
    pub start: Vec2,
    /// The point between the fingers now.
    pub center: Vec2,
    /// This frame: the fingers' distance over what it was (1.0: unchanged, above: apart).
    pub zoom: f32,
    /// This frame: how far the line between the fingers turned, in radians. Positive is
    /// clockwise as seen on the screen (y points down).
    pub rotate: f32,
    /// This frame: how far the point between the fingers moved, in physical pixels.
    pub pan: Vec2,
    /// The gesture began this frame.
    pub just_started: bool,
}

/// Gamepad buttons, named by their place on the pad (Xbox / PlayStation names in the
/// comments). The window runner fills them from the OS (`space3d_platform::gamepad` on desktop, key
/// events on Android); tests and scripts inject them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GamepadButton {
    /// A / Cross.
    South,
    /// B / Circle.
    East,
    /// Y / Triangle.
    North,
    /// X / Square.
    West,
    /// Left bumper.
    LeftShoulder,
    /// Right bumper.
    RightShoulder,
    /// Start / Options.
    Start,
    /// Select / Share.
    Select,
    /// D-pad up.
    DPadUp,
    /// D-pad down.
    DPadDown,
    /// D-pad left.
    DPadLeft,
    /// D-pad right.
    DPadRight,
    /// Left trigger as a button (LT / L2): down once the trigger is pulled half way.
    LeftTrigger,
    /// Right trigger as a button (RT / R2): down once the trigger is pulled half way.
    RightTrigger,
    /// Left stick pressed in (L3).
    LeftThumb,
    /// Right stick pressed in (R3).
    RightThumb,
    /// Guide / PS / Home.
    Mode,
}

/// A gamepad was plugged in or went away this frame ([`Input::gamepad_changes`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GamepadChange {
    /// The pad with this id is now there ([`Input::gamepad`]).
    Connected(u32),
    /// The pad with this id is gone: its buttons and axes with it.
    Disconnected(u32),
}

/// Gamepad axes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GamepadAxis {
    /// Left stick horizontal.
    LeftStickX,
    /// Left stick vertical.
    LeftStickY,
    /// Right stick horizontal.
    RightStickX,
    /// Right stick vertical.
    RightStickY,
    /// Left trigger 0..1.
    LeftTrigger,
    /// Right trigger 0..1.
    RightTrigger,
}

impl GamepadAxis {
    fn index(self) -> usize {
        self as usize
    }
}

/// Pressed / just-pressed / just-released sets for one kind of button.
#[derive(Clone, Debug)]
pub struct ButtonState<T: Copy + Eq + Hash> {
    pressed: HashSet<T>,
    just_pressed: HashSet<T>,
    just_released: HashSet<T>,
}

impl<T: Copy + Eq + Hash> Default for ButtonState<T> {
    fn default() -> Self {
        Self {
            pressed: HashSet::new(),
            just_pressed: HashSet::new(),
            just_released: HashSet::new(),
        }
    }
}

impl<T: Copy + Eq + Hash> ButtonState<T> {
    /// Button went down (ignores OS key repeat).
    pub fn press(&mut self, b: T) {
        if self.pressed.insert(b) {
            self.just_pressed.insert(b);
        }
    }
    /// Button went up.
    pub fn release(&mut self, b: T) {
        if self.pressed.remove(&b) {
            self.just_released.insert(b);
        }
    }
    /// Held.
    pub fn pressed(&self, b: T) -> bool {
        self.pressed.contains(&b)
    }
    /// Went down this frame.
    pub fn just_pressed(&self, b: T) -> bool {
        self.just_pressed.contains(&b)
    }
    /// Went up this frame.
    pub fn just_released(&self, b: T) -> bool {
        self.just_released.contains(&b)
    }
    /// All held buttons.
    pub fn iter_pressed(&self) -> impl Iterator<Item = T> + '_ {
        self.pressed.iter().copied()
    }
    /// Release everything (focus loss).
    pub fn release_all(&mut self) {
        let held: Vec<T> = self.pressed.drain().collect();
        self.just_released.extend(held);
    }
    fn end_frame(&mut self) {
        self.just_pressed.clear();
        self.just_released.clear();
    }
}

/// State of one gamepad.
#[derive(Clone, Debug, Default)]
pub struct Gamepad {
    /// Buttons.
    pub buttons: ButtonState<GamepadButton>,
    axes: [f32; 6],
    name: String,
}

impl Gamepad {
    /// What the OS calls the pad ("Xbox 360 Controller"); empty when it gave no name.
    pub fn name(&self) -> &str {
        &self.name
    }
    /// Axis value (-1..1 for sticks, 0..1 for triggers).
    pub fn axis(&self, axis: GamepadAxis) -> f32 {
        self.axes[axis.index()]
    }
}

/// Keyboard, mouse, touch and gamepad state (resource).
#[derive(Clone, Debug, Default)]
pub struct Input {
    keys: ButtonState<KeyCode>,
    mouse: ButtonState<MouseButton>,
    mouse_position: Option<Vec2>,
    mouse_delta: Vec2,
    wheel: Vec2,
    touches: Vec<Touch>,
    started_touches: Vec<u64>,
    ended_touches: Vec<Touch>,
    cancelled_touches: Vec<Touch>,
    gesture: Option<TouchGesture>,
    /// The gesture's fingers lifted: it is this frame's last.
    gesture_over: bool,
    text: String,
    /// The OS input method's events of the frame, in order (`Input::ime_events`).
    ime_events: Vec<ImeEvent>,
    gamepads: HashMap<u32, Gamepad>,
    gamepad_changes: Vec<GamepadChange>,
    window_size: Vec2,
    key_events: Vec<KeyEvent>,
    logical_keys: HashMap<KeyCode, LogicalKey>,
    layout: KeyboardLayout,
    mouse_button_events: Vec<MouseButtonEvent>,
    /// Buttons whose current press the window runner delivered from the OS (not injected).
    os_pressed: HashSet<MouseButton>,
    /// Modifier keys held only because the system named them (`Input::inject_modifiers`).
    told_modifiers: HashSet<KeyCode>,
}

impl Input {
    // ---- queries ----------------------------------------------------------------------

    /// Key held.
    pub fn pressed(&self, key: KeyCode) -> bool {
        self.keys.pressed(key)
    }
    /// Key went down this frame.
    pub fn just_pressed(&self, key: KeyCode) -> bool {
        self.keys.just_pressed(key)
    }
    /// Key went up this frame.
    pub fn just_released(&self, key: KeyCode) -> bool {
        self.keys.just_released(key)
    }
    /// Any of `keys` held.
    pub fn any_pressed(&self, keys: impl IntoIterator<Item = KeyCode>) -> bool {
        keys.into_iter().any(|k| self.pressed(k))
    }
    /// Keyboard state.
    pub fn keys(&self) -> &ButtonState<KeyCode> {
        &self.keys
    }
    /// Mouse button held.
    pub fn mouse_pressed(&self, b: MouseButton) -> bool {
        self.mouse.pressed(b)
    }
    /// Mouse button went down this frame.
    pub fn mouse_just_pressed(&self, b: MouseButton) -> bool {
        self.mouse.just_pressed(b)
    }
    /// Mouse button went up this frame.
    pub fn mouse_just_released(&self, b: MouseButton) -> bool {
        self.mouse.just_released(b)
    }
    /// The held button `b` went down through an event of the OS window (the window runner),
    /// not through an injection ([`Self::inject_mouse_button_down`]: tests, replays, scripted
    /// input). Only such a press can be checked against the OS's button state (see
    /// [`MouseButtonCause::OsReconciled`]): the OS never held an injected one.
    pub fn mouse_press_from_os(&self, b: MouseButton) -> bool {
        self.mouse.pressed(b) && self.os_pressed.contains(&b)
    }
    /// This frame's mouse button presses and releases in order, each with the cursor position
    /// at the time and its cause (a release the focus loss or the OS state caused is a cancel:
    /// [`MouseButtonEvent::cancelled`]). Only changes are recorded: a press of a held button or
    /// a release of a button that is up adds nothing. Cleared in `end_frame`.
    ///
    /// The per-frame edges ([`Self::mouse_just_pressed`], [`Self::mouse_just_released`]) lose
    /// the order: a release and a new press in one frame (a fast double click) show both edges
    /// with the button held; the events say it went up first.
    pub fn mouse_button_events(&self) -> &[MouseButtonEvent] {
        &self.mouse_button_events
    }
    /// Cursor position in physical pixels (None when outside the window).
    pub fn mouse_position(&self) -> Option<Vec2> {
        self.mouse_position
    }
    /// Mouse movement this frame (raw motion when available, else cursor delta).
    pub fn mouse_delta(&self) -> Vec2 {
        self.mouse_delta
    }
    /// Scroll this frame in lines (x, y).
    pub fn wheel_delta(&self) -> Vec2 {
        self.wheel
    }
    /// Active touches.
    pub fn touches(&self) -> &[Touch] {
        &self.touches
    }
    /// Active touch by id.
    pub fn touch(&self, id: u64) -> Option<&Touch> {
        self.touches.iter().find(|t| t.id == id)
    }
    /// Touch ids that started this frame.
    pub fn just_started_touches(&self) -> &[u64] {
        &self.started_touches
    }
    /// Touches that ended this frame (last known state): lifted fingers and touches the system
    /// cancelled ([`Self::just_cancelled_touches`]).
    pub fn just_ended_touches(&self) -> &[Touch] {
        &self.ended_touches
    }
    /// The touches of [`Self::just_ended_touches`] that the system cancelled
    /// ([`TouchPhase::Cancelled`]) rather than the player lifting the finger: not taps, and
    /// games should not fire on their release. The UI sends them as cancelled releases too (no
    /// click). Cleared in `end_frame`.
    pub fn just_cancelled_touches(&self) -> &[Touch] {
        &self.cancelled_touches
    }
    /// The two-finger gesture going on, with this frame's zoom, turn and pan (`None`: no two
    /// fingers, or nothing turns fingers into gestures). The frame the fingers lift it is
    /// still there, with what they did last.
    pub fn gesture(&self) -> Option<&TouchGesture> {
        self.gesture.as_ref()
    }
    /// Text typed this frame: the text of key events, and what a phone's or the web's keyboard
    /// sends. On a desktop an input method's commit is not in it but in [`Self::ime_events`]
    /// (`space3d-ui` enters it into the text field once).
    pub fn text(&self) -> &str {
        &self.text
    }
    /// What the OS input method (IME: Chinese, Japanese, Korean typing) did this frame, in order:
    /// the composition as it grows and the committed text (see [`ImeEvent`]). Only on a desktop
    /// whose window runner asked for the input method (`WindowPlugin::ime`; while a text field
    /// has the focus); cleared in `end_frame`. `space3d-ui` makes egui's IME events of it.
    pub fn ime_events(&self) -> &[ImeEvent] {
        &self.ime_events
    }
    /// Gamepad by id.
    pub fn gamepad(&self, id: u32) -> Option<&Gamepad> {
        self.gamepads.get(&id)
    }
    /// Connected gamepad ids (in no order).
    pub fn gamepad_ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.gamepads.keys().copied()
    }
    /// The pads plugged in and unplugged this frame, in order. Cleared in `end_frame`.
    pub fn gamepad_changes(&self) -> &[GamepadChange] {
        &self.gamepad_changes
    }
    /// `button` went down this frame on any pad.
    pub fn any_gamepad_just_pressed(&self, button: GamepadButton) -> bool {
        self.gamepads.values().any(|p| p.buttons.just_pressed(button))
    }
    /// `button` is held on any pad.
    pub fn any_gamepad_pressed(&self, button: GamepadButton) -> bool {
        self.gamepads.values().any(|p| p.buttons.pressed(button))
    }
    /// `axis` of the pad that pushes it furthest (0 without a pad).
    pub fn any_gamepad_axis(&self, axis: GamepadAxis) -> f32 {
        self.gamepads
            .values()
            .map(|p| p.axis(axis))
            .fold(0.0, |best: f32, v| if v.abs() > best.abs() { v } else { best })
    }
    /// The stick (`x`, `y`: its two axes) of the pad that pushes it furthest, whole: with two
    /// pads off their rest the answer is one pad's stick, never one pad's x beside the
    /// other's y (which [`Self::any_gamepad_axis`] asked twice would give). Zero without a pad.
    pub fn any_gamepad_stick(&self, x: GamepadAxis, y: GamepadAxis) -> Vec2 {
        self.gamepads
            .values()
            .map(|p| Vec2::new(p.axis(x), p.axis(y)))
            .fold(Vec2::ZERO, |best, v| {
                if v.length_squared() > best.length_squared() {
                    v
                } else {
                    best
                }
            })
    }
    /// Window size in physical pixels (for normalized touch regions).
    pub fn window_size(&self) -> Vec2 {
        self.window_size
    }

    // ---- keyboard layout ----------------------------------------------------------------

    /// This frame's keyboard events in order, with their logical keys (runner and
    /// [`Self::inject_key_event`]; the plain `inject_key_*` methods add none). Cleared in
    /// `end_frame`.
    pub fn key_events(&self) -> &[KeyEvent] {
        &self.key_events
    }

    /// The layout's key ([`KeyEvent::key`]) of the most recent event of physical `key`, e.g.
    /// `Character("z")` for `KeyCode::KeyW` on AZERTY. Kept after release; `None` until the
    /// key produced a [`KeyEvent`].
    pub fn logical_key(&self, key: KeyCode) -> Option<&LogicalKey> {
        self.logical_keys.get(&key)
    }

    /// What physical `key` prints on the current layout without modifiers (`"q"` for
    /// `KeyA` on AZERTY; dead keys: the base character), or the English name of a
    /// non-character key (`"Space"`, `"Enter"`, `"Shift"`, `"F1"` — localize those). `None`
    /// while a character key's label is unknown (no OS table and not pressed yet). See
    /// [`crate::layout`].
    pub fn key_label(&self, key: KeyCode) -> Option<String> {
        self.key_label_info(key).map(|l| l.text)
    }

    /// [`Self::key_label`] with the shifted character and the label's source.
    pub fn key_label_info(&self, key: KeyCode) -> Option<KeyLabel> {
        if crate::layout::is_writing_system_key(key) {
            return self.layout.label(key);
        }
        english_key_name(key).map(|name| KeyLabel {
            key,
            text: name.to_owned(),
            shifted: None,
            source: KeyLabelSource::Named,
        })
    }

    /// Key-cap text for physical `key`, never empty: [`KeyLabel::cap`] of the layout label
    /// (`"Q"` for `KeyA` on AZERTY), else the US QWERTY character of that position (`"A"`),
    /// else the key code name.
    pub fn key_cap(&self, key: KeyCode) -> String {
        if let Some(label) = self.key_label_info(key) {
            return label.cap();
        }
        match crate::layout::us_qwerty_label(key) {
            Some(us) => us.to_uppercase(),
            None => format!("{key:?}"),
        }
    }

    /// The keyboard layout labels (OS table + learned).
    pub fn keyboard_layout(&self) -> &KeyboardLayout {
        &self.layout
    }

    /// Mutable keyboard layout labels (custom platforms, tests).
    pub fn keyboard_layout_mut(&mut self) -> &mut KeyboardLayout {
        &mut self.layout
    }

    /// Re-read the OS layout table now (see [`KeyboardLayout::refresh_from_os`]; the window
    /// runner already does this at start-up, on focus and on layout changes). Returns whether
    /// the labels changed.
    pub fn refresh_keyboard_layout(&mut self) -> bool {
        self.layout.refresh_from_os()
    }
}

/// Something that can trigger an action.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Binding {
    /// Keyboard key.
    Key(KeyCode),
    /// Mouse button.
    Mouse(MouseButton),
    /// Any finger on the screen. The released edge also comes when the system cancelled the
    /// touch ([`TouchPhase::Cancelled`]; the value goes to zero either way): an action that must
    /// not fire on a cancel checks [`Input::just_cancelled_touches`] too.
    TouchAny,
    /// A finger inside a normalized screen rectangle (`min`/`max` in 0..1, origin top-left):
    /// virtual buttons on mobile. The released edge is the same as [`Binding::TouchAny`]'s for a
    /// cancelled touch.
    TouchRegion {
        /// Top-left corner.
        min: Vec2,
        /// Bottom-right corner.
        max: Vec2,
    },
    /// Gamepad button on any pad.
    GamepadButton(GamepadButton),
    /// Gamepad axis beyond `threshold` (negative thresholds trigger below it).
    GamepadAxis {
        /// Axis.
        axis: GamepadAxis,
        /// Activation threshold.
        threshold: f32,
    },
}

/// Named actions → bindings (resource).
#[derive(Clone, Debug, Default)]
pub struct ActionMap {
    bindings: HashMap<String, Vec<Binding>>,
}

impl ActionMap {
    /// Add a binding to an action.
    pub fn bind(&mut self, action: impl Into<String>, binding: Binding) -> &mut Self {
        self.bindings.entry(action.into()).or_default().push(binding);
        self
    }
    /// Remove all bindings of an action.
    pub fn unbind(&mut self, action: &str) {
        self.bindings.remove(action);
    }
    /// Bindings of an action.
    pub fn bindings(&self, action: &str) -> &[Binding] {
        self.bindings.get(action).map_or(&[], Vec::as_slice)
    }
    /// All action names.
    pub fn actions(&self) -> impl Iterator<Item = &str> {
        self.bindings.keys().map(String::as_str)
    }
}

/// Per-frame state of one action.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ActionValue {
    /// Any binding held.
    pub pressed: bool,
    /// Became active this frame.
    pub just_pressed: bool,
    /// Became inactive this frame.
    pub just_released: bool,
    /// Analog strength 0..1 (1 for digital bindings).
    pub value: f32,
}

/// Evaluated actions (resource, updated in `Stage::PreUpdate`).
#[derive(Clone, Debug, Default)]
pub struct ActionState {
    values: HashMap<String, ActionValue>,
}

impl ActionState {
    /// Full state of an action.
    pub fn get(&self, action: &str) -> ActionValue {
        self.values.get(action).copied().unwrap_or_default()
    }
    /// Action held.
    pub fn pressed(&self, action: &str) -> bool {
        self.get(action).pressed
    }
    /// Action started this frame.
    pub fn just_pressed(&self, action: &str) -> bool {
        self.get(action).just_pressed
    }
    /// Action ended this frame.
    pub fn just_released(&self, action: &str) -> bool {
        self.get(action).just_released
    }
    /// Analog value.
    pub fn value(&self, action: &str) -> f32 {
        self.get(action).value
    }
    /// `value(positive) - value(negative)`.
    pub fn axis(&self, negative: &str, positive: &str) -> f32 {
        self.value(positive) - self.value(negative)
    }

    /// Recompute from input.
    pub fn update(&mut self, map: &ActionMap, input: &Input) {
        for (name, bindings) in &map.bindings {
            let mut value = 0.0f32;
            let mut edge_down = false;
            let mut edge_up = false;
            for b in bindings {
                let (v, down, up) = eval(b, input);
                value = value.max(v);
                edge_down |= down;
                edge_up |= up;
            }
            let prev = self.values.get(name).copied().unwrap_or_default();
            let pressed = value > 0.0;
            let state = ActionValue {
                pressed,
                just_pressed: edge_down || (pressed && !prev.pressed),
                just_released: edge_up || (!pressed && prev.pressed),
                value,
            };
            match self.values.get_mut(name) {
                Some(v) => *v = state,
                None => {
                    self.values.insert(name.clone(), state);
                }
            }
        }
        self.values.retain(|k, _| map.bindings.contains_key(k));
    }
}

/// (value, just-down edge, just-up edge) of one binding.
fn eval(b: &Binding, input: &Input) -> (f32, bool, bool) {
    let digital = |p: bool| if p { 1.0 } else { 0.0 };
    match *b {
        Binding::Key(k) => (digital(input.pressed(k)), input.just_pressed(k), input.just_released(k)),
        Binding::Mouse(m) => (
            digital(input.mouse_pressed(m)),
            input.mouse_just_pressed(m),
            input.mouse_just_released(m),
        ),
        Binding::TouchAny => (
            digital(!input.touches().is_empty()),
            !input.just_started_touches().is_empty(),
            !input.just_ended_touches().is_empty(),
        ),
        Binding::TouchRegion { min, max } => {
            let size = input.window_size().max(Vec2::ONE);
            let inside = |p: Vec2| {
                let n = p / size;
                n.cmpge(min).all() && n.cmple(max).all()
            };
            let held = input.touches().iter().any(|t| inside(t.position));
            let started = input
                .touches()
                .iter()
                .any(|t| inside(t.position) && input.just_started_touches().contains(&t.id));
            let ended = input.just_ended_touches().iter().any(|t| inside(t.position));
            (digital(held), started, ended)
        }
        Binding::GamepadButton(button) => {
            let mut r = (0.0, false, false);
            for id in input.gamepad_ids() {
                let pad = input.gamepad(id).expect("listed");
                r.0 = f32::max(r.0, digital(pad.buttons.pressed(button)));
                r.1 |= pad.buttons.just_pressed(button);
                r.2 |= pad.buttons.just_released(button);
            }
            r
        }
        Binding::GamepadAxis { axis, threshold } => {
            let mut v = 0.0f32;
            for id in input.gamepad_ids() {
                let a = input.gamepad(id).expect("listed").axis(axis);
                let active = if threshold >= 0.0 { a > threshold } else { a < threshold };
                if active {
                    v = v.max(a.abs());
                }
            }
            (v, false, false)
        }
    }
}

/// Registers [`Input`], [`ActionMap`], [`ActionState`] and their per-frame systems.
pub struct InputPlugin;

impl Plugin for InputPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Input>()
            .init_resource::<ActionMap>()
            .init_resource::<ActionState>();
        // Fingers as the mouse: off until a window or the game turns it on.
        app.init_resource::<crate::touch_pointer::TouchMouse>();
        app.add_system_ordered(
            Stage::PreUpdate,
            crate::touch_pointer::TouchMouse::ORDER,
            "input::touch_mouse",
            |ctx| {
                ctx.resources
                    .scope::<crate::touch_pointer::TouchMouse, _>(|res, mouse| {
                        mouse.frame(res.expect_mut::<Input>());
                    });
            },
        );
        app.add_system_named(Stage::PreUpdate, "input::update_actions", |ctx| {
            ctx.resources.scope::<ActionState, _>(|res, state| {
                state.update(res.expect::<ActionMap>(), res.expect::<Input>());
            });
        });
        app.add_system_named(Stage::Last, "input::end_frame", |ctx| {
            ctx.resources.expect_mut::<Input>().end_frame();
        });
    }
}

#[cfg(test)]
mod tests;
