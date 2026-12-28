//! Gamepads: how the pads of the OS reach [`Input`].
//!
//! What a game reads is in [`Input`]: [`Input::gamepad`], [`Input::gamepad_ids`],
//! [`Input::gamepad_changes`] (plugged in / unplugged this frame) and the `any_gamepad_*`
//! helpers; [`crate::Binding::GamepadButton`] and [`crate::Binding::GamepadAxis`] bind actions.
//! Buttons are named by their place ([`GamepadButton`]); a stick's axes are -1..1 with **right
//! and up positive**; a trigger is an axis 0..1 and a button
//! ([`GamepadButton::LeftTrigger`]).
//!
//! Where the pads come from:
//!
//! * **Windows, macOS, Linux**: the `gilrs` crate, polled by the window runner before every
//!   frame (Windows.Gaming.Input, IOKit, evdev). Xbox, PlayStation and most other pads come
//!   with the standard layout (gilrs's SDL mapping table). Only the **focused** window obeys
//!   a pad: on a focus loss every held pad button is released and the axes go to rest
//!   ([`Input::release_all`]), and while the window has no focus (or the run is a background
//!   one) only a pad's coming and going is taken ([`Pads::apply_unfocused`]). Windows itself
//!   gives pad input to the focused window only; evdev and IOKit give it to every process, so
//!   the runner holds it back. gilrs is not started at all in a background run
//!   (`background_mode`) or with `SPACE3D_GAMEPAD=off` ([`ENV_GAMEPAD`]): its Windows
//!   backend is a thread that asks the OS for the pads every 8 ms. Linux needs `libudev` (and
//!   `pkg-config` to build).
//! * **Android**: winit 0.30 has no gamepad events. A pad's buttons arrive as key events of no
//!   place and are mapped here ([`AndroidPads::key`]): A B X Y, L1 R1, L3 R3, Start, Select,
//!   Mode; L2 R2 where the pad sends them as keys too (PlayStation pads are said to, Xbox
//!   pads send them as axes only); the d-pad only of a pad that sends it as arrow keys (Xbox
//!   and PlayStation pads send a hat axis, so theirs does nothing). A device is a pad from
//!   its first **button**. winit reports every motion event as a touch, so a stick arrives as
//!   a "finger" that never went down, at the place (`AXIS_X`, `AXIS_Y`):
//!   [`AndroidPads::touch`] takes those of a known pad as the **left stick** and keeps every
//!   such move away from the fingers. The right stick, analog triggers and a hat d-pad are
//!   lost until winit is patched. winit has no event for a pad that went away either: the
//!   runner asks Android for its gamepads once a second ([`AndroidPads::os_pads`]), which
//!   also gives the pad its name while it is the only one. Read from winit's source; not yet
//!   run on a device.
//! * **iOS, the web**: nothing yet (`GCController`, `navigator.getGamepads`).
//!
//! Every backend goes through [`Pads`], which owns the filtering: a radial dead zone on each
//! stick ([`dead_zone`], [`STICK_DEAD_ZONE`]) and the trigger's button with hysteresis
//! ([`trigger_down`]). [`Pads::apply`] is plain code over [`PadEvent`]s, tested on any host.

#[cfg(doc)]
use crate::input::{GamepadButton, Input};
pub use space3d_gamepad::*;

/// Env var: `off` (or `0`, `false`, `no`) leaves the desktop backend (gilrs and its thread)
/// unstarted: no pads.
pub const ENV_GAMEPAD: &str = "SPACE3D_GAMEPAD";

/// Whether [`ENV_GAMEPAD`]'s `value` turns the pads off.
pub fn env_turns_off(value: Option<&str>) -> bool {
    value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "off" | "0" | "false" | "no"))
}

// ---- desktop: gilrs ---------------------------------------------------------------------------

#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
pub(crate) use desktop::Backend;

#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
mod desktop {
    use super::{PadEvent, Pads, Stick, Trigger};
    use crate::input::{GamepadButton, Input};
    use gilrs::ev::filter::{Filter, Jitter, axis_dpad_to_button};
    use gilrs::{Axis, Button, EventType, Gilrs, GilrsBuilder};

    /// The gilrs context, made at the first poll. A failure is logged once and leaves no pads.
    #[derive(Default)]
    pub(crate) struct Backend {
        gilrs: Option<Gilrs>,
        tried: bool,
        pads: Pads,
    }

    impl Backend {
        /// Everything the pads did since the last call, into `input`. `active`: the window
        /// has the focus and the run is not a background one; otherwise only a pad's coming
        /// and going is taken (evdev and IOKit give a pad's input to every process, focused
        /// or not). gilrs is started at the first poll outside a background run.
        pub(crate) fn poll(&mut self, input: &mut Input, active: bool) {
            if !self.tried && !crate::background::background_mode() {
                self.tried = true;
                if super::env_turns_off(std::env::var(super::ENV_GAMEPAD).ok().as_deref()) {
                    tracing::info!(target: "gamepad", "{}: gamepads are off", super::ENV_GAMEPAD);
                    return;
                }
                // gilrs's own per-axis dead zone is left out: `Pads` takes a radial one.
                match GilrsBuilder::new().with_default_filters(false).build() {
                    Ok(gilrs) => {
                        for (id, pad) in gilrs.gamepads() {
                            let id = usize::from(id) as u32;
                            tracing::info!(target: "gamepad", "pad {id} is there: {}", pad.name());
                            self.pads.apply(id, PadEvent::Connected(pad.name().to_string()), input);
                        }
                        self.gilrs = Some(gilrs);
                    }
                    Err(e) => tracing::warn!(target: "gamepad", "no gamepad support: {e}"),
                }
            }
            let Some(gilrs) = &mut self.gilrs else {
                return;
            };
            let jitter = Jitter::new();
            while let Some(ev) = gilrs
                .next_event()
                .filter_ev(&axis_dpad_to_button, gilrs)
                .filter_ev(&jitter, gilrs)
            {
                let id = usize::from(ev.id) as u32;
                let event = match ev.event {
                    EventType::Connected => {
                        let name = gilrs.gamepad(ev.id).name().to_string();
                        tracing::info!(target: "gamepad", "pad {id} connected: {name}");
                        Some(PadEvent::Connected(name))
                    }
                    EventType::Disconnected => {
                        tracing::info!(target: "gamepad", "pad {id} disconnected");
                        Some(PadEvent::Disconnected)
                    }
                    other => pad_event(&other),
                };
                match event {
                    Some(event) if active => self.pads.apply(id, event, input),
                    Some(event) => self.pads.apply_unfocused(id, event, input),
                    None => {}
                }
            }
        }
    }

    /// A gilrs event as ours (`None`: nothing we use). The triggers come by their value
    /// (`ButtonChanged`), every other button by its press and release; gilrs's sticks already
    /// have up positive.
    fn pad_event(event: &EventType) -> Option<PadEvent> {
        match *event {
            EventType::ButtonChanged(b, v, _) => trigger(b, v),
            EventType::ButtonPressed(b, _) => button(b).map(|b| PadEvent::Button(b, true)),
            EventType::ButtonReleased(b, _) => button(b).map(|b| PadEvent::Button(b, false)),
            EventType::AxisChanged(a, v, _) => axis(a, v),
            _ => None,
        }
    }

    /// A button's value: only the triggers' is used.
    fn trigger(b: Button, v: f32) -> Option<PadEvent> {
        match b {
            Button::LeftTrigger2 => Some(PadEvent::Trigger(Trigger::Left, v)),
            Button::RightTrigger2 => Some(PadEvent::Trigger(Trigger::Right, v)),
            _ => None,
        }
    }

    fn axis(a: Axis, v: f32) -> Option<PadEvent> {
        match a {
            Axis::LeftStickX => Some(PadEvent::StickX(Stick::Left, v)),
            Axis::LeftStickY => Some(PadEvent::StickY(Stick::Left, v)),
            Axis::RightStickX => Some(PadEvent::StickX(Stick::Right, v)),
            Axis::RightStickY => Some(PadEvent::StickY(Stick::Right, v)),
            _ => None,
        }
    }

    /// A gilrs button as ours. gilrs calls the shoulder buttons `LeftTrigger`/`RightTrigger`
    /// and the triggers `...Trigger2`; the triggers are not here (they come by value).
    fn button(b: Button) -> Option<GamepadButton> {
        Some(match b {
            Button::South => GamepadButton::South,
            Button::East => GamepadButton::East,
            Button::North => GamepadButton::North,
            Button::West => GamepadButton::West,
            Button::LeftTrigger => GamepadButton::LeftShoulder,
            Button::RightTrigger => GamepadButton::RightShoulder,
            Button::Select => GamepadButton::Select,
            Button::Start => GamepadButton::Start,
            Button::Mode => GamepadButton::Mode,
            Button::LeftThumb => GamepadButton::LeftThumb,
            Button::RightThumb => GamepadButton::RightThumb,
            Button::DPadUp => GamepadButton::DPadUp,
            Button::DPadDown => GamepadButton::DPadDown,
            Button::DPadLeft => GamepadButton::DPadLeft,
            Button::DPadRight => GamepadButton::DPadRight,
            _ => return None,
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Every gilrs value we use becomes the right event of ours; the rest nothing. (An
        /// `EventType` with a button cannot be built here: gilrs's `Code` has no public
        /// constructor.)
        #[test]
        fn gilrs_values_map_to_pad_events() {
            assert_eq!(
                trigger(Button::LeftTrigger2, 0.7),
                Some(PadEvent::Trigger(Trigger::Left, 0.7))
            );
            assert_eq!(
                trigger(Button::RightTrigger2, 0.2),
                Some(PadEvent::Trigger(Trigger::Right, 0.2))
            );
            assert_eq!(trigger(Button::South, 1.0), None, "a plain button comes by its press");
            assert_eq!(trigger(Button::LeftTrigger, 1.0), None, "the shoulder button too");
            assert_eq!(axis(Axis::LeftStickX, -0.5), Some(PadEvent::StickX(Stick::Left, -0.5)));
            assert_eq!(axis(Axis::LeftStickY, 0.25), Some(PadEvent::StickY(Stick::Left, 0.25)));
            assert_eq!(axis(Axis::RightStickX, 1.0), Some(PadEvent::StickX(Stick::Right, 1.0)));
            assert_eq!(axis(Axis::RightStickY, 0.9), Some(PadEvent::StickY(Stick::Right, 0.9)));
            for none in [Axis::LeftZ, Axis::RightZ, Axis::DPadX, Axis::DPadY, Axis::Unknown] {
                assert_eq!(axis(none, 0.9), None, "{none:?}");
            }
            assert_eq!(pad_event(&EventType::Dropped), None);
            assert_eq!(pad_event(&EventType::Connected), None, "the poll names the pad itself");
        }

        #[test]
        fn every_named_button_has_a_place() {
            let ours = [
                (Button::South, GamepadButton::South),
                (Button::East, GamepadButton::East),
                (Button::North, GamepadButton::North),
                (Button::West, GamepadButton::West),
                (Button::LeftTrigger, GamepadButton::LeftShoulder),
                (Button::RightTrigger, GamepadButton::RightShoulder),
                (Button::Select, GamepadButton::Select),
                (Button::Start, GamepadButton::Start),
                (Button::Mode, GamepadButton::Mode),
                (Button::LeftThumb, GamepadButton::LeftThumb),
                (Button::RightThumb, GamepadButton::RightThumb),
                (Button::DPadUp, GamepadButton::DPadUp),
                (Button::DPadDown, GamepadButton::DPadDown),
                (Button::DPadLeft, GamepadButton::DPadLeft),
                (Button::DPadRight, GamepadButton::DPadRight),
            ];
            for (theirs, want) in ours {
                assert_eq!(button(theirs), Some(want), "{theirs:?}");
            }
            for none in [
                Button::LeftTrigger2,
                Button::RightTrigger2,
                Button::C,
                Button::Z,
                Button::Unknown,
            ] {
                assert_eq!(button(none), None, "{none:?}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_env_switch() {
        for off in ["off", "0", "false", "no", " OFF "] {
            assert!(env_turns_off(Some(off)), "{off:?}");
        }
        for on in ["", "1", "on", "yes"] {
            assert!(!env_turns_off(Some(on)), "{on:?}");
        }
        assert!(!env_turns_off(None));
    }
}
