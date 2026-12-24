//! [`accept`].

use space3d_core::Transform;
use space3d_core::hecs::World;
use space3d_scene::{
    ComponentRegistry, ComponentValue, Scene, SceneEntity, SceneError, StableId, TRANSFORM, save_entities,
};

/// The least a rotation's four numbers may measure to still say a direction.
const LEAST_ROTATION: f32 = 1e-4;

/// `value` as component `name` holds it once a scene file with it was loaded and saved: what the
/// engine really takes. An error, for a person to read, when the registry cannot read the value, or
/// takes something else for it: a name it does not know, a field the component does not have, a
/// number too large for it, a rotation without a direction.
///
/// `Parent` refers to other entities and cannot be checked on its own.
pub fn accept(registry: &ComponentRegistry, name: &str, value: &ComponentValue) -> Result<ComponentValue, String> {
    let mut accepted = accept_all(registry, name, std::slice::from_ref(value))?;
    accepted.pop().ok_or_else(|| refused(name))
}

/// [`accept`] for the values of several entities at once. One that is refused refuses them all.
pub fn accept_all(
    registry: &ComponentRegistry,
    name: &str,
    values: &[ComponentValue],
) -> Result<Vec<ComponentValue>, String> {
    if !registry.is_serializable(name) {
        return Err(format!("there is no component `{name}`"));
    }
    let entities = values.iter().enumerate().map(|(i, value)| {
        let mut entity = SceneEntity::new(StableId::from_u128(i as u128));
        entity.components.insert(name.to_owned(), value.clone());
        entity
    });
    let scene = Scene {
        entities: entities.collect(),
    };
    let mut world = World::new();
    let spawned = scene.spawn_into(&mut world, registry).map_err(|err| match err {
        SceneError::Component { name, message } => format!("{name} cannot be that: {message}"),
        err => err.to_string(),
    })?;
    let held = |world: &World| -> Result<Vec<ComponentValue>, String> {
        let saved = save_entities(world, registry, &spawned).map_err(|err| err.to_string())?;
        let values = saved.entities.into_iter().map(|mut e| e.components.remove(name));
        values.collect::<Option<Vec<_>>>().ok_or_else(|| refused(name))
    };
    let taken = held(&world)?;
    for (asked, taken) in values.iter().zip(&taken) {
        if let Some((at, asked)) = lost(asked, taken, name.to_owned()) {
            return Err(format!("{at} cannot be {}", short(asked)));
        }
    }
    if name != TRANSFORM {
        return Ok(taken);
    }
    for &e in &spawned {
        let Ok(mut transform) = world.get::<&mut Transform>(e) else {
            continue;
        };
        let length = transform.rotation.length();
        if !length.is_finite() || length < LEAST_ROTATION {
            return Err(format!("{name}.rotation needs a direction: all zeros have none"));
        }
        if (length - 1.0).abs() > 1e-6 {
            transform.rotation = transform.rotation.normalize();
        }
    }
    held(&world)
}

fn refused(name: &str) -> String {
    format!("{name} cannot be set to that")
}

/// The first part of `asked` that is not in `taken`: where it is, and what it is.
fn lost<'a>(asked: &'a ComponentValue, taken: &ComponentValue, at: String) -> Option<(String, &'a ComponentValue)> {
    let same = match (asked, taken) {
        (ComponentValue::Object(asked), ComponentValue::Object(taken)) => {
            return asked.iter().find_map(|(key, value)| {
                let at = format!("{at}.{key}");
                match taken.get(key) {
                    Some(taken) => lost(value, taken, at),
                    // Left out when it is written, as components may do with what is empty.
                    None if is_blank(value) => None,
                    None => Some((at, value)),
                }
            });
        }
        (ComponentValue::Array(asked), ComponentValue::Array(taken)) if asked.len() == taken.len() => {
            let mut pairs = asked.iter().zip(taken).enumerate();
            return pairs.find_map(|(i, (asked, taken))| lost(asked, taken, format!("{at}.{i}")));
        }
        (ComponentValue::Number(asked), ComponentValue::Number(taken)) => {
            matches!((asked.as_f64(), taken.as_f64()), (Some(a), Some(b)) if same_number(a, b))
        }
        // A component of nothing: `{}` and `null` say the same.
        (asked, ComponentValue::Null) => is_blank(asked) && !asked.is_number(),
        (asked, taken) => asked == taken,
    };
    (!same).then_some((at, asked))
}

/// Equal as far as 32 bits, and turning degrees into radians and back, can keep it.
fn same_number(a: f64, b: f64) -> bool {
    a == b || (a - b).abs() <= 1e-5 * a.abs().max(b.abs()) || a as f32 == b as f32
}

fn is_blank(value: &ComponentValue) -> bool {
    match value {
        ComponentValue::Null | ComponentValue::Bool(false) => true,
        ComponentValue::Bool(true) => false,
        ComponentValue::Number(n) => n.as_f64() == Some(0.0),
        ComponentValue::String(s) => s.is_empty(),
        ComponentValue::Array(items) => items.is_empty(),
        ComponentValue::Object(fields) => fields.is_empty(),
    }
}

/// A value in a message: not a whole mesh.
fn short(value: &ComponentValue) -> String {
    const MOST: usize = 60;
    let text = value.to_string();
    if text.chars().count() <= MOST {
        return text;
    }
    let mut cut: String = text.chars().take(MOST).collect();
    cut.push('…');
    cut
}
