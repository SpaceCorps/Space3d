//! Bounded reference CPU frame preparation. All draw passes use one stable model-space mesh.
use super::{CharacterModelData, CharacterPose, EPS, PosedPrimitive, Result, invalid, valid_inverse};
use glam::{Mat3, Vec3};
use std::sync::Arc;

/// Opt-in CPU work budget per visible instance. This path is not a GPU crowd renderer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CharacterFrameBudget {
    /// Total vertices across active mesh *instances*, not unique source meshes.
    pub vertices: usize,
    /// Total indices across active mesh instances.
    pub indices: usize,
    /// Maximum rendered primitive instances.
    pub parts: usize,
}

impl Default for CharacterFrameBudget {
    fn default() -> Self {
        Self {
            vertices: 150_000,
            indices: 900_000,
            parts: 128,
        }
    }
}

/// One posed primitive of the active scene, baked into character-root model space.
#[derive(Debug)]
pub struct CharacterFramePart {
    /// Source glTF node index.
    pub node: usize,
    /// Source primitive index within that node's mesh.
    pub primitive: usize,
    /// Topology-preserving deformed render mesh, with identity model-from-mesh transform.
    pub posed: PosedPrimitive,
}

/// Immutable pose output ready for renderer submission, tied to the exact imported rig.
/// Prepare off the frame on the compute pool for interactive games; submit complete frames.
#[derive(Debug)]
pub struct CharacterFrame {
    rig_identity: Arc<()>,
    parts: Vec<CharacterFramePart>,
}

impl CharacterFrame {
    /// Geometry in deterministic node/primitive order; all parts share a character root.
    pub fn parts(&self) -> &[CharacterFramePart] {
        &self.parts
    }

    #[cfg(feature = "render")]
    pub(crate) fn belongs_to(&self, model: &CharacterModelData) -> bool {
        Arc::ptr_eq(&self.rig_identity, &model.rig_identity)
    }

    #[cfg(feature = "render")]
    pub(crate) fn into_render_parts(self) -> (Arc<()>, Vec<CharacterFramePart>) {
        (self.rig_identity, self.parts)
    }

    /// Check same immutable rig identity, not merely equal names or topology.
    pub fn same_rig(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.rig_identity, &other.rig_identity)
    }
}

impl CharacterModelData {
    /// Prepare all active-scene primitives from one evaluated pose. Work is bounded before any
    /// mesh cloning, including repeated mesh instances. The full affine transform is baked into
    /// model coordinates, retaining nonuniform/sheared hierarchy placement without a lossy TRS
    /// decomposition. No textures are copied per frame. Unskinned animated attachments work too.
    pub fn prepare_frame(&self, pose: &CharacterPose, budget: CharacterFrameBudget) -> Result<CharacterFrame> {
        let global = self.global_pose(pose)?;
        let mut active = vec![false; self.model.nodes.len()];
        let mut stack = self.model.roots.clone();
        while let Some(node) = stack.pop() {
            let flag = active
                .get_mut(node)
                .ok_or_else(|| invalid("invalid active scene root"))?;
            if std::mem::replace(flag, true) {
                continue;
            }
            stack.extend(self.model.nodes[node].children.iter().copied());
        }
        let mut selected = Vec::new();
        let (mut vertices, mut indices) = (0usize, 0usize);
        for (node, n) in self.model.nodes.iter().enumerate() {
            if !active[node] {
                continue;
            }
            let Some(mesh) = n.mesh else { continue };
            for (p, prim) in self.model.meshes[mesh].primitives.iter().enumerate() {
                vertices = vertices
                    .checked_add(prim.mesh.positions.len())
                    .ok_or_else(|| invalid("CPU frame vertex overflow"))?;
                indices = indices
                    .checked_add(prim.mesh.indices.len())
                    .ok_or_else(|| invalid("CPU frame index overflow"))?;
                if vertices > budget.vertices || indices > budget.indices || selected.len() >= budget.parts {
                    return Err(invalid("CPU character frame exceeds explicit instance budget"));
                }
                selected.push((node, p));
            }
        }
        if selected.is_empty() {
            return Err(invalid("active character scene has no drawable primitives"));
        }
        let mut parts = Vec::with_capacity(selected.len());
        for (node, primitive) in selected {
            let mut posed = self.posed_primitive_from_global(node, primitive, &global)?;
            bake_model_space(&mut posed, self.skin_for_node(node).is_some())?;
            parts.push(CharacterFramePart { node, primitive, posed });
        }
        Ok(CharacterFrame {
            rig_identity: self.rig_identity.clone(),
            parts,
        })
    }
}

fn bake_model_space(p: &mut PosedPrimitive, skinned: bool) -> Result<()> {
    let matrix = p.model_from_mesh;
    if !valid_inverse(matrix) {
        return Err(invalid("singular character mesh transform"));
    }
    let linear = Mat3::from_mat4(matrix);
    let det = linear.determinant();
    if !det.is_finite() || det.abs() <= EPS {
        return Err(invalid("invalid character normal transform"));
    }
    let normals = linear.inverse().transpose();
    for (i, (v, n)) in p.mesh.positions.iter_mut().zip(&mut p.mesh.normals).enumerate() {
        let position = matrix.transform_point3(Vec3::from_array(*v));
        let normal = (normals * Vec3::from_array(*n))
            .try_normalize()
            .ok_or_else(|| invalid("invalid baked normal"))?;
        if !position.is_finite() || !normal.is_finite() {
            return Err(invalid("invalid baked position/normal"));
        }
        *v = position.to_array();
        *n = normal.to_array();
        if let Some(t) = p.extras.tangents.get_mut(i) {
            let tangent = linear * Vec3::new(t[0], t[1], t[2]);
            let tangent = (tangent - normal * tangent.dot(normal))
                .try_normalize()
                .ok_or_else(|| invalid("invalid baked tangent"))?;
            *t = [tangent.x, tangent.y, tangent.z, t[3] * det.signum()];
        }
    }
    // An unskinned reflected node flips the object winding. For a skinned node, the
    // mesh-node transform cancels its inverse in the skin palette, so its determinant
    // must not flip indices a second time (the actual joint-driven geometry decides
    // winding). Keep the source skin topology even under a mirrored mesh node.
    if det < 0. && !skinned {
        for tri in p.mesh.indices.as_chunks_mut::<3>().0 {
            tri.swap(1, 2);
        }
    }
    p.model_from_mesh = glam::Mat4::IDENTITY;
    Ok(())
}
