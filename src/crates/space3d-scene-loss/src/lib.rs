//! What of a scene file would be lost when it is loaded and written again: [`unknown`].
//!
//! Reading a scene skips the fields that a component does not have. A program that was built before
//! the game's code changed would so take out of the file what the newer code put there, without a
//! word. An editor asks here first and leaves such a file alone.
//!
//! ```
//! use space3d_scene::{ComponentRegistry, Scene, SceneFormat};
//! use space3d_scene_loss::unknown;
//!
//! let text = r#"(entities: [(id: "00000000-0000-0000-0000-000000000001", components: {
//!     "Transform": {"translation": [0, 0, 0], "rotation": [0, 0, 0, 1], "scale": [1, 1, 1], "skew": 2},
//! })])"#;
//! let scene = Scene::from_ron(text).unwrap();
//! let found = unknown(text, SceneFormat::Ron, &scene, &ComponentRegistry::default()).unwrap();
//! assert_eq!((found.at.as_str(), found.what.as_str()), ("Transform", "skew"));
//! ```
#![warn(missing_docs)]

mod components;
mod file;

use space3d_scene::{ComponentRegistry, Scene, SceneFormat};

/// Something in a scene file that nothing here knows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unknown {
    /// Where it is: the component and the way into it (`"MeshSource.Cube"`). Empty: beside the
    /// components, in an entity or in the file itself.
    pub at: String,
    /// The field, or the word that a field has.
    pub what: String,
}

/// The first thing in the scene file `text` that would be gone after `scene`, which was read from it,
/// was spawned and saved with `registry`: a field that nothing reads, or a word that is taken for
/// another one because nobody knows it.
///
/// No loss are fields that the file leaves out, those that are not written while they have their
/// default, and older spellings that are read on purpose. A scene that cannot be spawned at all has
/// nothing unknown: spawning it says what is wrong.
pub fn unknown(text: &str, format: SceneFormat, scene: &Scene, registry: &ComponentRegistry) -> Option<Unknown> {
    let beside = file::unknown_field(text, format).map(|what| Unknown {
        at: String::new(),
        what,
    });
    beside.or_else(|| components::unknown(scene, registry))
}
