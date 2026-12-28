//! A model as a level shows it: one mesh per material, and its bounds.

use space3d_assets::edit::mesh;
use space3d_assets::render::{ModelUploadOptions, PreparedModel, RenderPart, prepare_model};
use space3d_assets::{ModelData, ModelMesh, NodeData, Primitive, PrimitiveExtras};
use space3d_core::MeshData;
use space3d_core::glam::{Mat4, Vec3, Vec4};
use space3d_render::{Material, MeshHandle, RenderAssets, TextureHandle};

/// A decoded model, ready to be handed to the renderer.
pub(crate) struct ModelToUpload {
    model: PreparedModel,
    min: Vec3,
    max: Vec3,
    shape: MeshData,
}

/// A model the renderer has.
pub(crate) struct Model {
    /// A mesh that draws nothing and has the bounds of the model.
    pub bounds: MeshHandle,
    pub parts: Vec<Part>,
    /// All its triangles, when they are kept.
    pub shape: Option<MeshData>,
    textures: Vec<TextureHandle>,
}

/// What a model has in one material.
pub(crate) struct Part {
    pub mesh: MeshHandle,
    pub material: Material,
}

/// Merge `model` into one mesh per material and do the work that can be done before the upload.
pub(crate) fn prepare(model: ModelData) -> Result<ModelToUpload, String> {
    let merged = by_material(model);
    let parts = &merged.meshes[0].primitives;
    // (`aabb` passes over points that are not a number.)
    let mut points = parts.iter().flat_map(|part| part.mesh.positions.as_flattened());
    if points.any(|x| !x.is_finite()) {
        return Err("some of its points are nowhere".to_owned());
    }
    let bounds = parts.iter().map(|part| part.mesh.aabb());
    let bounds = bounds.reduce(|(min, max), (lo, hi)| (min.min(lo), max.max(hi)));
    let (min, max) = bounds.ok_or("there is nothing in it to draw")?;
    Ok(ModelToUpload {
        model: prepare_model(&merged, &ModelUploadOptions::default()),
        min,
        max,
        shape: shape(parts.iter().map(|part| &part.mesh)),
    })
}

/// The triangles of all `parts` as one mesh, without what is only for drawing them.
fn shape<'a>(parts: impl Iterator<Item = &'a MeshData>) -> MeshData {
    let mut all = MeshData::default();
    for part in parts {
        let first = all.positions.len() as u32;
        all.positions.extend(&part.positions);
        all.indices.extend(part.indices.iter().map(|index| first + index));
    }
    all
}

/// `model` with all its nodes merged: one mesh, with one primitive per material. (Tangents are left
/// out: `prepare_model` makes them again where a normal map needs them.)
fn by_material(model: ModelData) -> ModelData {
    let mut parts: Vec<(Primitive, Vec<[f32; 2]>)> = Vec::new();
    let mut add = |mesh: &ModelMesh, place: Mat4| {
        for (index, primitive) in mesh.primitives.iter().enumerate() {
            let mut piece = primitive.mesh.clone();
            if piece.positions.is_empty() {
                continue;
            }
            if place != Mat4::IDENTITY {
                mesh::transform(&mut piece, place);
            }
            let material = primitive.material;
            let at = parts.iter().position(|(part, _)| part.material == material);
            let at = at.unwrap_or_else(|| {
                let mesh = MeshData::default();
                parts.push((Primitive { mesh, material }, Vec::new()));
                parts.len() - 1
            });
            let (part, part_uvs1) = &mut parts[at];
            let uvs1 = mesh.primitive_extras(index).unwrap_or_default().uvs1;
            if !uvs1.is_empty() || !part_uvs1.is_empty() {
                part_uvs1.resize(part.mesh.positions.len(), [0.0; 2]);
                part_uvs1.extend(uvs1);
                part_uvs1.resize(part.mesh.positions.len() + piece.positions.len(), [0.0; 2]);
            }
            mesh::append(&mut part.mesh, &piece);
        }
    };
    if model.nodes.is_empty() {
        model.meshes.iter().for_each(|mesh| add(mesh, Mat4::IDENTITY));
    }
    for (index, node) in model.nodes.iter().enumerate() {
        if let Some(mesh) = node.mesh.and_then(|mesh| model.meshes.get(mesh)) {
            add(mesh, model.global_transform(index));
        }
    }
    let mut merged = ModelMesh::default();
    for (part, uvs1) in parts {
        merged.primitives.push(part);
        merged.extras.push(PrimitiveExtras {
            uvs1,
            ..PrimitiveExtras::default()
        });
    }
    ModelData {
        meshes: vec![merged],
        materials: model.materials,
        images: model.images,
        nodes: vec![NodeData {
            mesh: Some(0),
            ..NodeData::default()
        }],
        roots: vec![0],
    }
}

impl ModelToUpload {
    /// Hand it to the renderer (which uploads it with its next frame).
    pub(crate) fn upload(self, assets: &mut RenderAssets, keep_shape: bool) -> Model {
        let bounds = assets.add_mesh(bounds_mesh(self.min, self.max));
        let model = self.model.upload(assets);
        let part = |part: RenderPart| Part {
            mesh: part.mesh,
            // Without a material in the file it looks like a new built-in shape.
            material: match part.material_index {
                Some(_) => part.material,
                None => Material::color(Vec4::new(0.8, 0.8, 0.8, 1.0)),
            },
        };
        Model {
            bounds,
            shape: keep_shape.then_some(self.shape),
            parts: model.parts.into_iter().map(part).collect(),
            textures: model.textures,
        }
    }
}

/// One triangle without a surface, from corner to corner.
fn bounds_mesh(min: Vec3, max: Vec3) -> MeshData {
    MeshData {
        positions: vec![min.into(), max.into()],
        normals: vec![[0.0, 1.0, 0.0]; 2],
        uvs: vec![[0.0; 2]; 2],
        colors: Vec::new(),
        indices: vec![0, 1, 0],
    }
}

impl Model {
    /// Take it from the renderer.
    pub(crate) fn free(&self, assets: &mut RenderAssets) {
        assets.remove_mesh(self.bounds);
        for part in &self.parts {
            assets.remove_mesh(part.mesh);
        }
        for &texture in &self.textures {
            assets.remove_texture(texture);
        }
    }
}
