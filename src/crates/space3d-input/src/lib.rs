//! Game input without the window runner or GPU renderer.
//!
//! Add [`InputPlugin`] once to a headless app. Windowed games get it from
//! `space3d_platform::WindowPlugin`. Both populate the same [`Input`] resource.
//!
//! The runner feeds window events into [`Input`] between frames; systems read it during
//! the frame; `Stage::Last` clears the per-frame edges (`just_pressed`, deltas, text).
//! Tests and replays drive the same resource directly with the `inject_*` methods:
//!
//! ```
//! use space3d_core::prelude::*;
//! use space3d_input::*;
//! let mut app = App::new();
//! app.add_plugin(InputPlugin);
//! app.resources.expect_mut::<ActionMap>().bind("jump", Binding::Key(KeyCode::Space));
//! app.resources.expect_mut::<Input>().inject_key_down(KeyCode::Space);
//! app.step_ticks(1);
//! assert!(app.resources.expect::<ActionState>().just_pressed("jump"));
//! app.step_ticks(1); // key still held, edge gone
//! assert!(app.resources.expect::<ActionState>().pressed("jump"));
//! assert!(!app.resources.expect::<ActionState>().just_pressed("jump"));
//! ```

#![warn(missing_docs)]

mod ime;
mod input;
pub mod layout;
pub mod touch_pointer;

pub use ime::ImeEvent;
pub use input::{
    ActionMap, ActionState, ActionValue, Binding, ButtonState, Gamepad, GamepadAxis, GamepadButton, GamepadChange,
    Input, InputPlugin, KeyCode, KeyEvent, ModifiersState, MouseButton, MouseButtonCause, MouseButtonEvent, Touch,
    TouchGesture, TouchPhase,
};
pub use layout::{
    KeyLabel, KeyLabelSource, KeyLocation, KeyboardLayout, LogicalKey, NamedKey, english_key_name,
    is_writing_system_key, us_qwerty_label, writing_system_keys,
};
