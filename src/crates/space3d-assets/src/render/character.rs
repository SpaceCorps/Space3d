//! CPU reference character drawing through the engine's existing RenderAssets/Mesh3d pipeline.
use super::{ModelUploadOptions, upload_materials};
use crate::{CharacterModelData, character::CharacterFrame};
use space3d_core::{Entity, Parent, Transform, World};
use space3d_render::{Mesh3d, MeshExtras, MeshHandle, RenderAssets, TextureHandle};
use std::sync::Arc;

/// A failed submission is explicit; an incompatible frame never replaces live geometry.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CharacterRenderError {
    /// A frame produced from another imported rig (even an equivalent source file).
    #[error("character frame belongs to a different rig")]
    WrongRig,
    /// The active scene/primitive ordering does not match the instance.
    #[error("character frame topology does not match the render instance")]
    WrongParts,
    /// An owner removed a render asset/entity before the instance was explicitly destroyed.
    #[error("character render instance is no longer live")]
    Removed,
}

/// An explicitly owned character visual instance, with one stable editable mesh per active part.
/// The root's `Transform` is the authoritative gameplay/world placement; animation only updates
/// the geometry beneath it. Never clone/share these handles across independent animated actors.
/// CPU reference only: repeated vertex uploads are not a crowd/GPU skinning solution.
#[derive(Debug)]
#[must_use = "call destroy to despawn and release owned mesh/texture handles"]
pub struct CharacterRenderInstance {
    identity: Arc<()>,
    root: Entity,
    parts: Vec<(usize, usize, Entity, MeshHandle)>,
    textures: Vec<TextureHandle>,
}

impl CharacterRenderInstance {
    /// Spawn one visual from a complete prepared frame and upload materials once. Pose prep can
    /// run on the compute pool; this upload must run on the renderer owner thread. Authored
    /// tangents are retained; missing tangent frames use the renderer's existing per-pixel fallback
    /// rather than statically splitting the rig topology. Each instance owns and releases its
    /// textures (shared image/material caching for large crowds is future work).
    pub fn spawn(
        world: &mut World,
        assets: &mut RenderAssets,
        model: &CharacterModelData,
        frame: CharacterFrame,
        root: Transform,
        options: &ModelUploadOptions,
    ) -> Result<Self, CharacterRenderError> {
        if !frame.belongs_to(model) {
            return Err(CharacterRenderError::WrongRig);
        }
        let (identity, frame_parts) = frame.into_render_parts();
        let (materials, textures) = upload_materials(model.model(), options, assets);
        let root = world.spawn((root,));
        let mut parts = Vec::with_capacity(frame_parts.len());
        for p in frame_parts {
            let posed = p.posed;
            let mesh = assets.add_mesh_with(
                posed.mesh,
                MeshExtras::new()
                    .with_tangents(posed.extras.tangents)
                    .with_uvs1(posed.extras.uvs1),
            );
            let material = posed
                .material
                .and_then(|i| materials.get(i))
                .cloned()
                .unwrap_or_default();
            let entity = world.spawn((Transform::IDENTITY, Parent(root), Mesh3d(mesh), material));
            parts.push((p.node, p.primitive, entity, mesh));
        }
        Ok(Self {
            identity,
            root,
            parts,
            textures,
        })
    }

    /// Existing gameplay/root entity. Set its Transform with ordinary ECS operations.
    pub fn root(&self) -> Entity {
        self.root
    }

    /// Mesh handles remain stable for the entire instance life. Draw passes all see Mesh3d.
    pub fn meshes(&self) -> impl ExactSizeIterator<Item = MeshHandle> + '_ {
        self.parts.iter().map(|p| p.3)
    }

    /// Replace all geometry after checking rig, exact part order and handle/entity liveness.
    /// The frame is consumed to avoid a second copy of the prepared vertex arrays. Submit at most
    /// one newest complete frame per presentation update; an older pending frame should be dropped
    /// by the caller when a newer pose is available. Engine upload occurs on its normal render pass.
    pub fn submit(
        &mut self,
        world: &World,
        assets: &mut RenderAssets,
        frame: CharacterFrame,
    ) -> Result<(), CharacterRenderError> {
        let (identity, parts) = frame.into_render_parts();
        if !Arc::ptr_eq(&identity, &self.identity) {
            return Err(CharacterRenderError::WrongRig);
        }
        if parts.len() != self.parts.len()
            || parts
                .iter()
                .zip(&self.parts)
                .any(|(p, old)| (p.node, p.primitive) != (old.0, old.1))
        {
            return Err(CharacterRenderError::WrongParts);
        }
        if !world.contains(self.root)
            || self
                .parts
                .iter()
                .any(|p| !assets.contains_mesh(p.3) || world.get::<&Mesh3d>(p.2).map_or(true, |m| m.0 != p.3))
        {
            return Err(CharacterRenderError::Removed);
        }
        for (part, old) in parts.into_iter().zip(&self.parts) {
            let posed = part.posed;
            // Every live handle was validated under exclusive RenderAssets ownership above.
            if !assets.update_mesh_with(
                old.3,
                posed.mesh,
                MeshExtras::new()
                    .with_tangents(posed.extras.tangents)
                    .with_uvs1(posed.extras.uvs1),
            ) {
                return Err(CharacterRenderError::Removed);
            }
        }
        Ok(())
    }

    /// Explicitly release owned entities, meshes and textures, including after external removal.
    /// Do not bind these private mesh/material resources to unrelated entities.
    pub fn destroy(self, world: &mut World, assets: &mut RenderAssets) {
        for (_, _, entity, mesh) in self.parts {
            let _ = world.despawn(entity);
            assets.remove_mesh(mesh);
        }
        let _ = world.despawn(self.root);
        for texture in self.textures {
            assets.remove_texture(texture);
        }
    }
}
