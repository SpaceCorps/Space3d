//! Translation of `space3d_input::Input` state into egui events.
//!
//! `Input` is state-based (held keys + per-frame edges), so events are reconstructed from the
//! edges every frame: pointer moves, button presses/releases (a press and release in the same
//! frame become a click), wheel, keys, typed text and touches. Because tests drive the same
//! `Input` resource through `inject_*`, UI interaction is fully scriptable.
//!
//! Keys follow the player's keyboard layout like egui-winit: `Event::Key::key` is the
//! **logical** key of the press ([`egui_logical_key`] of winit's logical key, then of the
//! modifier-free key) and `physical_key` the physical one ([`egui_key`]). When the layout's key
//! has no egui equivalent (non-Latin layouts, AZERTY's digit row) or no logical key was
//! recorded (legacy `inject_key_*` events), the physical key is used for both — so `Ctrl/Cmd+Z`
//! undoes with the key labelled Z (physical `KeyW` on AZERTY), and on a Cyrillic layout with the
//! key in Z's position. A key's release reuses the egui key of its press. Hotkeys read from
//! egui (`key_pressed(egui::Key::M)`) therefore fire on the key labelled M; to compare them
//! with physical-key bindings, translate with [`physical_key_for_egui_key`].
//!
//! **Modifiers.** A key event carries the modifiers held when it happened, from the order of
//! [`Input::key_events`], not those left at the end of the frame: a shortcut whose keys all go
//! down and up between two frames (a page that draws slowly) is still that shortcut, and types
//! nothing. Keys pressed without an event (`inject_key_down`) have no order; they get what is
//! held at the end of the frame.
//!
//! **Pointer.** Mouse buttons are sent in the order they happened
//! ([`Input::mouse_button_events`]), each where the cursor was at the time: egui's pointer first
//! moves there (so a release after a move beyond egui's click distance is no click), then the
//! button event; after the frame's buttons the pointer moves to where the cursor is now. A fast
//! double click's release and second press in one frame therefore leave the button down, as in
//! `Input`. A button event while the cursor is outside the window (the release of a drag that
//! left it) is sent at the last position egui saw, and the pointer is gone again right after
//! (`PointerGone`), so it re-enters no hover: nothing at (0, 0) reacts.
//!
//! **Focus.** `Event::WindowFocused` is sent when the window's focus changes; egui then forgets
//! the keys and modifiers it holds.
//!
//! **Cancelled releases.** A release that no device event reported — the window lost the
//! focus ([`Input::release_all`]) or the OS shows the button up although its release never
//! arrived ([`space3d_input::MouseButtonCause`]) — cancels the press, like switching away
//! from a native app mid-drag: egui registers **no click and no drop**. The pointer first
//! detours far off-screen (beyond any click distance, so egui's press can no longer be a click),
//! comes back, and the button is released where the cursor is: drags end (`drag_stopped`), a
//! dragged slider stays at its value. The drag-and-drop payload is cleared before the pass, so
//! no drop zone receives it. Any button egui still holds that `Input` does not (egui was
//! disabled meanwhile, `Input` was replaced) is released the same way. A system-cancelled touch
//! ([`space3d_input::TouchPhase::Cancelled`]) is a cancelled release of the primary button,
//! not a tap. A cancel only concerns its own button: it is ordered ahead of the other buttons'
//! clicks of its frame, so it cannot end one of them. A release outside the window is no click
//! and drops nothing either (egui's pointer detours off-screen first, as for a cancel).
//!
//! Game code that decides drops or "release over X" from egui (`Response::drag_stopped`,
//! `hovered()` / `contains_pointer()` with `any_released()`, ...) sees a cancelled release as an ordinary one, since
//! egui knows no other: ask [`pointer_cancelled_this_frame`] /
//! [`pointer_cancel_cause`] (or the same on `EguiContext`) whether this frame's release was a
//! cancel.
//!
//! **No pointer position yet.** A button event before any pointer position is known (nothing
//! moved the cursor into the window yet, e.g. a test that presses first) is dropped rather than
//! sent to (0, 0): a press is ignored and so is its release, whenever it comes. Buttons work as
//! soon as one position was seen.
//!
//! `Input` drops the OS's key repeats (a held key is simply "pressed"), but egui text fields
//! only act on key *presses*, so held editing/navigation keys ([`REPEAT_KEYS`]: Backspace,
//! Delete, arrows, Home/End, ...) get synthesized repeat presses: after [`REPEAT_DELAY`]
//! seconds, one every [`REPEAT_INTERVAL`]. The timing uses `space3d_core::Time`, so it is
//! deterministic under `App::step_ticks`.

#![warn(missing_docs)]

use space3d_core::glam::Vec2;
use space3d_input::{ImeEvent, Input, KeyCode, MouseButton, MouseButtonCause, MouseButtonEvent};

mod keyboard;
use keyboard::{KEYS, press_key};
pub use keyboard::{egui_key, egui_logical_key, physical_key_for_egui_key};

/// Held keys that auto-repeat (editing and navigation keys; printable characters repeat
/// through the OS text events instead).
pub const REPEAT_KEYS: &[KeyCode] = {
    use KeyCode as K;
    &[
        K::Backspace,
        K::Delete,
        K::ArrowLeft,
        K::ArrowRight,
        K::ArrowUp,
        K::ArrowDown,
        K::Home,
        K::End,
        K::PageUp,
        K::PageDown,
        K::Enter,
        K::NumpadEnter,
        K::Tab,
    ]
};
/// Seconds a key must be held before it starts repeating.
pub const REPEAT_DELAY: f64 = 0.5;
/// Seconds between synthesized repeats.
pub const REPEAT_INTERVAL: f64 = 1.0 / 30.0;
/// Upper bound on repeats emitted per key and frame (long frames do not burst).
const MAX_REPEATS_PER_FRAME: u32 = 4;

const BUTTONS: [(MouseButton, egui::PointerButton); 5] = [
    (MouseButton::Left, egui::PointerButton::Primary),
    (MouseButton::Right, egui::PointerButton::Secondary),
    (MouseButton::Middle, egui::PointerButton::Middle),
    (MouseButton::Back, egui::PointerButton::Extra1),
    (MouseButton::Forward, egui::PointerButton::Extra2),
];

/// Where egui's pointer detours before a cancelled release: far off-screen, beyond any click
/// distance from a press, so the release that follows is no click.
const CANCEL_DETOUR: egui::Pos2 = egui::pos2(-1.0e6, -1.0e6);

/// The pointer releases of the last egui pass that were cancels, by button (kept in egui's
/// temporary data by `ui::begin_frame`, so code that only has an [`egui::Context`] can read
/// them: [`pointer_cancel_cause`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PointerCancels([Option<MouseButtonCause>; BUTTONS.len()]);

fn pointer_cancels_id() -> egui::Id {
    egui::Id::unique("space3d_ui::pointer_cancels")
}

impl PointerCancels {
    /// Make this frame's cancellations available to widgets via [`pointer_cancel_cause`].
    /// Publish [`PointerCancels::default()`] for a frame with no input.
    pub fn publish(self, ctx: &egui::Context) {
        ctx.data_mut(|d| d.insert_temp(pointer_cancels_id(), self));
    }
}

/// Why `button`'s release in this frame's egui pass was cancelled ([`MouseButtonCause`]:
/// [`FocusLost`](MouseButtonCause::FocusLost) or [`OsReconciled`](MouseButtonCause::OsReconciled)),
/// or `None`: it was not released this frame, or it was released by the device.
///
/// A cancelled release is registered by egui as no click and no drop, but it still ends the
/// press: `Response::drag_stopped`, `PointerState::button_released` and `any_released` are
/// `true` in that frame. Logic that acts on the end of a drag or press should check this and
/// undo instead:
///
/// ```no_run
/// # use space3d_ui_input::pointer_cancelled_this_frame;
/// # fn drop_item_here() {}
/// # fn ui(ctx: &egui::Context, zone: &egui::Response) {
/// if zone.contains_pointer() && ctx.input(|i| i.pointer.any_released()) && !pointer_cancelled_this_frame(ctx) {
///     drop_item_here();
/// }
/// # }
/// ```
///
/// Valid from `Stage::PreUpdate` (`ui::begin_frame`) of the frame until the next one's; a
/// system-cancelled touch counts as the primary button, cause `FocusLost` (the app lost the
/// finger to the system). The host publishes this state with [`PointerCancels::publish`].
pub fn pointer_cancel_cause(ctx: &egui::Context, button: egui::PointerButton) -> Option<MouseButtonCause> {
    let cancels = ctx.data(|d| d.get_temp::<PointerCancels>(pointer_cancels_id()))?;
    cancels.0[button as usize]
}

/// Whether any pointer button's release in this frame's egui pass was a cancel
/// ([`pointer_cancel_cause`]).
pub fn pointer_cancelled_this_frame(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<PointerCancels>(pointer_cancels_id()))
        .is_some_and(|c| c.0.iter().any(Option::is_some))
}

/// Modifier state derived from the keys `held` says are down.
fn modifiers(held: impl Fn(KeyCode) -> bool) -> egui::Modifiers {
    use KeyCode as K;
    let shift = held(K::ShiftLeft) || held(K::ShiftRight);
    let ctrl = held(K::ControlLeft) || held(K::ControlRight);
    let alt = held(K::AltLeft) || held(K::AltRight);
    let sup = held(K::SuperLeft) || held(K::SuperRight);
    let mac = cfg!(any(target_os = "macos", target_os = "ios"));
    egui::Modifiers {
        alt,
        ctrl,
        shift,
        mac_cmd: mac && sup,
        command: if mac {
            sup
        } else if cfg!(target_arch = "wasm32") {
            ctrl || sup
        } else {
            ctrl
        },
    }
}

/// The modifiers held at one moment of a frame.
#[derive(Clone, Copy)]
struct Held {
    mods: egui::Modifiers,
    /// [`altgr_held`].
    altgr: bool,
}

impl Held {
    fn new(held: impl Fn(KeyCode) -> bool) -> Self {
        let mods = modifiers(&held);
        Self {
            mods,
            altgr: altgr_held(&held, mods),
        }
    }

    /// At the end of the frame.
    fn now(input: &Input) -> Self {
        Self::new(|key| input.pressed(key))
    }

    /// Right after event `i` of the frame's [`Input::key_events`]: what is held at the frame's
    /// end, with the modifier keys' later events undone. A shortcut that goes down and up
    /// between two frames (a page that draws slowly, a fast tap) has left no modifier held at
    /// the end of the frame it is read in: read there, Ctrl+S would be a plain S.
    fn after_event(input: &Input, i: usize) -> Self {
        let later = &input.key_events()[i + 1..];
        Self::new(|key| match later.iter().find(|e| e.physical == key) {
            Some(e) => !e.pressed || e.repeat,
            None => input.pressed(key),
        })
    }

    /// At the frame's last press (or release) of `key`; the end of the frame when it came
    /// without an event ([`Input::inject_key_down`]).
    fn at(input: &Input, key: KeyCode, pressed: bool) -> Self {
        let event = |e: &space3d_input::KeyEvent| e.physical == key && e.pressed == pressed && !e.repeat;
        match input.key_events().iter().rposition(event) {
            Some(i) => Self::after_event(input, i),
            None => Self::now(input),
        }
    }

    /// What egui gets with a key event ([`key_modifiers`]).
    fn for_keys(self) -> egui::Modifiers {
        key_modifiers(self.mods, self.altgr)
    }

    /// A shortcut's modifiers: its keys type no text (the AltGr layer does, see [`altgr_held`]).
    fn chord(self) -> bool {
        !self.altgr && (self.mods.command || self.mods.ctrl)
    }
}

/// The text typed this frame, without what the keys of a shortcut would type.
fn typed_text(input: &Input) -> String {
    let chord_now = Held::now(input).chord();
    let mut typed = String::new();
    let mut rest = input.text();
    for (i, e) in input.key_events().iter().enumerate() {
        let Some(text) = e.text.as_deref().filter(|t| e.pressed && !t.is_empty()) else {
            continue;
        };
        let Some(at) = rest.find(text) else { continue };
        // (what lies between came from no key: an on-screen keyboard, a script)
        if !chord_now {
            typed.push_str(&rest[..at]);
        }
        if !Held::after_event(input, i).chord() {
            typed.push_str(text);
        }
        rest = &rest[at + text.len()..];
    }
    if !chord_now {
        typed.push_str(rest);
    }
    typed.retain(printable);
    typed
}

/// Whether the AltGr layer is held: Ctrl and Alt together, and no Super key. Windows reports AltGr as Ctrl+Alt (a browser on Windows
/// does too: `ctrlKey` and `altKey`, and winit's web input holds both `ControlLeft` and `AltRight`), and it maps Ctrl+Alt of either Alt
/// to the AltGr layer, so what the platform delivers as text under it (`$ @ { } [ ] \ ~ €` and the letters of the Estonian, Polish or
/// Hungarian layouts) is typed text and not a shortcut. A chord with Ctrl alone, or with Cmd or the Windows key, stays one.
fn altgr_held(held: impl Fn(KeyCode) -> bool, mods: egui::Modifiers) -> bool {
    mods.ctrl && mods.alt && !held(KeyCode::SuperLeft) && !held(KeyCode::SuperRight)
}

/// The modifiers egui gets with a key event. Under AltGr the Ctrl is the fake one that comes with it, so the key event carries Alt and Shift and no Ctrl and no Command: egui's text
/// fields run Ctrl and Command chords on a key event whatever Alt says (`TextEdit`: Ctrl+A selects all, Ctrl+Z and Ctrl+Y undo and redo, Ctrl+H, +K, +U and +W delete), and the
/// character AltGr+A, +Z, +H, +K, +U or +W types (the Polish ą and ż, the Maltese ħ, the Nordic å) arrives as an `Event::Text` after the key event in the same pass: with the chord live, "ą" would
/// replace the whole field and "å" would take the word before the cursor with it. (`ModifiersChanged` still says Ctrl and Alt: that is what is held.)
fn key_modifiers(mods: egui::Modifiers, altgr: bool) -> egui::Modifiers {
    if altgr {
        egui::Modifiers {
            ctrl: false,
            command: false,
            ..mods
        }
    } else {
        mods
    }
}

fn printable(c: char) -> bool {
    let private_use = ('\u{e000}'..='\u{f8ff}').contains(&c)
        || ('\u{f0000}'..='\u{ffffd}').contains(&c)
        || ('\u{100000}'..='\u{10fffd}').contains(&c);
    !private_use && !c.is_control()
}

/// Keep one translator per egui context across frames. It remembers the pointer,
/// pressed buttons, focus, modifiers and key-repeat timers.
///
/// ```
/// use space3d_input::{Input, KeyCode};
/// use space3d_ui_input::{InputTranslator, REPEAT_DELAY};
///
/// let mut translator = InputTranslator::default();
/// let mut input = Input::default();
/// let mut events = Vec::new();
/// input.inject_key_down(KeyCode::Backspace);
/// translator.translate(&input, 1.0, 0.0, "", &mut events);
/// input.end_frame();
/// events.clear();
/// translator.translate(&input, 1.0, REPEAT_DELAY, "", &mut events);
/// assert!(events.iter().any(|e| matches!(e, egui::Event::Key {
///     key: egui::Key::Backspace, pressed: true, repeat: true, ..
/// })));
/// ```
#[derive(Default)]
pub struct InputTranslator {
    /// egui's pointer position as last sent (`None`: gone, `PointerGone` sent).
    last_pos: Option<egui::Pos2>,
    /// The last position sent, kept through `PointerGone`: where button events outside the
    /// window go.
    known_pos: Option<egui::Pos2>,
    /// Mouse buttons egui holds ([`BUTTONS`] order).
    down: [bool; BUTTONS.len()],
    /// Buttons whose press was dropped because no pointer position was known yet: their release
    /// is dropped too ([`BUTTONS`] order).
    ignored: [bool; BUTTONS.len()],
    /// Buttons whose release was cancelled in the last translated frame, and why ([`BUTTONS`]
    /// order; the primary one also for a cancelled pointer touch).
    cancels: [Option<MouseButtonCause>; BUTTONS.len()],
    /// The order the last frame's button events went to egui (indices into
    /// `Input::mouse_button_events`; reused, so a steady state allocates nothing).
    order: Vec<usize>,
    /// egui was told the window has no focus (egui starts focused).
    unfocused: bool,
    last_modifiers: egui::Modifiers,
    /// Touch that emulates the mouse pointer (first finger down).
    pointer_touch: Option<u64>,
    /// Held [`REPEAT_KEYS`] and the time of their next synthesized repeat.
    repeats: Vec<(KeyCode, f64)>,
    /// Held keys and the egui key their press was sent as (the release and repeats reuse it).
    held: Vec<(KeyCode, egui::Key)>,
    /// An input method's composition is going on as far as egui was told: a preedit with text
    /// was sent and no commit, empty preedit or `Disabled` since.
    ime_composing: bool,
}

impl InputTranslator {
    /// `Event::WindowFocused` if the window's focus changed since egui was last told.
    pub fn focus(&mut self, focused: bool, out: &mut Vec<egui::Event>) {
        if focused == self.unfocused {
            self.unfocused = !focused;
            out.push(egui::Event::WindowFocused(focused));
        }
    }

    /// An input method's events as egui's `Event::Ime`, which a focused `TextEdit` takes: a
    /// preedit with text shows it (underlined, in the bound string) and replaces the one before;
    /// a commit replaces the preedit with the finished text. An empty preedit, a commit and a
    /// `Disabled` end a composition. egui 0.36 ignores its deprecated `Enabled`/`Disabled` and
    /// ignores an empty preedit when no composition is going on, so what is sent is only what
    /// it follows: a `Disabled` that finds a composition becomes an empty preedit (the text the
    /// IME was composing is taken out of the field), one that does not is nothing. That holds
    /// while the field that composed still has the focus: a `TextEdit` takes no event of an input
    /// method without it, so a field that lost the focus in the middle of a composition keeps the
    /// letters as plain text (a game that wants them gone drops them when its field loses the
    /// focus: egui's `Event::Ime` tells it a composition was going on).
    fn ime(&mut self, events: &[ImeEvent], out: &mut Vec<egui::Event>) {
        for event in events {
            match event {
                ImeEvent::Enabled => {}
                ImeEvent::Preedit { text, cursor } if !text.is_empty() => {
                    // (the cursor is in characters, within the text: a script's event may not be)
                    let chars = text.chars().count();
                    let active = cursor.as_ref().map(|c| c.start.min(chars)..c.end.min(chars));
                    self.ime_composing = true;
                    out.push(egui::Event::Ime(egui::ImeEvent::Preedit {
                        text: text.clone(),
                        active_range_chars: active.map(|r| r.start.min(r.end)..r.end),
                    }));
                }
                ImeEvent::Commit(text) => {
                    // (a line break is the Enter key's, not text an input method commits)
                    let text: String = text.chars().filter(|c| !c.is_control()).collect();
                    if text.is_empty() {
                        self.end_ime_composition(out);
                    } else {
                        // egui takes the preedit out itself, then enters the text
                        self.ime_composing = false;
                        out.push(egui::Event::Ime(egui::ImeEvent::Commit(text)));
                    }
                }
                ImeEvent::Preedit { .. } | ImeEvent::Disabled => self.end_ime_composition(out),
            }
        }
    }

    /// An empty preedit if a composition is going on (egui takes its text out), else nothing.
    fn end_ime_composition(&mut self, out: &mut Vec<egui::Event>) {
        if std::mem::take(&mut self.ime_composing) {
            out.push(egui::Event::Ime(egui::ImeEvent::Preedit {
                text: String::new(),
                active_range_chars: None,
            }));
        }
    }

    /// Append this frame's egui events for `input` (physical pixels → points with `ppp`).
    /// `time` is the app time in seconds (drives key repeat). Returns whether egui's
    /// drag-and-drop payload must go, undelivered: a release was cancelled (see the module
    /// docs) or a button came up outside the window. [`Self::cancelled_buttons`] tells which
    /// releases were cancels.
    pub fn translate(
        &mut self,
        input: &Input,
        ppp: f32,
        time: f64,
        clipboard: &str,
        out: &mut Vec<egui::Event>,
    ) -> bool {
        let to_points = |p: Vec2| egui::pos2(p.x / ppp, p.y / ppp);
        let now = Held::now(input);
        let mods = now.mods;
        if mods != self.last_modifiers {
            out.push(egui::Event::ModifiersChanged(mods));
            self.last_modifiers = mods;
        }

        // Pointer: the frame's button events in order (cancels early: `button_order`), each
        // where the cursor was; then where the cursor is now.
        let pos = input.mouse_position().map(to_points);
        let mut cancelled = false;
        self.cancels = [None; BUTTONS.len()];
        let events = input.mouse_button_events();
        self.button_order(events);
        for k in 0..self.order.len() {
            let e = &events[self.order[k]];
            let Some(i) = BUTTONS.iter().position(|(b, _)| *b == e.button) else {
                continue;
            };
            let at = e.position.map(to_points);
            if e.pressed {
                self.button_press(i, at, mods, out);
            } else {
                let cause = e.cancelled().then_some(e.cause);
                cancelled |= self.button_release(i, cause, at, mods, out);
            }
        }
        // A button egui holds that `Input` does not (egui was disabled when it came up, `Input`
        // was replaced): released as a cancel.
        for (i, (b, _)) in BUTTONS.iter().enumerate() {
            if self.down[i] && !input.mouse_pressed(*b) {
                self.detour(out);
                cancelled = true;
                self.cancels[i] = Some(MouseButtonCause::FocusLost);
                self.pointer_button(i, false, pos, mods, out);
            }
        }
        match pos {
            Some(p) if self.last_pos != Some(p) => {
                out.push(egui::Event::PointerMoved(p));
                self.last_pos = Some(p);
                self.known_pos = Some(p);
            }
            None if self.last_pos.is_some() && self.pointer_touch.is_none() => {
                out.push(egui::Event::PointerGone);
                self.last_pos = None;
            }
            _ => {}
        }
        let delta = input.mouse_delta();
        if delta != Vec2::ZERO {
            out.push(egui::Event::MouseMoved(egui::vec2(delta.x / ppp, delta.y / ppp)));
        }

        // Wheel (Input reports lines).
        let wheel = input.wheel_delta();
        if wheel != Vec2::ZERO {
            out.push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                source: egui::MouseWheelSource::Unknown,
                delta: egui::vec2(wheel.x, wheel.y),
                phase: egui::TouchPhase::Move,
                modifiers: mods,
            });
        }

        // The input method (desktops: `Input::ime_events`), before the keys: a commit and the
        // Enter that follows it in one frame must enter the text first.
        self.ime(input.ime_events(), out);

        // Keys (+ clipboard shortcuts): the physical keys egui knows, then any other key that
        // produced an event this frame (its logical key may still be one egui knows).
        let mut extra: Vec<KeyCode> = Vec::new();
        for e in input.key_events() {
            if !KEYS.contains(&e.physical) && !extra.contains(&e.physical) {
                extra.push(e.physical);
            }
        }
        for code in KEYS.iter().copied().chain(extra) {
            let (down, up) = (input.just_pressed(code), input.just_released(code));
            if !down && !up {
                continue;
            }
            let physical_key = egui_key(code);
            let held = self.held.iter().position(|(k, _)| *k == code);
            let key = if down {
                let key = press_key(input, code);
                if let Some(i) = held {
                    self.held.remove(i);
                }
                if let Some(key) = key
                    && !up
                {
                    self.held.push((code, key));
                }
                key
            } else {
                held.map(|i| self.held.remove(i).1).or_else(|| press_key(input, code))
            };
            let Some(key) = key else { continue };
            // (Ctrl+Alt is no clipboard shortcut: it is AltGr, and AltGr+C, +X and +V type "&", "#" and "@" on a Hungarian layout.)
            let press = Held::at(input, code, true);
            if down && press.mods.command && !press.altgr {
                match key {
                    egui::Key::C => {
                        out.push(egui::Event::Copy);
                        continue;
                    }
                    egui::Key::X => {
                        out.push(egui::Event::Cut);
                        continue;
                    }
                    egui::Key::V => {
                        if !clipboard.is_empty() {
                            out.push(egui::Event::Paste(clipboard.to_owned()));
                        }
                        continue;
                    }
                    _ => {}
                }
            }
            for pressed in [true, false] {
                if (pressed && down) || (!pressed && up) {
                    let held = if pressed { press } else { Held::at(input, code, false) };
                    out.push(egui::Event::Key {
                        key,
                        physical_key,
                        pressed,
                        repeat: false,
                        modifiers: held.for_keys(),
                    });
                }
            }
        }

        self.key_repeats(input, time, now.for_keys(), out);

        let text = typed_text(input);
        if !text.is_empty() {
            out.push(egui::Event::Text(text));
        }

        // Touches (the first finger also drives the pointer, like egui-winit).
        let device_id = egui::TouchDeviceId(0);
        for &id in input.just_started_touches() {
            if let Some(t) = input.touch(id) {
                let p = to_points(t.position);
                out.push(egui::Event::Touch {
                    device_id,
                    id: egui::TouchId(id),
                    phase: egui::TouchPhase::Start,
                    pos: p,
                    force: None,
                });
                if self.pointer_touch.is_none() && input.mouse_position().is_none() {
                    self.pointer_touch = Some(id);
                    out.push(egui::Event::PointerMoved(p));
                    out.push(egui::Event::PointerButton {
                        pos: p,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: mods,
                    });
                    self.last_pos = Some(p);
                    self.known_pos = Some(p);
                }
            }
        }
        for t in input.touches() {
            if t.delta != Vec2::ZERO && !input.just_started_touches().contains(&t.id) {
                let p = to_points(t.position);
                out.push(egui::Event::Touch {
                    device_id,
                    id: egui::TouchId(t.id),
                    phase: egui::TouchPhase::Move,
                    pos: p,
                    force: None,
                });
                if self.pointer_touch == Some(t.id) {
                    out.push(egui::Event::PointerMoved(p));
                    self.last_pos = Some(p);
                    self.known_pos = Some(p);
                }
            }
        }
        for t in input.just_ended_touches() {
            let p = to_points(t.position);
            // A touch the system cancelled is no tap: the pointer's release is a cancel.
            let cancel = input.just_cancelled_touches().iter().any(|c| c.id == t.id);
            out.push(egui::Event::Touch {
                device_id,
                id: egui::TouchId(t.id),
                phase: if cancel {
                    egui::TouchPhase::Cancel
                } else {
                    egui::TouchPhase::End
                },
                pos: p,
                force: None,
            });
            if self.pointer_touch == Some(t.id) {
                self.pointer_touch = None;
                if cancel {
                    self.detour(out);
                    cancelled = true;
                    self.cancels[0] = Some(MouseButtonCause::FocusLost);
                }
                out.push(egui::Event::PointerButton {
                    pos: p,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: mods,
                });
                out.push(egui::Event::PointerGone);
                self.last_pos = None;
                self.known_pos = Some(p);
            }
        }
        cancelled
    }
}

impl InputTranslator {
    /// The buttons whose release the last [`Self::translate`] sent as a cancel, and why
    /// for the host to publish before running widgets.
    pub fn cancelled_buttons(&self) -> PointerCancels {
        PointerCancels(self.cancels)
    }

    /// Sets [`Self::order`], the order this frame's button events go to egui: `Input`'s order,
    /// except that a **cancel goes as early as it can**, so it does not land inside another
    /// button's click. egui follows one press at a time and any release ends the click in
    /// progress, so a cancel between another button's press and release would swallow that
    /// click. A cancel therefore moves before the presses and clicks of other buttons in its
    /// frame, but stays after its own button's earlier events, after other cancels, and after
    /// the release that closes a click begun in an earlier frame (that click is complete when
    /// the cancel comes: egui's one shared press is over by then, so it judges the cancelled
    /// release alone, and may count it as a click, which the detour cannot prevent).
    fn button_order(&mut self, events: &[MouseButtonEvent]) {
        self.order.clear();
        self.order.extend(0..events.len());
        if !events.iter().any(MouseButtonEvent::cancelled) {
            return;
        }
        // The first event of a button egui holds is its release: it closes an earlier click.
        let down = self.down;
        let closes_a_click = |j: usize| {
            let e = &events[j];
            !e.pressed
                && BUTTONS
                    .iter()
                    .position(|(b, _)| *b == e.button)
                    .is_some_and(|i| down[i])
                && events[..j].iter().all(|o| o.button != e.button)
        };
        let order = &mut self.order;
        for (k, e) in events.iter().enumerate() {
            if !e.cancelled() {
                continue;
            }
            let from = order.iter().position(|&o| o == k).unwrap_or(k);
            let mut to = from;
            while to > 0 {
                let before = order[to - 1];
                let o = &events[before];
                if o.button == e.button || o.cancelled() || closes_a_click(before) {
                    break;
                }
                to -= 1;
            }
            order[to..=from].rotate_right(1);
        }
    }

    /// A button press at `at` (see [`Self::pointer_button`]). With no pointer position known
    /// yet (`at` is `None`, and egui has never seen one) the press is dropped, and its release
    /// with it: nothing can tell what was pressed, and (0, 0) is not it.
    fn button_press(
        &mut self,
        i: usize,
        at: Option<egui::Pos2>,
        modifiers: egui::Modifiers,
        out: &mut Vec<egui::Event>,
    ) {
        if at.is_none() && self.known_pos.is_none() {
            self.ignored[i] = true;
            return;
        }
        self.ignored[i] = false;
        self.pointer_button(i, true, at, modifiers, out);
    }

    /// A button release at `at`; `cause`: why it was cancelled (no click, no drop). A release
    /// outside the window (`at` is `None`) is no click on a widget at the window's edge either: egui
    /// only sees the pointer where it last was, which may still be over such a widget. Both detour
    /// egui's pointer off-screen first. Returns whether egui's drag-and-drop payload must go:
    /// a cancel, or a release outside the window (nothing is dropped there).
    fn button_release(
        &mut self,
        i: usize,
        cause: Option<MouseButtonCause>,
        at: Option<egui::Pos2>,
        modifiers: egui::Modifiers,
        out: &mut Vec<egui::Event>,
    ) -> bool {
        if std::mem::take(&mut self.ignored[i]) || (at.is_none() && self.known_pos.is_none()) {
            return false;
        }
        let drops_nothing = cause.is_some() || at.is_none();
        if drops_nothing {
            self.detour(out);
        }
        self.cancels[i] = self.cancels[i].or(cause);
        self.pointer_button(i, false, at, modifiers, out);
        drops_nothing
    }

    /// A button event at `at` (points; `None`: the cursor is outside the window). Inside, egui's
    /// pointer moves there first. Outside, the event goes to the last position egui saw and the
    /// pointer is gone again right after, so it re-enters no hover.
    fn pointer_button(
        &mut self,
        i: usize,
        pressed: bool,
        at: Option<egui::Pos2>,
        modifiers: egui::Modifiers,
        out: &mut Vec<egui::Event>,
    ) {
        let button = BUTTONS[i].1;
        match at {
            Some(pos) => {
                if self.last_pos != Some(pos) {
                    out.push(egui::Event::PointerMoved(pos));
                }
                out.push(egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers,
                });
                self.last_pos = Some(pos);
                self.known_pos = Some(pos);
            }
            None => {
                out.push(egui::Event::PointerButton {
                    pos: self.known_pos.unwrap_or(egui::Pos2::ZERO), // callers drop it before
                    button,
                    pressed,
                    modifiers,
                });
                out.push(egui::Event::PointerGone);
                self.last_pos = None;
            }
        }
        self.down[i] = pressed;
    }

    /// Before a cancelled release: egui's pointer moves far off-screen (not remembered as a
    /// known position), so egui's press has moved beyond the click distance and the release
    /// that follows is no click.
    fn detour(&mut self, out: &mut Vec<egui::Event>) {
        if self.last_pos != Some(CANCEL_DETOUR) {
            out.push(egui::Event::PointerMoved(CANCEL_DETOUR));
            self.last_pos = Some(CANCEL_DETOUR);
        }
    }

    /// Synthesized repeat presses for held [`REPEAT_KEYS`].
    fn key_repeats(&mut self, input: &Input, time: f64, mods: egui::Modifiers, out: &mut Vec<egui::Event>) {
        self.repeats
            .retain(|(k, _)| input.pressed(*k) && !input.just_pressed(*k));
        for &code in REPEAT_KEYS {
            if !input.pressed(code) {
                continue;
            }
            let physical_key = egui_key(code);
            let held = self.held.iter().find(|(k, _)| *k == code).map(|h| h.1);
            let Some(key) = held.or(physical_key) else { continue };
            let Some(i) = self.repeats.iter().position(|(k, _)| *k == code) else {
                // Newly held (or held before the UI started): repeat after the delay.
                self.repeats.push((code, time + REPEAT_DELAY));
                continue;
            };
            let next = &mut self.repeats[i].1;
            let mut n = 0;
            while time >= *next && n < MAX_REPEATS_PER_FRAME {
                out.push(egui::Event::Key {
                    key,
                    physical_key,
                    pressed: true,
                    repeat: true,
                    modifiers: mods,
                });
                *next += REPEAT_INTERVAL;
                n += 1;
            }
            if time >= *next {
                // Too far behind (long frame): skip the backlog instead of bursting.
                *next = time + REPEAT_INTERVAL;
            }
        }
    }
}

#[cfg(test)]
mod tests;
