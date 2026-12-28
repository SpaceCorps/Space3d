//! The files of a game, in memory: scenes, sounds, models, pictures.
//!
//! The page (or a test) gives them all before the game starts. The engine's loaders read the same ones:
//! [`GameFiles`] is a source of its `AssetServer`. Without that the engine would ask the web server for
//! `assets/` beside the page, where the files of a C# game are not.

use space3d::assets::{AssetError, AssetPath, AssetSource, BoxedFuture};
use std::collections::HashMap;
use std::sync::{Arc, PoisonError, RwLock};

/// Clones share the same files.
#[derive(Clone, Default)]
pub struct GameFiles(Arc<RwLock<HashMap<String, Arc<[u8]>>>>);

/// The one way to write a path: `./assets\a.ron` is `assets/a.ron`.
fn tidy(path: &str) -> String {
    AssetPath::new(path).path().to_owned()
}

/// The file that a component of a scene names, with or without `assets/` in front.
pub fn named(path: &str) -> String {
    let path = tidy(path);
    if path.starts_with("assets/") {
        path
    } else {
        format!("assets/{path}")
    }
}

impl GameFiles {
    /// Add a file, or put it in the place of an older one.
    pub fn insert(&self, path: &str, bytes: Vec<u8>) {
        let mut files = self.0.write().unwrap_or_else(PoisonError::into_inner);
        files.insert(tidy(path), bytes.into());
    }

    /// A file by its path from the folder of the game: `assets/scene.ron`.
    pub fn get(&self, path: &str) -> Option<Arc<[u8]>> {
        let files = self.0.read().unwrap_or_else(PoisonError::into_inner);
        files.get(&tidy(path)).cloned()
    }

    /// All paths, in no order.
    pub fn paths(&self) -> Vec<String> {
        let files = self.0.read().unwrap_or_else(PoisonError::into_inner);
        files.keys().cloned().collect()
    }
}

impl AssetSource for GameFiles {
    /// The engine's paths begin inside `assets/`.
    fn read(&self, path: &AssetPath) -> BoxedFuture<Result<Vec<u8>, AssetError>> {
        let mut name = format!("assets/{}", path.path());
        if cfg!(target_arch = "wasm32") {
            // The level loader makes an address of it there: these three, and `%` first.
            name = name.replace("%3F", "?").replace("%23", "#").replace("%25", "%");
        }
        let found = self.get(&name).map(|bytes| bytes.to_vec());
        Box::pin(std::future::ready(found.ok_or(AssetError::NotFound(name))))
    }
}
