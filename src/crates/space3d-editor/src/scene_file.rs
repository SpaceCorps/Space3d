//! A scene file, and what the editor can keep of it.

use crate::components::shortened;
use space3d_scene::{ComponentRegistry, Scene, SceneFormat};
use space3d_scene_ids::{Renewed, renew_repeated};
use space3d_scene_loss::{Unknown, unknown};

/// The text of a scene file, parsed. (That needs no world, so it can be done off the frame.)
pub(crate) struct SceneFile {
    text: String,
    format: SceneFormat,
    scene: Result<Scene, String>,
}

impl SceneFile {
    pub(crate) fn parse(bytes: Vec<u8>, format: SceneFormat) -> Self {
        let (text, scene) = match String::from_utf8(bytes) {
            Ok(text) => {
                let scene = Scene::from_bytes(text.as_bytes(), format).map_err(|err| err.to_string());
                (text, scene)
            }
            Err(err) => (String::new(), Err(err.to_string())),
        };
        Self { text, format, scene }
    }

    /// The scene, with an id of its own for every entity, and which of them got a new one. An error when
    /// it makes no sense, or has something that the next save would take out of the file.
    pub(crate) fn checked(self, registry: &ComponentRegistry) -> Result<(Scene, Vec<Renewed>), String> {
        let mut scene = self.scene?;
        if let Some(Unknown { at, what }) = unknown(&self.text, self.format, &scene, registry) {
            let at = if at.is_empty() {
                at
            } else {
                format!("{}: ", shortened(&at))
            };
            return Err(format!("{at}this editor does not know `{}`", shortened(&what)));
        }
        // The editor goes by ids: it would delete the other one.
        let renewed = renew_repeated(&mut scene);
        Ok((scene, renewed))
    }
}
