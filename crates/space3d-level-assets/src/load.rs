//! Reading and decoding, by the engine's `AssetServer` and loaders: where the bytes come from
//! ([`Source`]) and what becomes of them ([`Models`], [`Pictures`]). None of it runs in a system
//! (on the web, which has one thread, decoding runs between two frames).
//!
//! The server logs an error of its own for each file it cannot read or decode. A level wants one
//! warning that says what is wrong with its file, so neither fails here: a file that cannot be read
//! is empty for the server, with the reason kept in [`Unread`], and the loaders give a `Result`.

use crate::model::{ModelToUpload, prepare};
use crate::path::is_inside;
use crate::sound;
use parking_lot::Mutex;
use space3d_assets::{
    AssetError, AssetLoader, AssetPath, AssetServer, AssetSource, BoxedFuture, GltfLoader, ImageLoader, LoadContext,
    ObjLoader,
};
use space3d_core::ImageData;
use std::collections::HashMap;
use std::sync::Arc;

/// The name the server knows the assets folder by, as levels read it.
pub(crate) const SOURCE: &str = "level";

/// A loaded model, or why there is none.
pub(crate) struct ModelFile(pub Result<ModelToUpload, String>);

/// A loaded picture, or why there is none.
pub(crate) struct PictureFile(pub Result<ImageData, String>);

/// Why files could not be read.
#[derive(Clone, Default)]
pub(crate) struct Unread(Arc<Mutex<HashMap<AssetPath, String>>>);

impl Unread {
    fn reason(&self, path: &AssetPath) -> Option<String> {
        self.0.lock().get(path).cloned()
    }

    /// The bytes of `path`, or none with the reason noted.
    fn note(&self, path: AssetPath, read: Result<Vec<u8>, AssetError>) -> Vec<u8> {
        match read {
            Ok(bytes) => {
                self.0.lock().remove(&path);
                bytes
            }
            Err(err) => {
                self.0.lock().insert(path, in_words(err));
                Vec::new()
            }
        }
    }
}

/// `err` without the path, which the warning already has.
fn in_words(err: AssetError) -> String {
    match err {
        AssetError::NotFound(_) => "there is no such file".to_owned(),
        AssetError::InvalidPath(_) => "it is not in the assets folder".to_owned(),
        AssetError::Io { message, .. } | AssetError::Decode { message, .. } => message,
        other => other.to_string(),
    }
}

/// How the files of a level are read.
pub(crate) struct Source {
    pub unread: Unread,
    pub max_bytes: u64,
}

impl Source {
    /// Tell `server` to read levels' files from where it reads the game's.
    pub(crate) fn register(&self, server: &mut AssetServer) {
        let folder = Folder {
            files: server.default_source().clone(),
            unread: self.unread.clone(),
            max_bytes: self.max_bytes,
        };
        server.add_source(SOURCE, folder);
    }
}

/// The app's assets folder with the rules of a level: nothing outside, nothing huge.
struct Folder {
    files: Arc<dyn AssetSource>,
    unread: Unread,
    max_bytes: u64,
}

impl AssetSource for Folder {
    fn read(&self, path: &AssetPath) -> BoxedFuture<Result<Vec<u8>, AssetError>> {
        let (path, unread, max) = (path.clone(), self.unread.clone(), self.max_bytes);
        let read = is_inside(&path).then(|| self.files.read(&AssetPath::new(&address(path.path()))));
        // Where the size is known without reading the file, a huge one is not read at all.
        let local = self.files.local_root().map(|root| root.join(path.path()));
        Box::pin(async move {
            let read = match (read, local.and_then(|file| std::fs::metadata(file).ok())) {
                (None, _) => Err(AssetError::InvalidPath(path.to_string())),
                (_, Some(file)) if file.len() > max => Err(too_large(file.len(), max)),
                (Some(read), _) => read.await.and_then(|bytes| match bytes.len() as u64 {
                    size if size > max => Err(too_large(size, max)),
                    _ => Ok(bytes),
                }),
            };
            Ok(unread.note(path, read))
        })
    }
}

fn too_large(size: u64, max: u64) -> AssetError {
    let mib = |bytes: u64| bytes as f64 / f64::from(1 << 20);
    AssetError::Other(format!("it is too large ({:.1} of {:.1} MiB)", mib(size), mib(max)))
}

/// `path` as the source below reads it: on the web an address, where these three characters mean
/// something else (and `%2e%2e` would be `..`).
fn address(path: &str) -> String {
    if cfg!(target_arch = "wasm32") {
        path.replace('%', "%25").replace('#', "%23").replace('?', "%3F")
    } else {
        path.to_owned()
    }
}

/// GLB, glTF and OBJ, with the engine's loaders.
pub(crate) struct Models {
    unread: Unread,
    gltf: GltfLoader,
    obj: ObjLoader,
}

impl Models {
    pub(crate) fn new(unread: Unread) -> Self {
        Self {
            unread,
            gltf: GltfLoader::default(),
            obj: ObjLoader::default(),
        }
    }

    fn read(&self, bytes: &[u8], ctx: &LoadContext) -> Result<ModelToUpload, String> {
        if let Some(reason) = self.unread.reason(ctx.path()) {
            return Err(reason);
        }
        // The files the model names that could not be read.
        let mut missing: Vec<(&AssetPath, String)> = ctx
            .dependency_paths()
            .filter_map(|file| Some((file, self.unread.reason(file)?)))
            .collect();
        missing.sort();
        let of_it = |(file, reason): &(&AssetPath, String)| format!("its file {}: {reason}", file.path());
        let model = if ctx.path().has_extension("obj") {
            self.obj.load(bytes, ctx)
        } else {
            sound::check(bytes)?;
            self.gltf.load(bytes, ctx)
        };
        let model = model.map_err(|err| missing.first().map_or_else(|| in_words(err), of_it))?;
        // A model without its materials still shows. (The loaders themselves warn about pictures.)
        for file in missing.iter().filter(|(file, _)| file.has_extension("mtl")) {
            tracing::warn!("level: assets/{} has no materials: {}", ctx.path().path(), of_it(file));
        }
        prepare(model)
    }
}

impl AssetLoader for Models {
    type Asset = ModelFile;

    fn extensions(&self) -> &[&str] {
        &["glb", "gltf", "obj"]
    }

    fn dependencies(&self, bytes: &[u8], ctx: &LoadContext) -> Result<Vec<String>, AssetError> {
        let named = if ctx.path().has_extension("obj") {
            self.obj.dependencies(bytes, ctx)
        } else if sound::check(bytes).is_ok() {
            self.gltf.dependencies(bytes, ctx)
        } else {
            Ok(Vec::new())
        };
        // (A file that cannot be understood says so in `load`.)
        Ok(named.unwrap_or_default())
    }

    fn load(&self, bytes: &[u8], ctx: &LoadContext) -> Result<ModelFile, AssetError> {
        Ok(ModelFile(self.read(bytes, ctx)))
    }
}

/// Pictures, with the engine's loader.
pub(crate) struct Pictures {
    unread: Unread,
}

impl Pictures {
    pub(crate) fn new(unread: Unread) -> Self {
        Self { unread }
    }
}

impl AssetLoader for Pictures {
    type Asset = PictureFile;

    fn extensions(&self) -> &[&str] {
        ImageLoader.extensions()
    }

    fn load(&self, bytes: &[u8], ctx: &LoadContext) -> Result<PictureFile, AssetError> {
        Ok(PictureFile(match self.unread.reason(ctx.path()) {
            Some(reason) => Err(reason),
            None => ImageLoader.load(bytes, ctx).map_err(in_words),
        }))
    }
}
