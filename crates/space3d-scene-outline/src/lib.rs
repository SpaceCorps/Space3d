//! What is in a scene, for the hierarchy of an editor: [`outline`] lists entities with their name,
//! parent and [`Kind`], in the order of the scene's file, which [`FileOrder`] remembers.
//!
//! ```
//! use space3d_core::hecs::World;
//! use space3d_core::{Name, Parent};
//! use space3d_scene::StableId;
//! use space3d_scene_outline::{FileOrder, Kind, outline};
//!
//! let (house, door) = (StableId::from_u128(2), StableId::from_u128(1));
//! let mut order = FileOrder::new([house, door]);
//! let mut world = World::new();
//! let parent = world.spawn((house, Name("house".into())));
//! let child = world.spawn((door, Name("door".into()), Parent(parent)));
//! let items = outline(&world, &[child, parent], &mut order);
//! assert_eq!((items[0].name.as_str(), items[0].parent), ("house", None));
//! assert_eq!((items[1].name.as_str(), items[1].parent), ("door", Some(house)));
//! assert_eq!(items[1].kind, Kind::Empty);
//! ```
#![warn(missing_docs)]

mod order;

pub use order::FileOrder;

use space3d_core::hecs::{Entity, World};
use space3d_core::{Name, Parent};
use space3d_level::MeshSource;
use space3d_render::{Camera3d, DirectionalLight, Mesh3d, PointLight, Visibility};
use space3d_scene::StableId;
use std::collections::HashMap;

/// What an entity is, in one word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// It has a `Camera3d`.
    Camera,
    /// It has a `DirectionalLight` or `PointLight`.
    Light,
    /// Its mesh comes from a file.
    Model,
    /// It has another mesh.
    Mesh,
    /// Nothing that can be seen: a group, a marker.
    Empty,
}

/// One entity of an [`outline`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// The entity.
    pub entity: Entity,
    /// Its stable id, as in the scene's file.
    pub id: StableId,
    /// Its [`Name`]; empty when it has none.
    pub name: String,
    /// The entity it is under; `None` at the top level.
    pub parent: Option<StableId>,
    /// What it is.
    pub kind: Kind,
    /// It is hidden itself (`Visibility::Hidden`).
    pub hidden: bool,
}

/// `entities` in the order of the scene's file, new ones after the others (in the order they are
/// given). Those without a [`StableId`] are left out.
///
/// A parent that is not among them counts as none. Neither does the parent of the first of several
/// entities that are each other's parents, so that whoever goes down from the top finds them all.
pub fn outline(world: &World, entities: &[Entity], order: &mut FileOrder) -> Vec<Item> {
    let mut items: Vec<Item> = entities.iter().filter_map(|&e| item(world, e)).collect();
    order.sort_by_id(&mut items, |item| item.id);
    let places: HashMap<Entity, usize> = items.iter().enumerate().map(|(i, item)| (item.entity, i)).collect();
    let mut parents: Vec<Option<usize>> = items
        .iter()
        .map(|item| {
            world
                .get::<&Parent>(item.entity)
                .ok()
                .and_then(|p| places.get(&p.0).copied())
        })
        .collect();
    cut_rings(&mut parents);
    for (i, parent) in parents.into_iter().enumerate() {
        items[i].parent = parent.map(|p| items[p].id);
    }
    items
}

fn item(world: &World, entity: Entity) -> Option<Item> {
    let id = *world.get::<&StableId>(entity).ok()?;
    let from_file = world.get::<&MeshSource>(entity).ok().map(|s| s.file_path().is_some());
    let kind = if world.satisfies::<&Camera3d>(entity) {
        Kind::Camera
    } else if world.satisfies::<&DirectionalLight>(entity) || world.satisfies::<&PointLight>(entity) {
        Kind::Light
    } else if from_file == Some(true) {
        Kind::Model
    } else if from_file == Some(false) || world.satisfies::<&Mesh3d>(entity) {
        Kind::Mesh
    } else {
        Kind::Empty
    };
    Some(Item {
        entity,
        id,
        name: world.get::<&Name>(entity).map(|n| n.0.clone()).unwrap_or_default(),
        parent: None,
        kind,
        hidden: world.get::<&Visibility>(entity).is_ok_and(|v| *v == Visibility::Hidden),
    })
}

/// Take the parent from the first in every ring of parents.
fn cut_rings(parents: &mut [Option<usize>]) {
    /// Where the way up from an entity was already followed to: nowhere yet, on the way now, or to
    /// the top.
    #[derive(Clone, Copy, PartialEq)]
    enum Way {
        New,
        Now,
        Done,
    }
    let mut ways = vec![Way::New; parents.len()];
    let mut walked = Vec::new();
    for start in 0..parents.len() {
        let mut at = Some(start);
        while let Some(i) = at.filter(|&i| ways[i] == Way::New) {
            ways[i] = Way::Now;
            walked.push(i);
            at = parents[i];
        }
        if let Some(ring) = at.filter(|&i| ways[i] == Way::Now) {
            let from = walked.iter().position(|&i| i == ring).unwrap_or(0);
            if let Some(&first) = walked[from..].iter().min() {
                parents[first] = None;
            }
        }
        for i in walked.drain(..) {
            ways[i] = Way::Done;
        }
    }
}
