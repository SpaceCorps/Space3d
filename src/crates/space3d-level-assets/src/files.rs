//! [`Files`]: which files are wanted, being loaded, there, or cannot be shown.

use crate::FileState;
use crate::load::{ModelFile, PictureFile, SOURCE, Source};
use crate::model::ModelToUpload;
use crate::path::in_assets;
use space3d_assets::{Asset, AssetPath, AssetServer, Assets, Handle, LoadState};
use space3d_core::{ImageData, Resources};
use std::collections::BTreeMap;

/// What the server gives for a file: the data, or why there is none.
pub(crate) trait Outcome: Asset {
    type Data;
    fn outcome(self) -> Result<Self::Data, String>;
}

impl Outcome for ModelFile {
    type Data = ModelToUpload;
    fn outcome(self) -> Result<ModelToUpload, String> {
        self.0
    }
}

impl Outcome for PictureFile {
    type Data = ImageData;
    fn outcome(self) -> Result<ImageData, String> {
        self.0
    }
}

/// One file. `T` is what is shown of it, `A` what the server loads.
pub(crate) struct File<T, A> {
    pub ready: Option<T>,
    loading: Option<Handle<A>>,
    failed: Option<String>,
    /// To be loaded (again).
    wanted: bool,
}

impl<T, A> File<T, A> {
    fn is_loading(&self) -> bool {
        self.wanted || self.loading.is_some()
    }

    fn fail(&mut self, name: &str, reason: String) {
        tracing::warn!("level: cannot show assets/{name}: {reason}");
        self.failed = Some(reason);
    }
}

/// Files by their path in the assets folder (or, when it leads elsewhere, as it was given).
pub(crate) struct Files<T, A>(BTreeMap<String, File<T, A>>);

impl<T, A> Default for Files<T, A> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}

/// The name of the file at `path` in [`Files`].
fn name_of(path: &str) -> String {
    in_assets(path).unwrap_or_else(|_| path.to_owned())
}

impl<T, A: Outcome> Files<T, A> {
    /// Something names the file at `path`: load it, unless that was done before. Returns its name
    /// here. (An empty path is a component that nobody filled in yet.)
    pub(crate) fn name(&mut self, path: &str) -> String {
        let name = name_of(path);
        if !path.is_empty() && !self.0.contains_key(&name) {
            let outside = in_assets(path).err();
            if let Some(reason) = outside {
                tracing::warn!("level: cannot show {path}: {reason}");
            }
            let file = File {
                ready: None,
                loading: None,
                failed: outside.map(str::to_owned),
                wanted: outside.is_none(),
            };
            self.0.insert(name.clone(), file);
        }
        name
    }

    /// What is shown of the file called `name`, once it is there.
    pub(crate) fn ready(&self, name: &str) -> Option<&T> {
        self.0.get(name)?.ready.as_ref()
    }

    /// What is shown of the file at `path`, once it is there.
    pub(crate) fn shown(&self, path: &str) -> Option<&T> {
        self.ready(&name_of(path))
    }

    /// What is shown of all files that are there.
    pub(crate) fn all_ready(&self) -> impl Iterator<Item = &T> {
        self.0.values().filter_map(|file| file.ready.as_ref())
    }

    pub(crate) fn state(&self, path: &str) -> Option<FileState<'_>> {
        let file = self.0.get(&name_of(path))?;
        Some(match &file.failed {
            _ if file.is_loading() => FileState::Loading,
            Some(reason) => FileState::Failed(reason),
            None => FileState::Ready,
        })
    }

    pub(crate) fn is_loading(&self) -> bool {
        self.0.values().any(File::is_loading)
    }

    pub(crate) fn failures(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0
            .iter()
            .filter_map(|(name, file)| Some((name.as_str(), file.failed.as_deref()?)))
    }

    pub(crate) fn reload(&mut self, path: &str) {
        if in_assets(path).is_ok()
            && let Some(file) = self.0.get_mut(&name_of(path))
        {
            file.wanted = true;
        }
    }

    /// Ask the server for the files that are wanted.
    pub(crate) fn start(&mut self, server: &mut AssetServer, source: &Source) {
        for (name, file) in self.0.iter_mut().filter(|(_, file)| file.wanted) {
            file.wanted = false;
            file.failed = None;
            let path = AssetPath::with_source(SOURCE, name);
            if !server.has_loader::<A>(&path.extension().unwrap_or_default()) {
                file.fail(name, "files of this kind cannot be shown".to_owned());
                continue;
            }
            source.register(server);
            if file.loading.is_some() {
                server.reload(&path);
            } else {
                file.loading = Some(server.load(&path));
            }
        }
    }

    /// Take what the server finished. Files that failed are noted here, with a warning; the others
    /// are returned with their data.
    pub(crate) fn finish(&mut self, resources: &mut Resources) -> Vec<(&mut File<T, A>, A::Data)> {
        let mut done = Vec::new();
        for (name, file) in &mut self.0 {
            let Some(handle) = &file.loading else { continue };
            let loaded = match resources.expect::<AssetServer>().load_state(handle) {
                LoadState::Loading => continue,
                LoadState::Loaded => resources.expect_mut::<Assets<A>>().remove(handle),
                LoadState::NotLoaded | LoadState::Failed(_) => None,
            };
            file.loading = None;
            // (Nothing is there only when a loader panicked.)
            match loaded.map_or_else(|| Err("it cannot be read".to_owned()), A::outcome) {
                Ok(data) => done.push((file, data)),
                Err(reason) => file.fail(name, reason),
            }
        }
        done
    }
}
