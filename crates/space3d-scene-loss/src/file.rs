//! The fields of a scene file around the components: a scene has `entities`, and each of them an `id`
//! and `components`.

use serde::de::{Deserialize, Deserializer, IgnoredAny, MapAccess, Visitor};
use space3d_scene::{SceneFormat, ron, serde_json};
use std::fmt;

/// The first field that a scene or one of its entities does not have. `None` too when the text cannot
/// be read this way.
pub(crate) fn unknown_field(text: &str, format: SceneFormat) -> Option<String> {
    let file: Option<File> = match format {
        SceneFormat::Ron => ron::from_str(text).ok(),
        SceneFormat::Json => serde_json::from_str(text).ok(),
    };
    file?.0
}

/// The first unknown field of a scene, or of an entity in it.
struct File(Option<String>);
struct Entity(Option<String>);

impl<'de> Deserialize<'de> for File {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Fields;
        impl<'de> Visitor<'de> for Fields {
            type Value = Option<String>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a scene")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut unknown = None;
                while let Some(Key(key)) = map.next_key()? {
                    let found = if key == "entities" {
                        let entities: Vec<Entity> = map.next_value()?;
                        entities.into_iter().find_map(|entity| entity.0)
                    } else {
                        map.next_value::<IgnoredAny>()?;
                        Some(key)
                    };
                    unknown = unknown.or(found);
                }
                Ok(unknown)
            }
        }
        deserializer
            .deserialize_struct("Scene", &["entities"], Fields)
            .map(Self)
    }
}

impl<'de> Deserialize<'de> for Entity {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Fields;
        impl<'de> Visitor<'de> for Fields {
            type Value = Option<String>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an entity of a scene")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut unknown = None;
                while let Some(Key(key)) = map.next_key()? {
                    map.next_value::<IgnoredAny>()?;
                    if key != "id" && key != "components" {
                        unknown = unknown.or(Some(key));
                    }
                }
                Ok(unknown)
            }
        }
        let fields = &["id", "components"];
        deserializer.deserialize_struct("SceneEntity", fields, Fields).map(Self)
    }
}

/// The name of a field.
struct Key(String);

impl<'de> Deserialize<'de> for Key {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Name;
        impl Visitor<'_> for Name {
            type Value = String;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("the name of a field")
            }

            fn visit_str<E>(self, name: &str) -> Result<String, E> {
                Ok(name.to_owned())
            }
        }
        deserializer.deserialize_identifier(Name).map(Self)
    }
}
