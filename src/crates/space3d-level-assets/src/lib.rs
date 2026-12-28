//! The models and pictures a level names by path: loads the files of [`MeshSource::File`] and
//! [`TextureSource`] in the background and shows them.
//!
//! ```
//! use space3d_core::prelude::*;
//! use space3d_level_assets::LevelAssetsPlugin;
//!
//! let mut app = App::new();
//! app.add_plugin(LevelAssetsPlugin::default());
//! ```
//!
//! That is all a game does. From then on, for every entity, whenever it appears:
//!
//! * **[`MeshSource::File`]** (GLB, glTF, OBJ): nothing is drawn until the file is there. Then the
//!   entity gets a `Mesh3d` with the bounds of the whole model (`RenderAssets::mesh_aabb`), for
//!   picking and framing, and one child per material that draws it. The children are
//!   [`ModelPart`]s and `RuntimeOnly`, so no scene ever holds them. They look as the file says,
//!   or, when the entity has a `Material` of its own, all like that. They follow the entity's
//!   `Material` and `Visibility`, and go when it goes.
//! * **[`TextureSource`]** (PNG, JPEG, WebP and what else `space3d_assets::ImageLoader` reads):
//!   the picture becomes the `base_color_texture` of the entity's `Material`, which is added when
//!   there is none. Until it is there, a built-in shape shows in its plain colour.
//!
//! Paths lead into the assets folder, with or without `assets/` in front: the project's folder
//! natively, `assets/` beside the page on the web (the root of the app's `AssetsPlugin`). A path,
//! or a file that a model names itself, that leads out of it is not read. A file is loaded once
//! however many entities name it, and kept. What cannot be shown (missing, broken, over
//! [`LevelAssetsPlugin::max_file_bytes`]) logs one warning and is not tried again until
//! [`LevelAssets::reload`].
//!
//! Models stand still: animations and skins are not played.
#![warn(missing_docs)]

mod files;
mod load;
mod model;
mod path;
mod pictures;
mod shapes;
mod sound;

use files::Files;
use model::Model;
use space3d_assets::{AssetApp, AssetServer};
use space3d_core::hecs::World;
use space3d_core::{App, MeshData, Plugin, Resources, Stage, SystemCtx};
use space3d_level::FilesAreLoaded;
#[cfg(doc)]
use space3d_level::{MeshSource, TextureSource};
use space3d_render::{RenderAssets, TextureHandle};
use std::sync::Arc;

/// A child of a model's entity: draws what the model has in one material. Made and removed by this
/// crate; code should leave it alone, and change the `Material` of the entity instead.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ModelPart;

/// Loads and shows the files a level names; see the [crate] docs. Needs nothing else, and uses the
/// `AssetServer` of the app's `AssetsPlugin` (added before or after). Without `RenderAssets` (a
/// server, a test without a renderer) it does nothing.
#[derive(Clone, Debug)]
pub struct LevelAssetsPlugin {
    /// The largest file that is loaded, in bytes. Default 64 MiB.
    pub max_file_bytes: u64,
}

impl Default for LevelAssetsPlugin {
    fn default() -> Self {
        Self {
            max_file_bytes: 64 << 20,
        }
    }
}

impl LevelAssetsPlugin {
    /// Position in `Stage::PostUpdate`: before the transforms are propagated, so that what a frame
    /// adds, changes or removes is right in the same frame's picture.
    pub const ORDER: i32 = -100;
}

impl Plugin for LevelAssetsPlugin {
    fn build(&self, app: &mut App) {
        let unread = load::Unread::default();
        app.init_asset::<load::ModelFile>()
            .init_asset::<load::PictureFile>()
            .register_asset_loader(load::Models::new(unread.clone()))
            .register_asset_loader(load::Pictures::new(unread.clone()));
        app.insert_resource(FilesAreLoaded);
        app.insert_resource(LevelAssets {
            models: Files::default(),
            pictures: Files::default(),
            replaced: Vec::new(),
            keeps_shapes: false,
            source: load::Source {
                unread,
                max_bytes: self.max_file_bytes,
            },
        });
        app.add_system_ordered(Stage::PostUpdate, Self::ORDER, "level_assets::show", show);
    }
}

/// How far a file is; see [`LevelAssets::state`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileState<'a> {
    /// Being read or decoded.
    Loading,
    /// Shown.
    Ready,
    /// Cannot be shown, and why (the text of the warning).
    Failed(&'a str),
}

/// The files loaded so far (a resource of [`LevelAssetsPlugin`]).
pub struct LevelAssets {
    models: Files<Arc<Model>, load::ModelFile>,
    pictures: Files<TextureHandle, load::PictureFile>,
    /// Models that a newer version of their file took the place of; freed when nothing shows them.
    replaced: Vec<Arc<Model>>,
    /// See [`LevelAssets::keep_shapes`].
    keeps_shapes: bool,
    source: load::Source,
}

impl LevelAssets {
    /// How far the file at `path` (as a component names it) is. `None` when nothing asked for it.
    pub fn state(&self, path: &str) -> Option<FileState<'_>> {
        self.models.state(path).or_else(|| self.pictures.state(path))
    }

    /// Whether files are still being loaded.
    pub fn is_loading(&self) -> bool {
        self.models.is_loading() || self.pictures.is_loading()
    }

    /// The files that cannot be shown: their path in the assets folder, and why.
    pub fn failures(&self) -> impl Iterator<Item = (&str, &str)> {
        self.models.failures().chain(self.pictures.failures())
    }

    /// Load the file at `path` again: it changed, or is there now. What was loaded before stays
    /// until then, and when the new file is broken.
    pub fn reload(&mut self, path: &str) {
        self.models.reload(path);
        self.pictures.reload(path);
    }

    /// Keep the triangles of the models that are loaded from now on, for [`Self::shape`]. Editors do
    /// this; a game that does not ask what a ray hits saves the memory.
    pub fn keep_shapes(&mut self) {
        self.keeps_shapes = true;
    }

    /// The triangles of the whole model at `path` (positions and indices, nothing else), once it is
    /// loaded and if [they are kept](Self::keep_shapes).
    pub fn shape(&self, path: &str) -> Option<&MeshData> {
        self.models.shown(path)?.shape.as_ref()
    }

    fn update(&mut self, world: &mut World, resources: &mut Resources) {
        // (The app may have no `AssetsPlugin` that does this.)
        resources.scope::<AssetServer, _>(|resources, server| server.process(resources));
        let shapes_changed = shapes::name(world, &mut self.models);
        pictures::name(world, &mut self.pictures);

        for (file, new) in self.models.finish(resources) {
            let model = new.upload(resources.expect_mut::<RenderAssets>(), self.keeps_shapes);
            self.replaced.extend(file.ready.replace(Arc::new(model)));
        }
        for (file, new) in self.pictures.finish(resources) {
            pictures::upload(file, new, resources.expect_mut::<RenderAssets>());
        }
        let server = resources.expect_mut::<AssetServer>();
        self.models.start(server, &self.source);
        self.pictures.start(server, &self.source);

        // (Pictures first: the parts of a model take over the entity's material.)
        pictures::show(world, &self.pictures);
        shapes::show(world, &self.models);
        let assets = resources.expect_mut::<RenderAssets>();
        if shapes_changed {
            // One that was a model may be a built-in shape now.
            space3d_level::resolve_mesh_sources(world, Some(assets));
        }
        self.replaced.retain(|model| {
            let shown = Arc::strong_count(model) > 1;
            if !shown {
                model.free(assets);
            }
            shown
        });
    }
}

/// System: one round of everything. Never waits.
fn show(ctx: &mut SystemCtx) {
    if !ctx.resources.contains::<RenderAssets>() {
        return;
    }
    let Some(mut files) = ctx.resources.remove::<LevelAssets>() else {
        return;
    };
    files.update(ctx.world, ctx.resources);
    ctx.resources.insert(files);
}
