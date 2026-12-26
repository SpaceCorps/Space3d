//! The values of components as scene files hold them ([`ComponentValue`], JSON), for editors:
//! change a part of one by its path ([`put`]), have the registry check it ([`accept`]), name what
//! differs between several entities ([`differences`]), and find what a component starts with when
//! it is added ([`starting_value`]).
//!
//! ```
//! use space3d_component_values::{accept, put};
//! use space3d_scene::{ComponentRegistry, serde_json::json};
//!
//! let registry = ComponentRegistry::default();
//! let mut value = json!({"translation": [0, 0, 0], "rotation": [0, 0, 0, 1], "scale": [1, 1, 1]});
//! put(&mut value, &["translation".into(), "1".into()], json!(2.5)).unwrap();
//! let accepted = accept(&registry, "Transform", &value).unwrap();
//! assert_eq!(accepted["translation"][1], json!(2.5));
//! put(&mut value, &["scale".into()], json!("big")).unwrap();
//! assert!(accept(&registry, "Transform", &value).is_err());
//! ```
#![warn(missing_docs)]

mod accept;
mod differences;
mod put;
mod start;

pub use accept::{accept, accept_all};
pub use differences::{differences, pointer};
pub use put::put;
pub use start::starting_value;

use space3d_scene::ComponentValue;
use std::collections::BTreeMap;

/// The components of an entity as a scene file holds them, by name.
pub type Components = BTreeMap<String, ComponentValue>;
