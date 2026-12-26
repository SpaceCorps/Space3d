//! [`FileOrder`].

use space3d_scene::StableId;
use std::collections::HashMap;

/// The order of the entities in a scene's file. An entity keeps its place once it has one, also
/// while it is gone: one whose deletion is undone returns to it. A new one comes last.
#[derive(Clone, Debug, Default)]
pub struct FileOrder {
    places: HashMap<StableId, usize>,
}

impl FileOrder {
    /// The order of a file with these entities.
    pub fn new(ids: impl IntoIterator<Item = StableId>) -> Self {
        let mut order = Self::default();
        for id in ids {
            order.place(id);
        }
        order
    }

    /// The place of `id`: the next free one the first time it is asked for.
    pub fn place(&mut self, id: StableId) -> usize {
        let next = self.places.len();
        *self.places.entry(id).or_insert(next)
    }

    /// Sort `items` by the place of their ids. New ones get theirs in the order they come in.
    pub fn sort_by_id<T>(&mut self, items: &mut [T], id: impl Fn(&T) -> StableId) {
        for item in items.iter() {
            self.place(id(item));
        }
        items.sort_by_key(|item| self.places[&id(item)]);
    }
}
