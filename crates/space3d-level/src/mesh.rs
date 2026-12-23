//! [`MeshSource`], [`TextureSource`] and [`resolve_mesh_sources`].

use crate::names;
use serde::{Deserialize, Serialize};
use space3d_core::MeshData;
use space3d_core::glam::Vec4;
use space3d_core::hecs::{Entity, World};
use space3d_render::{Material, Mesh3d, RenderAssets};
use space3d_scene::ComponentRegistry;

/// The most segments a saved sphere may ask for (in each direction).
const MAX_SEGMENTS: u32 = 1024;

/// How to (re)create an entity's mesh. Saved in scenes (as `"MeshSource"`), so meshes survive
/// save/load; [`resolve_mesh_sources`] turns it into a [`Mesh3d`] when the entity has none.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum MeshSource {
    /// `MeshData::cube(size)`.
    Cube {
        /// Edge length.
        size: f32,
    },
    /// `MeshData::plane(size)`.
    Plane {
        /// Edge length.
        size: f32,
    },
    /// `MeshData::sphere(radius, sectors, stacks)`.
    Sphere {
        /// Radius.
        radius: f32,
        /// Longitudinal segments (3 to 1024).
        sectors: u32,
        /// Latitudinal segments (2 to 1024).
        stacks: u32,
    },
    /// Inline mesh data (e.g. from the model editor).
    Data(MeshData),
    /// A model file (GLB, glTF, OBJ), saved by path. `space3d_level_assets::LevelAssetsPlugin`
    /// loads it in the background and shows it with the materials of the file, or in the entity's
    /// own `Material` when it has one.
    File {
        /// File path from the project's folder, such as `assets/models/tree.glb`.
        path: String,
    },
}

impl MeshSource {
    /// Build the mesh.
    pub fn mesh(&self) -> MeshData {
        match self {
            MeshSource::Cube { size } => MeshData::cube(*size),
            MeshSource::Plane { size } => MeshData::plane(*size),
            MeshSource::Sphere {
                radius,
                sectors,
                stacks,
            } => MeshData::sphere(
                *radius,
                (*sectors).clamp(3, MAX_SEGMENTS),
                (*stacks).clamp(2, MAX_SEGMENTS),
            ),
            MeshSource::Data(m) => m.clone(),
            // Loaded in the background (`space3d_level_assets`); never read on the frame.
            MeshSource::File { .. } => MeshData::default(),
        }
    }

    /// The file path of a [`MeshSource::File`].
    pub fn file_path(&self) -> Option<&str> {
        match self {
            MeshSource::File { path } => Some(path),
            _ => None,
        }
    }

    /// Short label.
    pub fn label(&self) -> &'static str {
        match self {
            MeshSource::Cube { .. } => "cube",
            MeshSource::Plane { .. } => "plane",
            MeshSource::Sphere { .. } => "sphere",
            MeshSource::Data(_) => "mesh data",
            MeshSource::File { .. } => "file",
        }
    }

    /// Whether the mesh can be drawn: indices of inline data name existing vertices.
    pub fn is_drawable(&self) -> bool {
        match self {
            MeshSource::Data(m) => m.indices.iter().all(|&i| (i as usize) < m.positions.len()),
            _ => true,
        }
    }
}

/// The image file of an entity's material base-color texture, saved by path (the GPU
/// `TextureHandle` is session-local). `space3d_level_assets::LevelAssetsPlugin` loads it in the
/// background and sets `Material::base_color_texture` (adding a default `Material` if the entity
/// has none).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextureSource {
    /// Image file path (PNG, JPEG, WebP) from the project's folder, such as `assets/wood.png`.
    pub path: String,
}

/// Give every entity with a [`MeshSource`] but no `Mesh3d` its mesh (and a default material).
/// Does nothing without render assets (a server).
///
/// [`MeshSource::File`] entities are skipped: `space3d_level_assets` reads their files in the
/// background.
pub fn resolve_mesh_sources(world: &mut World, assets: Option<&mut RenderAssets>) {
    let Some(assets) = assets else { return };
    let pending: Vec<(Entity, MeshSource, bool)> = world
        .query::<(Entity, &MeshSource, Option<&Mesh3d>, Option<&Material>)>()
        .iter()
        .filter(|(_, s, m, _)| m.is_none() && s.file_path().is_none() && s.is_drawable())
        .map(|(e, s, _, mat)| (e, s.clone(), mat.is_some()))
        .collect();
    for (e, source, has_material) in pending {
        let handle = assets.add_mesh(source.mesh());
        let _ = world.insert_one(e, Mesh3d(handle));
        if !has_material {
            let _ = world.insert_one(e, Material::color(Vec4::new(0.8, 0.8, 0.8, 1.0)));
        }
    }
}

/// `Mesh3d` is snapshot-only (GPU handles are session-local); `MeshSource` is saved instead.
pub(crate) fn register(registry: &mut ComponentRegistry) {
    if !registry.is_registered::<MeshSource>() {
        registry.register::<MeshSource>(names::MESH_SOURCE);
    }
    if !registry.is_registered::<Mesh3d>() {
        registry.register_snapshot_only::<Mesh3d>("Mesh3d");
    }
    if !registry.is_registered::<TextureSource>() {
        registry.register::<TextureSource>(names::TEXTURE_SOURCE);
    }
}
