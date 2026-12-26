//! [`differences`].

use crate::Components;
use space3d_scene::ComponentValue;

/// Lists longer than this are named as a whole when they differ: the points of a mesh, say.
const LONG_LIST: usize = 64;

/// The values in which `others` differ from `first`, as JSON pointers with the component's name
/// first (`"/Transform/translation/0"`), of the components that all of them have. Values of a
/// different shape (a cube and a sphere) are named as a whole (`"/MeshSource"`).
pub fn differences(first: &Components, others: &[Components]) -> Vec<String> {
    let mut found = Vec::new();
    for (name, value) in first {
        let theirs: Option<Vec<&ComponentValue>> = others.iter().map(|one| one.get(name)).collect();
        if let Some(theirs) = theirs {
            compare(value, &theirs, &mut pointer([name.as_str()]), &mut found);
        }
    }
    found
}

/// A JSON pointer (RFC 6901) from its steps.
pub fn pointer<'a>(steps: impl IntoIterator<Item = &'a str>) -> String {
    let mut out = String::new();
    for step in steps {
        push(&mut out, step);
    }
    out
}

fn push(pointer: &mut String, step: &str) {
    pointer.push('/');
    for c in step.chars() {
        match c {
            '~' => pointer.push_str("~0"),
            '/' => pointer.push_str("~1"),
            c => pointer.push(c),
        }
    }
}

fn compare(first: &ComponentValue, others: &[&ComponentValue], at: &mut String, found: &mut Vec<String>) {
    if others.iter().all(|other| *other == first) {
        return;
    }
    let here = at.len();
    match first {
        ComponentValue::Object(fields)
            if others.iter().all(|other| {
                other
                    .as_object()
                    .is_some_and(|o| o.len() == fields.len() && fields.keys().all(|key| o.contains_key(key)))
            }) =>
        {
            for (key, value) in fields {
                let theirs: Vec<&ComponentValue> = others.iter().filter_map(|other| other.get(key)).collect();
                push(at, key);
                compare(value, &theirs, at, found);
                at.truncate(here);
            }
        }
        ComponentValue::Array(items)
            if items.len() <= LONG_LIST
                && others
                    .iter()
                    .all(|other| other.as_array().is_some_and(|o| o.len() == items.len())) =>
        {
            for (i, value) in items.iter().enumerate() {
                let theirs: Vec<&ComponentValue> = others.iter().filter_map(|other| other.get(i)).collect();
                push(at, &i.to_string());
                compare(value, &theirs, at, found);
                at.truncate(here);
            }
        }
        _ => found.push(at.clone()),
    }
}
