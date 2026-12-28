//! [`shorten_floats`].

use crate::names;
use space3d_scene::{ComponentValue, Scene, TRANSFORM, serde_json::Number};

/// The engine's components with `f32` numbers. A game's own components may hold `f64`s, so
/// their numbers are left as they are.
const F32_COMPONENTS: [&str; 9] = [
    TRANSFORM,
    names::MATERIAL,
    names::DIRECTIONAL_LIGHT,
    names::POINT_LIGHT,
    names::CAMERA,
    names::MESH_SOURCE,
    names::CAMERA_FRAME,
    names::POST_PROCESS,
    names::DIRECTIONAL_SHADOW,
];

/// Write every `f32` of the engine's components in its shortest form (`0.32`, not
/// `0.3199999928474426`), so a saved level stays readable and its changes stay small. It loads
/// as the same `f32`s.
pub fn shorten_floats(scene: &mut Scene) {
    for entity in &mut scene.entities {
        for (name, value) in &mut entity.components {
            if F32_COMPONENTS.contains(&name.as_str()) {
                shorten(value);
            }
        }
    }
}

fn shorten(value: &mut ComponentValue) {
    match value {
        ComponentValue::Number(number) => {
            if let Some(short) = shorter(number) {
                *number = short;
            }
        }
        ComponentValue::Array(items) => items.iter_mut().for_each(shorten),
        ComponentValue::Object(map) => map.values_mut().for_each(shorten),
        _ => {}
    }
}

/// The shortest decimal of an `f64` that is exactly an `f32`.
fn shorter(number: &Number) -> Option<Number> {
    if !number.is_f64() {
        return None;
    }
    let wide = number.as_f64()?;
    let single = wide as f32;
    if f64::from(single) != wide {
        return None;
    }
    let short: f64 = single.to_string().parse().ok()?;
    // Reading it goes through `f64`: keep the long form where that would round differently.
    (short as f32 == single).then(|| Number::from_f64(short)).flatten()
}
