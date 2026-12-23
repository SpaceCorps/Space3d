//! The keys of a framed editor ([`read_keys`]): the same ones that the page around it has, so that it
//! does not matter which of the two has the keyboard.

use crate::sim::SimControl;
use egui::{Event, Key};
use space3d_core::SystemCtx;
use space3d_editor_protocol::Command;

/// What a key asks for.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Pressed {
    /// What the page can ask for too.
    Command(Command),
    /// Hide what is selected and all that is under it, or show it.
    Hide,
    /// Something of the page's own.
    Shortcut(&'static str),
}

/// What the person does at the moment.
#[derive(Clone, Copy)]
struct Now {
    /// The game runs: the keyboard is its.
    running: bool,
    /// It runs or is paused.
    playing: bool,
    /// Into a text field.
    typing: bool,
    /// The pointer is not over a panel with such keys of its own.
    ours: bool,
}

/// Take the keys that mean something to the editor or to the page out of this frame's input, in the
/// order they were pressed. (F, W, E, R and X belong to the camera and the gizmo.)
pub(crate) fn read_keys(ctx: &egui::Context, sys: &SystemCtx, playing: bool, ours: bool) -> Vec<Pressed> {
    let now = Now {
        running: sys.resources.get::<SimControl>().is_some_and(|sim| !sim.is_paused()),
        playing,
        typing: ctx.egui_wants_keyboard_input(),
        ours,
    };
    let mut pressed = Vec::new();
    ctx.input_mut(|input| {
        input.events.retain(|event| match meaning(event, now) {
            Some(meant) => {
                pressed.push(meant);
                false
            }
            None => true,
        });
    });
    pressed
}

fn meaning(event: &Event, now: Now) -> Option<Pressed> {
    let (key, physical, repeat, held) = match event {
        // Where it is on the keyboard differs from country to country: what it types says it.
        Event::Text(text) => {
            let asks = text.contains('?') && !now.running && !now.typing;
            return asks.then_some(Pressed::Shortcut("?"));
        }
        Event::Key {
            key,
            physical_key,
            pressed: true,
            repeat,
            modifiers,
        } => (*key, physical_key.unwrap_or(*key), *repeat, *modifiers),
        _ => return None,
    };
    // (Alt with Ctrl is how some keyboards type.)
    if held.alt {
        return None;
    }
    if held.command {
        return with_command(key, physical, repeat, held.shift, now);
    }
    if now.running || now.typing || !now.ours || repeat {
        return None;
    }
    let command = match (key, held.shift) {
        (Key::Space, true) => now.playing.then_some(Command::Stop)?,
        (Key::Space, false) => Command::Play,
        (Key::Period, false) => now.playing.then_some(Command::Step)?,
        (Key::Escape, false) => Command::Select { ids: Vec::new() },
        (Key::Delete | Key::Backspace, false) if !now.playing => Command::Delete,
        (Key::H, false) if !now.playing => return Some(Pressed::Hide),
        // The page has the names.
        (Key::F2, false) if !now.playing => return Some(Pressed::Shortcut("F2")),
        _ => return None,
    };
    Some(Pressed::Command(command))
}

/// A key with Ctrl, or Cmd on a Mac.
fn with_command(key: Key, physical: Key, repeat: bool, shift: bool, now: Now) -> Option<Pressed> {
    // The digits are where they are, whatever they type without Shift (as in France).
    let digit = |key: Key| match key {
        Key::Num1 => Some("1"),
        Key::Num2 => Some("2"),
        Key::Num3 => Some("3"),
        Key::Num4 => Some("4"),
        _ => None,
    };
    let theirs = match key {
        Key::K => Some("k"),
        Key::B => Some("b"),
        _ => digit(physical).or(digit(key)),
    };
    if let Some(theirs) = theirs {
        return (!shift && !repeat).then_some(Pressed::Shortcut(theirs));
    }
    if key == Key::S {
        return (!shift && !repeat).then_some(Pressed::Command(Command::Save));
    }
    // The rest is the game's while it runs, and a text field's while one is typed into.
    if now.running || now.typing || !now.ours {
        return None;
    }
    let command = match (key, shift) {
        (Key::Z, true) | (Key::Y, false) => Command::Redo,
        (Key::Z, false) => Command::Undo,
        (Key::D, false) if !repeat => Command::Duplicate,
        _ => return None,
    };
    Some(Pressed::Command(command))
}
