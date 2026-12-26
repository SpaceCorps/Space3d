//! The words for undo steps and errors.

use space3d_editor_protocol::PathStep;
use space3d_level::names;
use space3d_scene::{ComponentValue, TRANSFORM};

/// A name of the scene file as a person writes it: `DirectionalLight` is "directional light",
/// `base_color` "base color".
pub(super) fn in_words(name: &str) -> String {
    if name == names::CAMERA {
        return "camera".into();
    }
    let mut words = String::new();
    let mut small = false;
    for c in name.chars() {
        if c == '_' {
            words.push(' ');
            small = false;
            continue;
        }
        if c.is_uppercase() && small {
            words.push(' ');
        }
        small = c.is_lowercase() || c.is_numeric();
        words.extend(c.to_lowercase());
    }
    words
}

/// The undo step of setting the value at `path` of a component: "Set base color of crate 3".
pub(super) fn label_of_set(component: &str, path: &[PathStep], value: Option<&ComponentValue>, of: &str) -> String {
    let named = |step: &PathStep| match step {
        PathStep::Name(name) => Some(name.clone()),
        PathStep::Place(_) => None,
    };
    match component {
        "Name" => {
            return match value.and_then(ComponentValue::as_str) {
                Some(name) => format!("Rename to {}", crate::components::shortened(name)),
                None => format!("Take the name from {of}"),
            };
        }
        names::VISIBILITY => {
            let hidden = value.and_then(ComponentValue::as_str) == Some("Hidden");
            return format!("{} {of}", if hidden { "Hide" } else { "Show" });
        }
        TRANSFORM => {
            let verb = match path.first().and_then(named).as_deref() {
                Some("translation") => "Move",
                Some("rotation") => "Rotate",
                Some("scale") => "Scale",
                _ => "Place",
            };
            return format!("{verb} {of}");
        }
        _ => {}
    }
    let what = path.iter().rev().find_map(named);
    let what = in_words(what.as_deref().unwrap_or(component));
    format!("Set {} of {of}", crate::components::shortened(&what))
}
