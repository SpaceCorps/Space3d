//! [`Tags`] and [`changed_tags`].

use serde::{Deserialize, Serialize};
use space3d_core::hecs::{Entity, World};

/// What an entity is to the game's code: `"Tags": ["player", "spin:1.5"]` in `scene.ron`.
/// Code gives entities their behaviour by these (see [`changed_tags`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tags(pub Vec<String>);

impl Tags {
    /// Tags from a list of names.
    pub fn new(tags: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self(tags.into_iter().map(Into::into).collect())
    }

    /// Whether `tag` is one of them.
    pub fn has(&self, tag: &str) -> bool {
        self.0.iter().any(|t| t == tag)
    }

    /// The value of the first `key:value` tag: with `"spin:1.5"`, `value("spin")` is
    /// `Some("1.5")`.
    pub fn value(&self, key: &str) -> Option<&str> {
        self.0.iter().find_map(|t| t.strip_prefix(key)?.strip_prefix(':'))
    }
}

/// The tags an entity had when [`changed_tags`] last reported it.
struct Seen(Tags);

/// The entities whose [`Tags`] are new or different since the last call, with their tags now
/// (empty when the component was removed). Give them their behaviour: entities loaded with a
/// level, spawned later, added or retagged in the editor, and brought back by its Stop button
/// all come up. It remembers what it reported, so call it from one system (in `PreUpdate`,
/// which runs before the fixed tick).
pub fn changed_tags(world: &mut World) -> Vec<(Entity, Tags)> {
    let mut changed: Vec<(Entity, Tags)> = world
        .query::<(Entity, &Tags, Option<&Seen>)>()
        .iter()
        .filter(|(_, tags, seen)| seen.is_none_or(|s| s.0 != **tags))
        .map(|(e, tags, _)| (e, tags.clone()))
        .collect();
    for (entity, tags) in &changed {
        let _ = world.insert_one(*entity, Seen(tags.clone()));
    }
    let untagged: Vec<Entity> = world
        .query::<(Entity, &Seen)>()
        .without::<&Tags>()
        .iter()
        .map(|(e, _)| e)
        .collect();
    for entity in untagged {
        let _ = world.remove_one::<Seen>(entity);
        changed.push((entity, Tags::default()));
    }
    changed.sort_unstable_by_key(|(e, _)| e.id());
    changed
}
