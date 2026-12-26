//! Apply events from the runner, replays and tests to the current input frame.

use super::*;

impl Input {
    /// Key down.
    pub fn inject_key_down(&mut self, key: KeyCode) {
        self.keys.press(key);
    }
    /// Key up.
    pub fn inject_key_up(&mut self, key: KeyCode) {
        self.keys.release(key);
    }
    /// Down + up within one frame (both edges visible that frame).
    pub fn inject_key_tap(&mut self, key: KeyCode) {
        self.keys.press(key);
        self.keys.release(key);
    }
    /// A keyboard event with its logical key (what the runner feeds): presses/releases the
    /// physical key, appends the text of presses to [`Self::text`], records the event in
    /// [`Self::key_events`] and learns the key's label (see [`crate::layout`]; not while the
    /// labels are pinned: [`KeyboardLayout::set_pinned`]).
    ///
    /// A press that is no repeat of a key held already is a new press: its release was lost
    /// (a browser on a Mac sends none for a key let go while Cmd is down, so Cmd+Z, Z, Z is
    /// three presses in a row).
    pub fn inject_key_event(&mut self, event: KeyEvent) {
        if event.pressed {
            if !event.repeat {
                self.keys.release(event.physical);
            }
            self.keys.press(event.physical);
            if let Some(text) = &event.text {
                self.text.push_str(text);
            }
            self.learn_label(&event);
        } else {
            self.keys.release(event.physical);
        }
        self.logical_keys.insert(event.physical, event.key().clone());
        if self.key_events.len() >= MAX_KEY_EVENTS {
            self.key_events.remove(0);
        }
        self.key_events.push(event);
    }
    /// Key down on a layout where it types `logical` ([`KeyEvent::press`]).
    pub fn inject_key_down_logical(&mut self, key: KeyCode, logical: LogicalKey) {
        self.inject_key_event(KeyEvent::press(key, logical));
    }
    /// Key up ([`KeyEvent::release`]).
    pub fn inject_key_up_logical(&mut self, key: KeyCode, logical: LogicalKey) {
        self.inject_key_event(KeyEvent::release(key, logical));
    }
    /// Down + up within one frame, typing `logical`.
    pub fn inject_key_tap_logical(&mut self, key: KeyCode, logical: LogicalKey) {
        self.inject_key_down_logical(key, logical.clone());
        self.inject_key_up_logical(key, logical);
    }

    /// The modifiers the system says are down, for the ones no key event told of: a web page
    /// in a frame never hears of a Ctrl that went down while the page around it had the
    /// keyboard, but the browser sends the modifiers along with every key and pointer event.
    /// A missing modifier is pressed (its left key); once the system no longer names it, it is
    /// released. Keys that went down with an event of their own stay as they are, and no
    /// [`KeyEvent`] is recorded.
    pub fn inject_modifiers(&mut self, held: ModifiersState) {
        use KeyCode as K;
        for (down, left, right) in [
            (held.shift_key(), K::ShiftLeft, K::ShiftRight),
            (held.control_key(), K::ControlLeft, K::ControlRight),
            (held.alt_key(), K::AltLeft, K::AltRight),
            (held.super_key(), K::SuperLeft, K::SuperRight),
        ] {
            if !down {
                if self.told_modifiers.remove(&left) {
                    self.keys.release(left);
                }
            } else if !self.any_pressed([left, right]) {
                self.keys.press(left);
                self.told_modifiers.insert(left);
            }
        }
    }

    /// Release every held key that is no modifier: what a browser on a Mac forgets to tell
    /// when Cmd comes up (see [`Self::inject_key_event`]).
    pub fn release_plain_keys(&mut self) {
        use KeyCode as K;
        let modifiers = [
            K::ShiftLeft,
            K::ShiftRight,
            K::ControlLeft,
            K::ControlRight,
            K::AltLeft,
            K::AltRight,
            K::SuperLeft,
            K::SuperRight,
        ];
        let held: Vec<KeyCode> = self.keys.iter_pressed().filter(|k| !modifiers.contains(k)).collect();
        for key in held {
            self.keys.release(key);
        }
    }

    /// Learn what a pressed key types: the modifier-free key where the platform reports it,
    /// else the logical key when neither Shift nor Alt/AltGr/Option is held; plus the
    /// shifted character when only Shift is held. Caps Lock is undone for letters (the
    /// logical key of the fallback is lowered, the shifted character raised). Nothing is
    /// learned while the labels are pinned ([`KeyboardLayout::set_pinned`]).
    fn learn_label(&mut self, event: &KeyEvent) {
        use crate::layout::{logical_key_label, shifted_case, unshifted_case};
        use KeyCode as K;
        if self.layout.is_pinned() {
            return;
        }
        let shift = self.any_pressed([K::ShiftLeft, K::ShiftRight]);
        let alt = self.any_pressed([K::AltLeft, K::AltRight]);
        let other = self.any_pressed([K::ControlLeft, K::ControlRight, K::SuperLeft, K::SuperRight]);
        let unshifted = match &event.key_without_modifiers {
            Some(key) => logical_key_label(key),
            None if !shift && !alt => logical_key_label(&event.logical_key).map(|s| unshifted_case(&s)),
            None => None,
        };
        let shifted = (shift && !alt && !other)
            .then(|| logical_key_label(&event.logical_key))
            .flatten()
            .map(|s| shifted_case(&s));
        self.layout
            .learn(event.physical, unshifted.as_deref(), shifted.as_deref());
    }
    /// Mouse button down (recorded in [`Self::mouse_button_events`] at the cursor position).
    /// An injected press: the window runner's OS button check never releases it (the OS does
    /// not hold it; see [`MouseButtonCause::OsReconciled`]).
    pub fn inject_mouse_button_down(&mut self, b: MouseButton) {
        if !self.mouse.pressed(b) {
            self.mouse.press(b);
            self.record_mouse_button(b, true, MouseButtonCause::Device);
        }
    }
    /// A mouse button event of the OS window, as the window runner feeds it: like
    /// [`Self::inject_mouse_button_down`] / [`Self::inject_mouse_button_up`], and a press is
    /// remembered as the OS's ([`Self::mouse_press_from_os`]).
    pub(crate) fn os_mouse_button(&mut self, b: MouseButton, pressed: bool) {
        if !pressed {
            self.release_mouse_button(b, MouseButtonCause::Device);
        } else if !self.mouse.pressed(b) {
            self.inject_mouse_button_down(b);
            self.os_pressed.insert(b);
        }
    }
    /// Mouse button up (recorded in [`Self::mouse_button_events`] at the cursor position).
    pub fn inject_mouse_button_up(&mut self, b: MouseButton) {
        self.release_mouse_button(b, MouseButtonCause::Device);
    }
    /// Mouse button up for `cause`: [`MouseButtonCause::Device`] is
    /// [`Self::inject_mouse_button_up`]; the others release it as a cancel (no click, no drop in
    /// the UI), for a release that no device event reported — what the window runner does on a
    /// focus loss ([`Self::release_all`]) and when the OS shows the button up with no release
    /// event. Nothing happens while `b` is up.
    pub fn release_mouse_button(&mut self, b: MouseButton, cause: MouseButtonCause) {
        if self.mouse.pressed(b) {
            self.mouse.release(b);
            self.os_pressed.remove(&b);
            self.record_mouse_button(b, false, cause);
        }
    }
    fn record_mouse_button(&mut self, button: MouseButton, pressed: bool, cause: MouseButtonCause) {
        if self.mouse_button_events.len() >= MAX_MOUSE_BUTTON_EVENTS {
            self.mouse_button_events.remove(0);
        }
        self.mouse_button_events.push(MouseButtonEvent {
            button,
            pressed,
            position: self.mouse_position,
            cause,
        });
    }
    /// Cursor moved to `position` (physical pixels); accumulates the delta.
    pub fn inject_mouse_move(&mut self, position: Vec2) {
        if let Some(prev) = self.mouse_position {
            self.mouse_delta += position - prev;
        }
        self.mouse_position = Some(position);
    }
    /// Raw mouse motion (e.g. with a grabbed cursor); accumulates the delta.
    pub fn inject_mouse_motion(&mut self, delta: Vec2) {
        self.mouse_delta += delta;
    }
    /// Set the cursor position without producing a delta (used when raw motion is available).
    pub fn set_mouse_position(&mut self, position: Option<Vec2>) {
        self.mouse_position = position;
    }
    /// Cursor left the window.
    pub fn inject_mouse_left(&mut self) {
        self.mouse_position = None;
    }
    /// Scroll in lines.
    pub fn inject_wheel(&mut self, delta: Vec2) {
        self.wheel += delta;
    }
    /// Touch event (multi-touch: one call per finger).
    pub fn inject_touch(&mut self, id: u64, phase: TouchPhase, position: Vec2) {
        match phase {
            TouchPhase::Started => {
                self.touches.retain(|t| t.id != id);
                self.touches.push(Touch {
                    id,
                    position,
                    start: position,
                    delta: Vec2::ZERO,
                });
                self.started_touches.push(id);
            }
            TouchPhase::Moved => {
                if let Some(t) = self.touches.iter_mut().find(|t| t.id == id) {
                    t.delta += position - t.position;
                    t.position = position;
                }
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                if let Some(i) = self.touches.iter().position(|t| t.id == id) {
                    let mut t = self.touches.remove(i);
                    t.delta += position - t.position;
                    t.position = position;
                    if phase == TouchPhase::Cancelled {
                        self.cancelled_touches.push(t);
                    }
                    self.ended_touches.push(t);
                }
            }
        }
    }
    /// A two-finger gesture begins with `center` between the fingers.
    pub fn inject_gesture_start(&mut self, center: Vec2) {
        self.gesture_over = false;
        self.gesture = Some(TouchGesture {
            start: center,
            center,
            zoom: 1.0,
            rotate: 0.0,
            pan: Vec2::ZERO,
            just_started: true,
        });
    }
    /// The fingers of a gesture moved: `zoom` multiplies this frame's, `rotate` and `pan` add
    /// to it. Without a gesture going on, one begins at `center`.
    pub fn inject_gesture(&mut self, zoom: f32, rotate: f32, pan: Vec2, center: Vec2) {
        if self.gesture.is_none() || self.gesture_over {
            self.inject_gesture_start(center - pan);
        }
        if let Some(g) = &mut self.gesture {
            g.zoom *= zoom;
            g.rotate += rotate;
            g.pan += pan;
            g.center = center;
        }
    }
    /// The gesture's fingers lifted: it is gone after this frame.
    pub fn inject_gesture_end(&mut self) {
        self.gesture_over = self.gesture.is_some();
    }
    /// Typed text (IME/committed characters).
    pub fn inject_text(&mut self, text: &str) {
        self.text.push_str(text);
    }
    /// An event of the OS input method (the window runner feeds it; a test or a replay may
    /// too): see [`Self::ime_events`].
    pub fn inject_ime(&mut self, event: ImeEvent) {
        self.ime_events.push(event);
    }
    /// Connect a gamepad (no name).
    pub fn inject_gamepad_connected(&mut self, id: u32) {
        self.gamepad_entry(id);
    }
    /// Connect a gamepad the OS calls `name`; a pad already there takes the name.
    pub fn inject_gamepad_connected_named(&mut self, id: u32, name: &str) {
        self.gamepad_entry(id).name = name.to_string();
    }
    /// Disconnect a gamepad: it is gone with everything it held (no release edges; see
    /// [`Self::gamepad_changes`]).
    pub fn inject_gamepad_disconnected(&mut self, id: u32) {
        if self.gamepads.remove(&id).is_some() {
            self.gamepad_changes.push(GamepadChange::Disconnected(id));
        }
    }
    /// Gamepad button (connects the pad if needed).
    pub fn inject_gamepad_button(&mut self, id: u32, button: GamepadButton, pressed: bool) {
        let pad = self.gamepad_entry(id);
        if pressed {
            pad.buttons.press(button);
        } else {
            pad.buttons.release(button);
        }
    }
    /// Gamepad axis (connects the pad if needed). Sticks: right and **up** are positive.
    pub fn inject_gamepad_axis(&mut self, id: u32, axis: GamepadAxis, value: f32) {
        self.gamepad_entry(id).axes[axis.index()] = value.clamp(-1.0, 1.0);
    }
    fn gamepad_entry(&mut self, id: u32) -> &mut Gamepad {
        if !self.gamepads.contains_key(&id) {
            self.gamepad_changes.push(GamepadChange::Connected(id));
        }
        self.gamepads.entry(id).or_default()
    }
    /// Window resized (physical pixels).
    pub fn set_window_size(&mut self, size: Vec2) {
        self.window_size = size;
    }
    /// Release every held key/button (window focus lost, app suspended). The mouse buttons'
    /// releases are cancels ([`MouseButtonCause::FocusLost`] in [`Self::mouse_button_events`]).
    pub fn release_all(&mut self) {
        self.keys.release_all();
        self.told_modifiers.clear();
        let mut held: Vec<MouseButton> = self.mouse.iter_pressed().collect();
        held.sort_by_key(|b| b.order());
        for b in held {
            self.release_mouse_button(b, MouseButtonCause::FocusLost);
        }
        // A pad's axes too: an unfocused window gets no pad input (Windows), so a stick held
        // over would otherwise stay where it was.
        for pad in self.gamepads.values_mut() {
            pad.buttons.release_all();
            pad.axes = [0.0; 6];
        }
    }

    /// Forget every active touch as cancelled (the app went to the background: the ends of
    /// the touches that were down may never come). They are this frame's ended touches.
    pub fn clear_touches(&mut self) {
        self.ended_touches.append(&mut self.touches);
    }

    /// Clear per-frame edges and deltas (runs in `Stage::Last`).
    pub fn end_frame(&mut self) {
        self.keys.end_frame();
        self.mouse.end_frame();
        self.mouse_delta = Vec2::ZERO;
        self.wheel = Vec2::ZERO;
        self.started_touches.clear();
        self.ended_touches.clear();
        self.cancelled_touches.clear();
        if std::mem::take(&mut self.gesture_over) {
            self.gesture = None;
        }
        if let Some(g) = &mut self.gesture {
            g.zoom = 1.0;
            g.rotate = 0.0;
            g.pan = Vec2::ZERO;
            g.just_started = false;
        }
        self.text.clear();
        self.ime_events.clear();
        self.key_events.clear();
        self.mouse_button_events.clear();
        for t in &mut self.touches {
            t.delta = Vec2::ZERO;
        }
        for pad in self.gamepads.values_mut() {
            pad.buttons.end_frame();
        }
        self.gamepad_changes.clear();
    }
}
