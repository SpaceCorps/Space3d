//! An id of its own for every entity of a scene: [`renew_repeated`].
//!
//! Whoever copies an entity in a scene file by hand easily leaves its id as it was. The file loads and
//! shows both, but an editor finds entities by their ids: it would change or delete the other one.
//!
//! ```
//! use space3d_scene::{Scene, SceneEntity, StableId};
//! use space3d_scene_ids::renew_repeated;
//!
//! let id = StableId::from_u128(1);
//! let mut scene = Scene { entities: vec![SceneEntity::new(id), SceneEntity::new(id)] };
//! let renewed = renew_repeated(&mut scene);
//! assert_eq!((renewed[0].entity, renewed[0].other, renewed[0].id), (0, 1, id));
//! assert_ne!(scene.entities[0].id, id);
//! assert_eq!(scene.entities[1].id, id);
//! ```
#![warn(missing_docs)]

use space3d_scene::{Scene, StableId};
use std::collections::HashMap;

/// An entity that had the id of another one and got a new one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Renewed {
    /// Where it is in [`Scene::entities`].
    pub entity: usize,
    /// Where the one is that keeps the id.
    pub other: usize,
    /// The id that both had.
    pub id: StableId,
}

/// Give entities new ids until no two have the same. Returns those that got one, in their order.
///
/// The last one with an id keeps it: spawning a scene takes that one for whatever refers to the id
/// (the `Parent` of others), so everything stays connected as it is without this.
pub fn renew_repeated(scene: &mut Scene) -> Vec<Renewed> {
    let last: HashMap<StableId, usize> = scene.entities.iter().enumerate().map(|(i, e)| (e.id, i)).collect();
    let mut renewed = Vec::new();
    for (entity, found) in scene.entities.iter_mut().enumerate() {
        let id = found.id;
        let other = last[&id];
        if other != entity {
            found.id = StableId::new();
            renewed.push(Renewed { entity, other, id });
        }
    }
    renewed
}
