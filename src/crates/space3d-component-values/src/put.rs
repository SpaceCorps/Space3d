//! [`put`].

use space3d_scene::ComponentValue;

/// Replace the part of `value` at `path` with `new`. Every step of the path is the name of a field
/// or a place in a list (`["translation", "0"]`); an empty path is the whole value. The place right
/// after the last one of a list appends to it.
///
/// A field that is not there is added: whether the component has one is for [`crate::accept`] to say.
/// A path that leads nowhere is an error and changes nothing.
pub fn put(value: &mut ComponentValue, path: &[String], new: ComponentValue) -> Result<(), String> {
    let Some((last, way)) = path.split_last() else {
        *value = new;
        return Ok(());
    };
    let mut at = value;
    for step in way {
        at = match at {
            ComponentValue::Object(fields) => fields.get_mut(step),
            ComponentValue::Array(items) => place(step).and_then(|i| items.get_mut(i)),
            _ => None,
        }
        .ok_or_else(|| nowhere(step))?;
    }
    match at {
        ComponentValue::Object(fields) => {
            fields.insert(last.clone(), new);
        }
        ComponentValue::Array(items) => match place(last) {
            Some(i) if i < items.len() => items[i] = new,
            Some(i) if i == items.len() => items.push(new),
            _ => return Err(nowhere(last)),
        },
        _ => return Err(nowhere(last)),
    }
    Ok(())
}

fn place(step: &str) -> Option<usize> {
    step.parse().ok()
}

fn nowhere(step: &str) -> String {
    format!("there is no `{step}` in it")
}
