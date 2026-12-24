//! What the components of a scene lose.
//!
//! Something that does not come back may still have been read: it has its default and is left out, or
//! it is an older spelling. To tell, it is replaced by something that makes no sense. When the
//! component then still is the same, nobody looks at it.

use crate::Unknown;
use space3d_core::hecs::World;
use space3d_scene::serde_json::json;
use space3d_scene::{ComponentRegistry, ComponentValue, Scene, SceneEntity, save_entities};
use std::collections::HashSet;

pub(crate) fn unknown(scene: &Scene, registry: &ComponentRegistry) -> Option<Unknown> {
    let mut world = World::new();
    let spawned = scene.spawn_into(&mut world, registry).ok()?;
    let saved = save_entities(&world, registry, &spawned).ok()?;
    let mut known = HashSet::new();
    for (i, (asked, taken)) in scene.entities.iter().zip(&saved.entities).enumerate() {
        for (name, whole) in &asked.components {
            let mut component = Component {
                scene,
                registry,
                entity: i,
                name,
                whole,
                known: &mut known,
            };
            let found = component.lost(whole, taken.components.get(name), &mut Vec::new());
            if found.is_some() {
                return found;
            }
        }
    }
    None
}

/// A step into a value.
#[derive(Clone, Copy)]
enum Step<'a> {
    Field(&'a str),
    Place(usize),
}

/// A component of one entity of a scene.
struct Component<'a> {
    scene: &'a Scene,
    registry: &'a ComponentRegistry,
    /// The entity's place in the scene.
    entity: usize,
    name: &'a str,
    whole: &'a ComponentValue,
    /// Fields and words that turned out to be known, in all of the scene.
    known: &'a mut HashSet<String>,
}

impl<'a> Component<'a> {
    /// The first thing in `asked`, a part of the component, that is lost in `taken`, the same part
    /// after it was read and written.
    fn lost(
        &mut self,
        asked: &'a ComponentValue,
        taken: Option<&ComponentValue>,
        way: &mut Vec<Step<'a>>,
    ) -> Option<Unknown> {
        match asked {
            ComponentValue::Object(fields) => {
                for (key, value) in fields {
                    let there = taken.and_then(|taken| taken.get(key));
                    way.push(Step::Field(key));
                    let read = there.is_some() || self.is_read(way, None, &nonsense());
                    let found = if read { self.lost(value, there, way) } else { None };
                    way.pop();
                    if !read {
                        return Some(self.unknown(way, key));
                    }
                    if found.is_some() {
                        return found;
                    }
                }
                None
            }
            ComponentValue::Array(items) => {
                let taken = taken
                    .and_then(ComponentValue::as_array)
                    .filter(|taken| taken.len() == items.len());
                // (Of numbers there may be very many.)
                let parts = items.iter().enumerate().filter(|(_, item)| !item.is_number());
                for (i, item) in parts {
                    way.push(Step::Place(i));
                    let found = self.lost(item, taken.map(|taken| &taken[i]), way);
                    way.pop();
                    if found.is_some() {
                        return found;
                    }
                }
                None
            }
            ComponentValue::String(word) => {
                let other = taken
                    .and_then(ComponentValue::as_str)
                    .is_some_and(|taken| taken != word);
                let read = !other || self.is_read(way, Some(word), &[json!("\u{1}")]);
                (!read).then(|| self.unknown(way, word))
            }
            _ => None,
        }
    }

    fn unknown(&self, way: &[Step], what: &str) -> Unknown {
        let mut at = self.name.to_owned();
        for step in way {
            at.push('.');
            match step {
                Step::Field(name) => at.push_str(name),
                Step::Place(i) => at.push_str(&i.to_string()),
            }
        }
        Unknown {
            at,
            what: what.to_owned(),
        }
    }

    /// Whether it makes a difference what is there, by putting each of `others` into its place.
    /// `word`: only for this one.
    fn is_read(&mut self, way: &[Step], word: Option<&str>, others: &[ComponentValue]) -> bool {
        let mut key = self.name.to_owned();
        for step in way {
            key.push('\n');
            match step {
                Step::Field(name) => key.push_str(name),
                // What one of a list has all of them have.
                Step::Place(_) => key.push('*'),
            }
        }
        if let Some(word) = word {
            key.push('\t');
            key.push_str(word);
        }
        if self.known.contains(&key) {
            return true;
        }
        let as_it_is = self.written(self.whole.clone());
        let read = as_it_is.is_none()
            || others.iter().any(|other| {
                let mut changed = self.whole.clone();
                if let Some(place) = part(&mut changed, way) {
                    *place = other.clone();
                }
                self.written(changed) != as_it_is
            });
        if read {
            self.known.insert(key);
        }
        read
    }

    /// The component with this value after it was read and written. `None` when it cannot be read.
    fn written(&self, value: ComponentValue) -> Option<ComponentValue> {
        // (It may refer to the other entities.)
        let mut entities: Vec<SceneEntity> = self.scene.entities.iter().map(|e| SceneEntity::new(e.id)).collect();
        entities[self.entity].components.insert(self.name.to_owned(), value);
        let mut world = World::new();
        let spawned = Scene { entities }.spawn_into(&mut world, self.registry).ok()?;
        let saved = save_entities(&world, self.registry, &spawned[self.entity..=self.entity]).ok()?;
        saved.entities.into_iter().next()?.components.remove(self.name)
    }
}

/// Values of every kind: no field takes all of them for the same.
fn nonsense() -> [ComponentValue; 4] {
    [json!({"\u{1}": []}), json!("\u{1}"), json!(-7.25e18), json!(true)]
}

fn part<'v>(value: &'v mut ComponentValue, way: &[Step]) -> Option<&'v mut ComponentValue> {
    way.iter().try_fold(value, |at, step| match step {
        Step::Field(name) => at.get_mut(*name),
        Step::Place(i) => at.get_mut(*i),
    })
}
