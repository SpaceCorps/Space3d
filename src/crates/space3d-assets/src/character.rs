//! Opt-in character import and reference CPU skinning. The ordinary static glTF loader remains
//! compatible. This path retains a rig and TRS clips, or rejects unsupported animated data.
//! It does not claim GPU skinning, facial morphs, automatic retargeting or a production crowd renderer.

mod animator;
pub use animator::CharacterAnimator;
mod runtime;
pub use runtime::{CharacterFrame, CharacterFrameBudget, CharacterFramePart};

use crate::{
    AssetError, AssetLoader, LoadContext, ModelData, PrimitiveExtras,
    loaders::{
        GltfLoader,
        gltf::{decode_buffers, decode_static},
    },
};
use glam::{Mat3, Mat4, Quat, Vec3};
use gltf::{
    Gltf,
    animation::{Interpolation, Property, util::ReadOutputs},
    mesh::{Mode, Semantic},
};
use space3d_core::{MeshData, Transform};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

/// Bounds on the opt-in character importer, before allocating the derived rig.
const MAX_NODES: usize = 4096;
const MAX_JOINTS: usize = 1024;
const MAX_VERTICES: usize = 2_000_000;
const MAX_PRIMITIVES: usize = 8192;
const MAX_INDICES: usize = 12_000_000;
const MAX_SCENES: usize = 256;
const MAX_CLIPS: usize = 256;
const MAX_SKINS: usize = 256;
const MAX_KEYS: usize = 2_000_000;
const EPS: f32 = 1e-8;

/// An invalid or unsupported authored rig, animation or pose. Errors deliberately never
/// substitute a static mesh for a requested character.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct CharacterError(String);

fn invalid(message: impl Into<String>) -> CharacterError {
    CharacterError(message.into())
}

type Result<T> = std::result::Result<T, CharacterError>;

/// Typed glTF/GLB loader; supports external buffer/image resolution via the existing AssetServer.
/// Requests for ModelData remain static. Request CharacterModelData explicitly to preserve the rig.
#[derive(Clone, Copy, Debug)]
pub struct CharacterGltfLoader {
    /// Decode PBR images through the existing material pipeline.
    pub load_images: bool,
}

impl Default for CharacterGltfLoader {
    fn default() -> Self {
        Self { load_images: true }
    }
}

impl AssetLoader for CharacterGltfLoader {
    type Asset = CharacterModelData;

    fn extensions(&self) -> &[&str] {
        &["gltf", "glb"]
    }

    fn dependencies(&self, bytes: &[u8], ctx: &LoadContext) -> std::result::Result<Vec<String>, AssetError> {
        GltfLoader {
            load_images: self.load_images,
        }
        .dependencies(bytes, ctx)
    }

    fn load(&self, bytes: &[u8], ctx: &LoadContext) -> std::result::Result<CharacterModelData, AssetError> {
        load_character_gltf(bytes, ctx, self.load_images)
    }
}

/// A skin's palette in the exact glTF joint order. Node indices address the retained ModelData.
#[derive(Clone, Debug)]
pub struct CharacterSkin {
    /// Optional authored skeleton root.
    pub skeleton: Option<usize>,
    /// Node index per palette entry.
    pub joints: Vec<usize>,
    /// Inverse bind matrix per palette entry, in the same order as joints.
    pub inverse_bind: Vec<Mat4>,
}

/// A vertex's validated joint influences. JOINTS_0/WEIGHTS_0 and optional pair 1 are retained;
/// integer normalized weights are converted and renormalized once at import.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VertexInfluences {
    /// Indices into the skin palette, not document node indices.
    pub joints: [u16; 8],
    /// Normalized nonnegative weights. Unused slots have zero weight.
    pub weights: [f32; 8],
}

/// Clip playback policy; no independent simulation clock or root motion is created.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayMode {
    /// Clamp outside authored duration.
    Clamp,
    /// Wrap within authored duration.
    Loop,
}

#[derive(Clone, Debug)]
enum Values {
    Translation(Vec<Vec3>),
    Rotation(Vec<Quat>),
    Scale(Vec<Vec3>),
}

#[derive(Clone, Debug)]
struct Channel {
    node: usize,
    step: bool,
    times: Vec<f32>,
    values: Values,
}

/// An immutable clip with per-node local TRS channels.
#[derive(Clone, Debug)]
pub struct CharacterClip {
    name: Option<String>,
    duration: f32,
    channels: Vec<Channel>,
}

impl CharacterClip {
    /// Authored animation name, if present.
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// Maximum authored timestamp in seconds.
    pub fn duration(&self) -> f32 {
        self.duration
    }
}

/// Local node transforms. Use CharacterModelData to sample or blend poses on its own rig.
#[derive(Clone, Debug)]
pub struct CharacterPose {
    rig_identity: Arc<()>,
    local: Vec<Transform>,
}

impl CharacterPose {
    /// One transform per retained node.
    pub fn local(&self) -> &[Transform] {
        &self.local
    }
}

/// Existing render-ready mesh geometry and extras with deformed positions/normals/tangents.
/// Geometry remains in mesh-node local space; apply model_from_mesh exactly once when rendering.
#[derive(Clone, Debug)]
pub struct PosedPrimitive {
    /// Existing engine vertex/index data.
    pub mesh: MeshData,
    /// Existing tangent and UV1 stream (if authored).
    pub extras: PrimitiveExtras,
    /// Existing PBR material index.
    pub material: Option<usize>,
    /// Model-space transform of the mesh node. The same geometry + transform must be used
    /// in depth, shadow, forward and picking passes.
    pub model_from_mesh: Mat4,
}

/// A topology-preserving, opt-in companion asset. The base ModelData is immutable here to
/// prevent static mesh edit/decimation from silently breaking its associated influence streams.
#[derive(Clone, Debug)]
pub struct CharacterModelData {
    rig_identity: Arc<()>,
    model: ModelData,
    skins: Vec<CharacterSkin>,
    node_skins: Vec<Option<usize>>,
    mesh_influences: Vec<Vec<Option<Vec<VertexInfluences>>>>,
    clips: Vec<CharacterClip>,
    parent_first: Vec<usize>,
}

fn finite_transform(t: &Transform) -> bool {
    t.translation.is_finite()
        && t.scale.is_finite()
        && t.rotation.is_finite()
        && t.rotation.length_squared().is_finite()
        && t.rotation.length_squared() > EPS
}

fn valid_inverse(m: Mat4) -> bool {
    m.is_finite() && m.determinant().is_finite() && m.determinant().abs() > EPS
}

fn validate_hierarchy(model: &ModelData) -> Result<Vec<usize>> {
    let n = model.nodes.len();
    let mut visited = vec![false; n];
    let mut parents = vec![None; n];
    for (i, node) in model.nodes.iter().enumerate() {
        if !finite_transform(&node.transform) {
            return Err(invalid(format!("node {i}: invalid local transform")));
        }
        for &child in &node.children {
            if child >= n || child == i || parents[child].replace(i).is_some() {
                return Err(invalid(format!("node {i}: invalid or multiple-parent child {child}")));
            }
        }
    }
    for (i, node) in model.nodes.iter().enumerate() {
        if node.parent != parents[i] {
            return Err(invalid(format!("node {i}: parent mismatch")));
        }
    }
    let mut order = Vec::with_capacity(n);
    let mut stack: Vec<_> = (0..n).rev().filter(|&i| parents[i].is_none()).collect();
    while let Some(i) = stack.pop() {
        if std::mem::replace(&mut visited[i], true) {
            return Err(invalid("cyclic node hierarchy"));
        }
        order.push(i);
        stack.extend(model.nodes[i].children.iter().rev().copied());
    }
    if order.len() != n {
        return Err(invalid("cyclic or disconnected-from-root node hierarchy"));
    }
    Ok(order)
}

fn ancestor(model: &ModelData, root: usize, mut node: usize) -> bool {
    loop {
        if node == root {
            return true;
        }
        let Some(p) = model.nodes[node].parent else {
            return false;
        };
        node = p;
    }
}

fn nearest_joint_parent(model: &ModelData, joints: &BTreeSet<usize>, node: usize) -> Option<usize> {
    let mut p = model.nodes[node].parent;
    while let Some(i) = p {
        if joints.contains(&i) {
            return Some(i);
        }
        p = model.nodes[i].parent;
    }
    None
}

impl CharacterModelData {
    /// Existing immutable mesh/PBR/texture/hierarchy asset.
    pub fn model(&self) -> &ModelData {
        &self.model
    }

    /// All authored skin palettes.
    pub fn skins(&self) -> &[CharacterSkin] {
        &self.skins
    }

    /// Skin index for the given mesh node, if skinned.
    pub fn skin_for_node(&self, node: usize) -> Option<usize> {
        self.node_skins.get(node).copied().flatten()
    }

    /// Exact imported normalized per-vertex stream, indexed by source mesh and retained primitive.
    pub fn influences(&self, mesh: usize, primitive: usize) -> Option<&[VertexInfluences]> {
        self.mesh_influences.get(mesh)?.get(primitive)?.as_deref()
    }

    /// Authored animation clips in document order.
    pub fn clips(&self) -> &[CharacterClip] {
        &self.clips
    }

    /// Authored rest pose (not necessarily an animation frame).
    pub fn rest_pose(&self) -> CharacterPose {
        CharacterPose {
            rig_identity: self.rig_identity.clone(),
            local: self.model.nodes.iter().map(|n| n.transform).collect(),
        }
    }

    fn validate_pose(&self, pose: &CharacterPose) -> Result<()> {
        if !Arc::ptr_eq(&self.rig_identity, &pose.rig_identity)
            || pose.local.len() != self.model.nodes.len()
            || pose.local.iter().any(|t| !finite_transform(t))
        {
            return Err(invalid("pose does not match rig or has invalid transforms"));
        }
        Ok(())
    }

    /// Sample authored STEP or LINEAR local TRS channels. A missing channel preserves rest values.
    /// LINEAR rotations use shortest-hemisphere normalized slerp; no world movement is inferred.
    pub fn sample(&self, clip: usize, seconds: f64, mode: PlayMode) -> Result<CharacterPose> {
        if !seconds.is_finite() {
            return Err(invalid("non-finite sample time"));
        }
        let clip = self.clips.get(clip).ok_or_else(|| invalid("unknown clip"))?;
        let duration = f64::from(clip.duration);
        let t = match mode {
            PlayMode::Loop if duration > 0.0 => seconds.rem_euclid(duration),
            _ => seconds.clamp(0.0, duration),
        } as f32;
        let mut pose = self.rest_pose();
        for channel in &clip.channels {
            let (lo, hi, a) = sample_interval(&channel.times, channel.step, t);
            let dst = &mut pose.local[channel.node];
            match &channel.values {
                Values::Translation(v) => dst.translation = v[lo].lerp(v[hi], a),
                Values::Rotation(v) => dst.rotation = rotation_lerp(v[lo], v[hi], a),
                Values::Scale(v) => dst.scale = v[lo].lerp(v[hi], a),
            }
        }
        self.validate_pose(&pose)?;
        Ok(pose)
    }

    /// Presentation sampling from an external authoritative fixed-step clock. For a 20 Hz
    /// simulation use tick_rate=20; alpha=0 is the exact authoritative tick, alpha in [0,1]
    /// can sample the next presentation interval. No mutable clock or simulator state.
    pub fn sample_fixed(
        &self,
        clip: usize,
        tick: u64,
        tick_rate: u32,
        alpha: f32,
        mode: PlayMode,
    ) -> Result<CharacterPose> {
        if tick_rate == 0 || !alpha.is_finite() || !(0.0..=1.0).contains(&alpha) {
            return Err(invalid("invalid fixed sample time"));
        }
        self.sample(clip, (tick as f64 + f64::from(alpha)) / f64::from(tick_rate), mode)
    }

    /// Blend two local poses before parent propagation. Translation/scale lerp and normalized
    /// shortest-path quaternion slerp avoid a snapped mesh-frame or interpolated-matrix rotation.
    pub fn blend(&self, a: &CharacterPose, b: &CharacterPose, alpha: f32) -> Result<CharacterPose> {
        self.validate_pose(a)?;
        self.validate_pose(b)?;
        if !alpha.is_finite() || !(0.0..=1.0).contains(&alpha) {
            return Err(invalid("invalid pose blend weight"));
        }
        let pose = CharacterPose {
            rig_identity: self.rig_identity.clone(),
            local: a
                .local
                .iter()
                .zip(&b.local)
                .map(|(a, b)| Transform {
                    translation: a.translation.lerp(b.translation, alpha),
                    rotation: rotation_lerp(a.rotation, b.rotation, alpha),
                    scale: a.scale.lerp(b.scale, alpha),
                })
                .collect(),
        };
        self.validate_pose(&pose)?;
        Ok(pose)
    }

    /// Model-space node matrices from parent-first local TRS transforms.
    pub fn global_pose(&self, pose: &CharacterPose) -> Result<Vec<Mat4>> {
        self.validate_pose(pose)?;
        let mut global = vec![Mat4::IDENTITY; self.model.nodes.len()];
        for &i in &self.parent_first {
            let t = pose.local[i].matrix();
            global[i] = self.model.nodes[i].parent.map_or(t, |p| global[p] * t);
            if !global[i].is_finite() {
                return Err(invalid("non-finite global pose"));
            }
        }
        Ok(global)
    }

    /// Skin palette in mesh-node local space. The caller applies the mesh node's model-space
    /// matrix once, avoiding duplicated mesh transforms: inv(meshGlobal)*jointGlobal*inverseBind.
    pub fn skin_palette(&self, node: usize, pose: &CharacterPose) -> Result<Vec<Mat4>> {
        let global = self.global_pose(pose)?;
        self.palette_from_global(node, &global)
    }

    fn palette_from_global(&self, node: usize, global: &[Mat4]) -> Result<Vec<Mat4>> {
        let index = self
            .skin_for_node(node)
            .ok_or_else(|| invalid("mesh node is not skinned"))?;
        let skin = &self.skins[index];
        let mesh_global = global[node];
        if !valid_inverse(mesh_global) {
            return Err(invalid("singular skinned mesh transform"));
        }
        let inv_mesh = mesh_global.inverse();
        skin.joints
            .iter()
            .zip(&skin.inverse_bind)
            .map(|(&j, bind)| {
                let m = inv_mesh * global[j] * *bind;
                if m.is_finite() {
                    Ok(m)
                } else {
                    Err(invalid("non-finite joint palette"))
                }
            })
            .collect()
    }

    /// CPU reference deformation into the existing mesh/material path. This allocates a mesh
    /// per call for diagnostics and authoring; production crowds should use shared GPU palette
    /// storage and a stable mesh handle instead. Skinned normal/tangent transforms use the
    /// inverse transpose/linear blend respectively and are re-orthogonalized.
    pub fn posed_primitive(&self, node: usize, primitive: usize, pose: &CharacterPose) -> Result<PosedPrimitive> {
        let global = self.global_pose(pose)?;
        self.posed_primitive_from_global(node, primitive, &global)
    }

    fn posed_primitive_from_global(&self, node: usize, primitive: usize, global: &[Mat4]) -> Result<PosedPrimitive> {
        let mesh_index = self
            .model
            .nodes
            .get(node)
            .and_then(|n| n.mesh)
            .ok_or_else(|| invalid("node has no mesh"))?;
        let model_mesh = &self.model.meshes[mesh_index];
        let p = model_mesh
            .primitives
            .get(primitive)
            .ok_or_else(|| invalid("unknown primitive"))?;
        let mut out = PosedPrimitive {
            mesh: p.mesh.clone(),
            extras: model_mesh.primitive_extras(primitive).unwrap_or_default(),
            material: p.material,
            model_from_mesh: global[node],
        };
        if self.skin_for_node(node).is_none() {
            return Ok(out);
        }
        let weights = self
            .influences(mesh_index, primitive)
            .ok_or_else(|| invalid("missing skin influences"))?;
        let palette = self.palette_from_global(node, global)?;
        for (i, weights) in weights.iter().enumerate() {
            let mut m = Mat4::ZERO;
            for (&j, &w) in weights.joints.iter().zip(&weights.weights) {
                if w > 0.0 {
                    m += palette[usize::from(j)] * w;
                }
            }
            let linear = Mat3::from_mat4(m);
            let det = linear.determinant();
            if !det.is_finite() || det.abs() <= EPS {
                return Err(invalid(format!("vertex {i}: singular blended skin matrix")));
            }
            let pos = m.transform_point3(Vec3::from_array(out.mesh.positions[i]));
            let normal = (linear.inverse().transpose() * Vec3::from_array(out.mesh.normals[i]))
                .try_normalize()
                .ok_or_else(|| invalid("invalid posed normal"))?;
            if !pos.is_finite() || !normal.is_finite() {
                return Err(invalid("non-finite posed vertex"));
            }
            out.mesh.positions[i] = pos.to_array();
            out.mesh.normals[i] = normal.to_array();
            if let Some(t) = out.extras.tangents.get_mut(i) {
                let v = linear * Vec3::new(t[0], t[1], t[2]);
                let tangent = (v - normal * v.dot(normal))
                    .try_normalize()
                    .ok_or_else(|| invalid("invalid posed tangent"))?;
                *t = [tangent.x, tangent.y, tangent.z, t[3] * det.signum()];
            }
        }
        Ok(out)
    }

    /// Validate a strict one-to-one name mapping between two authored skins, checking nearest
    /// joint ancestry (including non-joint intermediary nodes). Returned pairs are document node
    /// IDs, not palette indices. This is a preflight for artist-authored retarget profiles or
    /// rigged LODs, NOT an automatic retargeter (rest-axis/length corrections remain author data).
    pub fn validate_named_joint_map(
        &self,
        source_skin: usize,
        target: &Self,
        target_skin: usize,
    ) -> Result<Vec<(usize, usize)>> {
        let a = self
            .skins
            .get(source_skin)
            .ok_or_else(|| invalid("unknown source skin"))?;
        let b = target
            .skins
            .get(target_skin)
            .ok_or_else(|| invalid("unknown target skin"))?;
        let unique = |model: &ModelData, skin: &CharacterSkin| -> Result<BTreeMap<String, usize>> {
            let mut map = BTreeMap::new();
            for &i in &skin.joints {
                let name = model.nodes[i]
                    .name
                    .as_ref()
                    .filter(|n| !n.is_empty())
                    .ok_or_else(|| invalid("unnamed retarget joint"))?;
                if map.insert(name.clone(), i).is_some() {
                    return Err(invalid(format!("duplicate retarget joint '{name}'")));
                }
            }
            Ok(map)
        };
        let source_names = unique(&self.model, a)?;
        let target_names = unique(&target.model, b)?;
        if source_names.keys().ne(target_names.keys()) {
            return Err(invalid("retarget joint names differ"));
        }
        let source_set = a.joints.iter().copied().collect();
        let target_set = b.joints.iter().copied().collect();
        let pairs: Vec<_> = a
            .joints
            .iter()
            .map(|&i| (i, target_names[self.model.nodes[i].name.as_ref().unwrap()]))
            .collect();
        let by_source: BTreeMap<_, _> = pairs.iter().copied().collect();
        for &(src, dst) in &pairs {
            let expected = nearest_joint_parent(&self.model, &source_set, src).map(|p| by_source[&p]);
            if expected != nearest_joint_parent(&target.model, &target_set, dst) {
                return Err(invalid("retarget joint hierarchy differs"));
            }
        }
        Ok(pairs)
    }
}

fn rotation_lerp(a: Quat, b: Quat, t: f32) -> Quat {
    let a = a.normalize();
    let b = b.normalize();
    a.slerp(if a.dot(b) < 0.0 { -b } else { b }, t).normalize()
}

fn sample_interval(times: &[f32], step: bool, t: f32) -> (usize, usize, f32) {
    let hi = times.partition_point(|&v| v <= t);
    if hi == 0 {
        return (0, 0, 0.0);
    }
    let lo = hi - 1;
    if hi >= times.len() || step {
        return (lo, lo, 0.0);
    }
    (lo, hi, ((t - times[lo]) / (times[hi] - times[lo])).clamp(0.0, 1.0))
}

// Character path only: the static loader intentionally tolerates missing attributes;
// here a *declared* unreadable stream would silently alter topology/skin alignment.
// Validate exact dense accessor span relative to its view before constructing any reader.
fn validate_dense_accessor(a: &gltf::Accessor<'_>) -> Result<()> {
    if a.sparse().is_some() {
        return Err(invalid(format!(
            "accessor {}: sparse character accessor unsupported",
            a.index()
        )));
    }
    let view = a
        .view()
        .ok_or_else(|| invalid(format!("accessor {}: missing buffer view", a.index())))?;
    let size = a.size();
    let stride = view.stride().unwrap_or(size);
    if size == 0 || stride < size || a.count() == 0 {
        return Err(invalid(format!(
            "accessor {}: invalid element count or stride",
            a.index()
        )));
    }
    let end = (a.count() - 1)
        .checked_mul(stride)
        .and_then(|len| a.offset().checked_add(len))
        .and_then(|end| end.checked_add(size));
    if end.is_none_or(|end| end > view.length()) {
        return Err(invalid(format!("accessor {}: byte span out of buffer view", a.index())));
    }
    Ok(())
}

fn float_or_normalized_unsigned(a: &gltf::Accessor<'_>) -> bool {
    use gltf::accessor::DataType;
    match a.data_type() {
        DataType::F32 => !a.normalized(),
        DataType::U8 | DataType::U16 => a.normalized(),
        _ => false,
    }
}

fn validate_attribute_format(semantic: &Semantic, a: &gltf::Accessor<'_>) -> Result<()> {
    use gltf::accessor::{DataType, Dimensions};
    let float = a.data_type() == DataType::F32 && !a.normalized();
    let valid = match semantic {
        Semantic::Positions | Semantic::Normals => float && a.dimensions() == Dimensions::Vec3,
        Semantic::Tangents => float && a.dimensions() == Dimensions::Vec4,
        Semantic::TexCoords(n) => *n <= 1 && float_or_normalized_unsigned(a) && a.dimensions() == Dimensions::Vec2,
        Semantic::Colors(n) => {
            *n == 0 && float_or_normalized_unsigned(a) && matches!(a.dimensions(), Dimensions::Vec3 | Dimensions::Vec4)
        }
        Semantic::Joints(n) => {
            *n <= 1
                && !a.normalized()
                && matches!(a.data_type(), DataType::U8 | DataType::U16)
                && a.dimensions() == Dimensions::Vec4
        }
        Semantic::Weights(n) => *n <= 1 && float_or_normalized_unsigned(a) && a.dimensions() == Dimensions::Vec4,
        #[allow(unreachable_patterns)]
        _ => false,
    };
    if valid {
        Ok(())
    } else {
        Err(invalid(format!("unsupported character attribute format {semantic:?}")))
    }
}

fn validate_animation_formats(channel: &gltf::animation::Channel<'_>) -> Result<()> {
    use gltf::accessor::{DataType, Dimensions};
    let sampler = channel.sampler();
    let a = sampler.input();
    let b = sampler.output();
    if a.data_type() != DataType::F32 || a.dimensions() != Dimensions::Scalar || a.normalized() {
        return Err(invalid("animation input must be float SCALAR"));
    }
    let valid = match channel.target().property() {
        Property::Translation | Property::Scale => {
            b.data_type() == DataType::F32 && b.dimensions() == Dimensions::Vec3 && !b.normalized()
        }
        Property::Rotation => {
            b.dimensions() == Dimensions::Vec4
                && match b.data_type() {
                    DataType::F32 => !b.normalized(),
                    DataType::I8 | DataType::I16 | DataType::U8 | DataType::U16 => b.normalized(),
                    _ => false,
                }
        }
        Property::MorphTargetWeights => return Err(invalid("animated morph weights unsupported")),
    };
    if valid {
        Ok(())
    } else {
        Err(invalid("unsupported animation output accessor format"))
    }
}
fn preflight_geometry(doc: &gltf::Document, buffers: &[std::borrow::Cow<'_, [u8]>]) -> Result<()> {
    if doc.extensions_used().any(|e| e == "KHR_mesh_quantization") {
        return Err(invalid("KHR_mesh_quantization unsupported by character loader"));
    }
    let get = |b: gltf::Buffer<'_>| buffers.get(b.index()).map(|x| &x[..]);
    let mut total_indices = 0usize;
    let mut total_primitives = 0usize;
    for mesh in doc.meshes() {
        for p in mesh.primitives() {
            total_primitives += 1;
            if total_primitives > MAX_PRIMITIVES {
                return Err(invalid("character primitive budget exceeded"));
            }
            let n = p
                .get(&Semantic::Positions)
                .ok_or_else(|| invalid("missing POSITION"))?
                .count();
            for (semantic, a) in p.attributes() {
                validate_dense_accessor(&a)?;
                validate_attribute_format(&semantic, &a)?;
                if a.count() != n {
                    return Err(invalid(format!(
                        "character attribute {semantic:?} count does not match POSITION"
                    )));
                }
                if matches!(semantic,Semantic::TexCoords(set) if set>1)
                    || matches!(semantic,Semantic::Colors(set) if set>0)
                {
                    return Err(invalid(
                        "character primitive uses unsupported additional UV or color stream",
                    ));
                }
            }
            if let Some(a) = p.indices() {
                use gltf::accessor::{DataType, Dimensions};
                if !matches!(a.data_type(), DataType::U8 | DataType::U16 | DataType::U32)
                    || a.dimensions() != Dimensions::Scalar
                    || a.normalized()
                {
                    return Err(invalid("unsupported declared indices accessor format"));
                }
                validate_dense_accessor(&a)?;
            }
            let count = p.indices().map_or(n, |a| a.count());
            let triangles = match p.mode() {
                Mode::Triangles if count >= 3 && count % 3 == 0 => count,
                Mode::TriangleStrip | Mode::TriangleFan if count >= 3 => (count - 2)
                    .checked_mul(3)
                    .ok_or_else(|| invalid("character index count overflow"))?,
                _ => return Err(invalid("character primitive invalid triangle topology")),
            };
            total_indices = total_indices
                .checked_add(triangles)
                .ok_or_else(|| invalid("character index count overflow"))?;
            if total_indices > MAX_INDICES {
                return Err(invalid("character index budget exceeded"));
            }
            let reader = p.reader(get);
            let positions = reader
                .read_positions()
                .ok_or_else(|| invalid("declared POSITION unreadable"))?;
            if positions.len() != n || positions.into_iter().any(|v| !Vec3::from_array(v).is_finite()) {
                return Err(invalid("invalid POSITION stream"));
            }
            if p.get(&Semantic::Normals).is_some() {
                let v = reader
                    .read_normals()
                    .ok_or_else(|| invalid("declared NORMAL unreadable"))?;
                if v.len() != n
                    || v.into_iter().any(|v| {
                        let v = Vec3::from_array(v);
                        !v.is_finite() || v.length_squared() <= EPS
                    })
                {
                    return Err(invalid("invalid NORMAL stream"));
                }
            }
            if p.get(&Semantic::Tangents).is_some() {
                let v = reader
                    .read_tangents()
                    .ok_or_else(|| invalid("declared TANGENT unreadable"))?;
                if v.len() != n
                    || v.into_iter().any(|v| {
                        v.iter().any(|f| !f.is_finite())
                            || Vec3::new(v[0], v[1], v[2]).length_squared() <= EPS
                            || (v[3].abs() - 1.0).abs() > 1e-4
                    })
                {
                    return Err(invalid("invalid TANGENT stream"));
                }
            }
            for set in 0..=1 {
                if p.get(&Semantic::TexCoords(set)).is_some() {
                    let v = reader
                        .read_tex_coords(set)
                        .ok_or_else(|| invalid("declared TEXCOORD unreadable"))?
                        .into_f32();
                    if v.len() != n || v.into_iter().any(|v| v.iter().any(|f| !f.is_finite())) {
                        return Err(invalid("invalid TEXCOORD stream"));
                    }
                }
            }
            if p.get(&Semantic::Colors(0)).is_some() {
                let v = reader
                    .read_colors(0)
                    .ok_or_else(|| invalid("declared COLOR unreadable"))?
                    .into_rgba_f32();
                if v.len() != n || v.into_iter().any(|v| v.iter().any(|f| !f.is_finite())) {
                    return Err(invalid("invalid COLOR stream"));
                }
            }
            if p.indices().is_some() {
                let v = reader
                    .read_indices()
                    .ok_or_else(|| invalid("declared indices unreadable"))?
                    .into_u32();
                if v.len() != count || v.into_iter().any(|i| i as usize >= n) {
                    return Err(invalid("invalid declared index stream"));
                }
            }
        }
    }
    for skin in doc.skins() {
        if let Some(a) = skin.inverse_bind_matrices() {
            use gltf::accessor::{DataType, Dimensions};
            if a.data_type() != DataType::F32 || a.dimensions() != Dimensions::Mat4 || a.normalized() {
                return Err(invalid("inverse bind accessor must be float MAT4"));
            }
            validate_dense_accessor(&a)?;
        }
    }
    for anim in doc.animations() {
        for channel in anim.channels() {
            validate_dense_accessor(&channel.sampler().input())?;
            validate_dense_accessor(&channel.sampler().output())?;
            validate_animation_formats(&channel)?;
        }
    }
    // A matrix must round-trip to the local TRS representation we retain; never let a
    // shear or invalid rest rotation silently become a different character rig.
    for node in doc.nodes() {
        let authored = Mat4::from_cols_array_2d(&node.transform().matrix());
        let (t, q, s) = node.transform().decomposed();
        let q = Quat::from_array(q);
        if !q.is_finite() || (q.length_squared() - 1.0).abs() > 1e-3 {
            return Err(invalid("invalid authored rest quaternion"));
        }
        let rebuilt = Mat4::from_scale_rotation_translation(Vec3::from_array(s), q, Vec3::from_array(t));
        if !authored.is_finite()
            || !rebuilt.is_finite()
            || authored
                .to_cols_array()
                .iter()
                .zip(rebuilt.to_cols_array())
                .any(|(&a, b)| (a - b).abs() > 1e-4 * (1.0 + a.abs().max(b.abs())))
        {
            return Err(invalid("authored node matrix does not preserve local TRS"));
        }
    }
    Ok(())
}
/// Decode an authored glTF/GLB using the same dependency/texture path as ModelData,
/// while retaining and validating actual skinning/animation. Unsupported character features
/// (morph targets, cubic spline channels, sparse rig streams, >8 influences) return a diagnostic.
pub fn load_character_gltf(
    bytes: &[u8],
    ctx: &LoadContext,
    load_images: bool,
) -> std::result::Result<CharacterModelData, AssetError> {
    let gltf = Gltf::from_slice(bytes).map_err(|e| AssetError::decode(ctx.path(), e))?;
    let doc = &gltf.document;
    let err = |e: CharacterError| AssetError::decode(ctx.path(), e);
    if doc.nodes().count() > MAX_NODES
        || doc.animations().count() > MAX_CLIPS
        || doc.skins().count() > MAX_SKINS
        || doc.scenes().count() > MAX_SCENES
    {
        return Err(err(invalid("character node/clip/skin budget exceeded")));
    }
    let mut vertices = 0usize;
    for mesh in doc.meshes() {
        if mesh.weights().is_some() {
            return Err(err(invalid(
                "morph weights are not supported by this character loader yet",
            )));
        }
        for p in mesh.primitives() {
            if p.morph_targets().count() != 0 {
                return Err(err(invalid(
                    "morph targets are not supported by this character loader yet",
                )));
            }
            if !matches!(p.mode(), Mode::Triangles | Mode::TriangleStrip | Mode::TriangleFan) {
                return Err(err(invalid("character primitive must be triangle geometry")));
            }
            let n = p
                .get(&Semantic::Positions)
                .ok_or_else(|| err(invalid("character primitive has no POSITION")))?
                .count();
            vertices = vertices
                .checked_add(n)
                .ok_or_else(|| err(invalid("character vertex budget overflow")))?;
            if vertices > MAX_VERTICES {
                return Err(err(invalid("character vertex budget exceeded")));
            }
        }
    }
    for node in doc.nodes() {
        if node.weights().is_some() {
            return Err(err(invalid("node morph weights are not supported yet")));
        }
    }
    let buffers = decode_buffers(&gltf, ctx)?;
    // The existing static decoder assumes valid buffer views. Check the actual binary lengths
    // before sharing those views with the character importer, including malformed GLB/URI data.
    for view in doc.views() {
        let data = buffers
            .get(view.buffer().index())
            .ok_or_else(|| err(invalid("unknown character buffer")))?;
        if view
            .offset()
            .checked_add(view.length())
            .is_none_or(|end| end > data.len())
        {
            return Err(err(invalid("character buffer view out of bounds")));
        }
    }
    preflight_geometry(doc, &buffers).map_err(err)?;
    let model = decode_static(&gltf, &buffers, ctx, load_images)?;
    decode_character(&gltf, &buffers, model).map_err(err)
}

fn decode_character(
    gltf: &Gltf,
    buffers: &[std::borrow::Cow<'_, [u8]>],
    model: ModelData,
) -> Result<CharacterModelData> {
    let doc = &gltf.document;
    let data = |b: gltf::Buffer<'_>| buffers.get(b.index()).map(|d| &d[..]);
    let parent_first = validate_hierarchy(&model)?;
    let mut skins = Vec::new();
    for skin in doc.skins() {
        let joints: Vec<_> = skin.joints().map(|j| j.index()).collect();
        if joints.is_empty()
            || joints.len() > MAX_JOINTS
            || joints.iter().copied().collect::<BTreeSet<_>>().len() != joints.len()
        {
            return Err(invalid("empty, duplicate or oversized skin joint palette"));
        }
        let root_of = |mut j: usize| {
            while let Some(p) = model.nodes[j].parent {
                j = p;
            }
            j
        };
        let common_tree = root_of(joints[0]);
        if joints.iter().any(|&j| root_of(j) != common_tree) {
            return Err(invalid("skin joints do not share a common hierarchy root"));
        }
        let skeleton = skin.skeleton().map(|n| n.index());
        if let Some(root) = skeleton
            && joints.iter().any(|&j| !ancestor(&model, root, j))
        {
            return Err(invalid("skin skeleton root is not ancestor of all joints"));
        }
        let inverse_bind = if let Some(accessor) = skin.inverse_bind_matrices() {
            if accessor.count() < joints.len() || accessor.count() > MAX_JOINTS {
                return Err(invalid("invalid inverse bind matrix count"));
            }
            if accessor.sparse().is_some() {
                return Err(invalid("sparse inverse bind matrices unsupported"));
            }
            skin.reader(data)
                .read_inverse_bind_matrices()
                .ok_or_else(|| invalid("unreadable inverse bind matrices"))?
                .take(joints.len())
                .map(|m| Mat4::from_cols_array_2d(&m))
                .collect()
        } else {
            vec![Mat4::IDENTITY; joints.len()]
        };
        if inverse_bind.len() != joints.len()
            || inverse_bind.iter().any(|m| {
                !valid_inverse(*m)
                    || m.x_axis.w.abs() > EPS
                    || m.y_axis.w.abs() > EPS
                    || m.z_axis.w.abs() > EPS
                    || (m.w_axis.w - 1.0).abs() > EPS
            })
        {
            return Err(invalid("inverse bind matrix count mismatch or invalid matrix"));
        }
        skins.push(CharacterSkin {
            skeleton,
            joints,
            inverse_bind,
        });
    }
    if skins.is_empty() {
        return Err(invalid("character document has no skin"));
    }
    let node_skins: Vec<_> = doc.nodes().map(|n| n.skin().map(|s| s.index())).collect();
    let mut mesh_influences = Vec::new();
    for mesh in doc.meshes() {
        if model.meshes[mesh.index()].primitives.len() != mesh.primitives().count() {
            return Err(invalid("character primitive decode lost topology"));
        }
        let mut primitives = Vec::new();
        for (index, p) in mesh.primitives().enumerate() {
            for (semantic, accessor) in p.attributes() {
                if matches!(semantic, Semantic::Joints(n) | Semantic::Weights(n) if n>1) {
                    return Err(invalid("more than eight skin influences unsupported"));
                }
                use gltf::accessor::{DataType, Dimensions};
                match &semantic {
                    Semantic::Joints(_) => {
                        if !matches!(accessor.data_type(), DataType::U8 | DataType::U16)
                            || accessor.dimensions() != Dimensions::Vec4
                            || accessor.normalized()
                        {
                            return Err(invalid("JOINTS must be unnormalized unsigned byte/short VEC4"));
                        }
                    }
                    Semantic::Weights(_) => {
                        let valid = match accessor.data_type() {
                            DataType::U8 | DataType::U16 => accessor.normalized(),
                            DataType::F32 => !accessor.normalized(),
                            _ => false,
                        };
                        if !valid || accessor.dimensions() != Dimensions::Vec4 {
                            return Err(invalid("WEIGHTS must be normalized integer or float VEC4"));
                        }
                    }
                    _ => {}
                }
                if matches!(semantic, Semantic::Joints(_) | Semantic::Weights(_))
                    && accessor.count() != p.get(&Semantic::Positions).unwrap().count()
                {
                    return Err(invalid("skin stream vertex count mismatch"));
                }
                if matches!(semantic, Semantic::Joints(_) | Semantic::Weights(_)) && accessor.sparse().is_some() {
                    return Err(invalid("sparse skin accessor unsupported"));
                }
            }
            let reader = p.reader(data);
            let mut pairs = Vec::new();
            for set in 0..=1 {
                let j = reader.read_joints(set);
                let w = reader.read_weights(set);
                match (j, w) {
                    (None, None) => {
                        if p.get(&Semantic::Joints(set)).is_some() || p.get(&Semantic::Weights(set)).is_some() {
                            return Err(invalid("unreadable skin accessor"));
                        }
                    }
                    (Some(j), Some(w)) => {
                        pairs.push((set, j.into_u16().collect::<Vec<_>>(), w.into_f32().collect::<Vec<_>>()))
                    }
                    _ => return Err(invalid("unpaired JOINTS/WEIGHTS")),
                }
            }
            if pairs.is_empty() {
                primitives.push(None);
                continue;
            }
            if pairs[0].0 != 0 {
                return Err(invalid("skin influences require set zero"));
            }
            let n = p.get(&Semantic::Positions).unwrap().count();
            let base = &model.meshes[mesh.index()].primitives[index].mesh;
            // Flat-normal generation duplicates vertices. Require authored normals for rigged
            // primitives so all imported streams remain aligned exactly.
            if p.get(&Semantic::Normals).is_none_or(|a| a.count() != n)
                || base.positions.len() != n
                || base.normals.len() != n
            {
                return Err(invalid(
                    "skinned primitive requires matching authored NORMAL and POSITION",
                ));
            }
            if base.positions.iter().any(|p| !Vec3::from_array(*p).is_finite())
                || base
                    .normals
                    .iter()
                    .any(|n| !Vec3::from_array(*n).is_finite() || Vec3::from_array(*n).length_squared() <= EPS)
            {
                return Err(invalid("skinned primitive contains invalid positions or normals"));
            }
            if let Some(tangent) = p.get(&Semantic::Tangents) {
                if tangent.count() != n {
                    return Err(invalid("skinned primitive tangent count mismatch"));
                }
                let tangents = &model.meshes[mesh.index()]
                    .extras
                    .get(index)
                    .ok_or_else(|| invalid("unreadable authored skin tangent"))?
                    .tangents;
                if tangents.len() != n
                    || tangents.iter().any(|t| {
                        let v = Vec3::new(t[0], t[1], t[2]);
                        !v.is_finite()
                            || v.length_squared() <= EPS
                            || !t[3].is_finite()
                            || (t[3].abs() - 1.0).abs() > 1e-4
                    })
                {
                    return Err(invalid("invalid authored skin tangent"));
                }
            }
            let mut rows = vec![
                VertexInfluences {
                    joints: [0; 8],
                    weights: [0.; 8]
                };
                n
            ];
            for (set, j, w) in pairs {
                if j.len() != n || w.len() != n {
                    return Err(invalid("skin stream vertex count mismatch"));
                }
                let offset = set as usize * 4;
                for i in 0..n {
                    rows[i].joints[offset..offset + 4].copy_from_slice(&j[i]);
                    rows[i].weights[offset..offset + 4].copy_from_slice(&w[i]);
                }
            }
            for row in &mut rows {
                if row.weights.iter().any(|&w| !w.is_finite() || !(0.0..=1.0).contains(&w)) {
                    return Err(invalid("invalid skin weight"));
                }
                let mut nonzero = BTreeSet::new();
                for (&joint, &weight) in row.joints.iter().zip(&row.weights) {
                    if weight > 0.0 && !nonzero.insert(joint) {
                        return Err(invalid("duplicate nonzero skin joint influence"));
                    }
                }
                let sum: f32 = row.weights.iter().sum();
                if !sum.is_finite() || sum <= EPS {
                    return Err(invalid("all-zero skin weight"));
                }

                // Permit normal quantization error, but reject grossly malformed weights.
                if (sum - 1.0).abs() > 0.04 {
                    return Err(invalid("skin weights do not sum near one"));
                }
                for w in &mut row.weights {
                    *w /= sum;
                }
            }
            primitives.push(Some(rows));
        }
        mesh_influences.push(primitives);
    }
    for (i, skin) in node_skins.iter().enumerate() {
        let Some(skin) = skin else { continue };
        let m = model.nodes[i].mesh.ok_or_else(|| invalid("skin node without mesh"))?;
        let joints = skins[*skin].joints.len();
        for p in &mesh_influences[m] {
            let rows = p
                .as_ref()
                .ok_or_else(|| invalid("skin node has primitive without influences"))?;
            if rows
                .iter()
                .any(|row| row.joints.iter().any(|&j| usize::from(j) >= joints))
            {
                return Err(invalid("skin palette index out of range"));
            }
        }
    }
    if node_skins.iter().all(Option::is_none) {
        return Err(invalid("no mesh node references skin"));
    }
    let mut clips = Vec::new();
    let mut total_keys = 0usize;
    for animation in doc.animations() {
        let mut channels = Vec::new();
        let mut seen = BTreeSet::new();
        let mut duration = 0.0f32;
        for channel in animation.channels() {
            let sampler = channel.sampler();
            if sampler.input().sparse().is_some() || sampler.output().sparse().is_some() {
                return Err(invalid("sparse animation accessor unsupported"));
            }
            let step = match sampler.interpolation() {
                Interpolation::Step => true,
                Interpolation::Linear => false,
                Interpolation::CubicSpline => {
                    return Err(invalid("CUBICSPLINE animation unsupported; export STEP or LINEAR"));
                }
            };
            let node = channel.target().node().index();
            let property = match channel.target().property() {
                Property::Translation => 0,
                Property::Rotation => 1,
                Property::Scale => 2,
                Property::MorphTargetWeights => return Err(invalid("animated morph weights unsupported")),
            };
            if !seen.insert((node, property)) {
                return Err(invalid("duplicate animation target channel"));
            }
            total_keys = total_keys
                .checked_add(sampler.input().count())
                .ok_or_else(|| invalid("animation key budget overflow"))?;
            if total_keys > MAX_KEYS {
                return Err(invalid("animation key budget exceeded"));
            }
            if sampler.output().count() != sampler.input().count() {
                return Err(invalid("animation input/output count mismatch"));
            }
            let reader = channel.reader(data);
            let times: Vec<f32> = reader
                .read_inputs()
                .ok_or_else(|| invalid("unreadable animation timestamps"))?
                .collect();
            if times.is_empty()
                || times.iter().any(|&t| !t.is_finite() || t < 0.0)
                || times.windows(2).any(|p| p[0] >= p[1])
            {
                return Err(invalid(
                    "animation timestamps must be nonnegative and strictly increasing",
                ));
            }
            duration = duration.max(*times.last().unwrap());
            let check_vec = |v: &[Vec3]| v.len() == times.len() && v.iter().all(|v| v.is_finite());
            let values = match reader
                .read_outputs()
                .ok_or_else(|| invalid("unreadable animation values"))?
            {
                ReadOutputs::Translations(v) => {
                    let v: Vec<_> = v.map(Vec3::from_array).collect();
                    if !check_vec(&v) || property != 0 {
                        return Err(invalid("invalid translation keys"));
                    }
                    Values::Translation(v)
                }
                ReadOutputs::Scales(v) => {
                    let v: Vec<_> = v.map(Vec3::from_array).collect();
                    if !check_vec(&v) || property != 2 {
                        return Err(invalid("invalid scale keys"));
                    }
                    Values::Scale(v)
                }
                ReadOutputs::Rotations(v) => {
                    let mut v: Vec<_> = v.into_f32().map(Quat::from_array).collect();
                    if v.len() != times.len()
                        || property != 1
                        || v.iter().any(|q| {
                            !q.is_finite() || !q.length_squared().is_finite() || (q.length_squared() - 1.0).abs() > 0.02
                        })
                    {
                        return Err(invalid("invalid rotation keys"));
                    }
                    for q in &mut v {
                        *q = q.normalize();
                    }
                    Values::Rotation(v)
                }
                ReadOutputs::MorphTargetWeights(_) => return Err(invalid("animated morph weights unsupported")),
            };
            channels.push(Channel {
                node,
                step,
                times,
                values,
            });
        }
        clips.push(CharacterClip {
            name: animation.name().map(str::to_string),
            duration,
            channels,
        });
    }
    let asset = CharacterModelData {
        rig_identity: Arc::new(()),
        model,
        skins,
        node_skins,
        mesh_influences,
        clips,
        parent_first,
    };
    // Reject invalid bind transforms now rather than silently presenting a static pose.
    let rest = asset.rest_pose();
    let global = asset.global_pose(&rest)?;
    for (i, skin) in asset.node_skins.iter().enumerate() {
        if skin.is_some() {
            asset.palette_from_global(i, &global)?;
        }
    }
    Ok(asset)
}
