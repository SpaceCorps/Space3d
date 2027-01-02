//! Mesh operations and snapshot-based undo for indexed triangle meshes.

mod card;
pub use card::render_model_card;
use space3d_core::MeshData;
pub use space3d_mesh_edit::{
    Aabb, BakeSettings, BakedDetail, BoundingSphere, CardSample, Cloth, ClothCollider, ClothConfig, ClothSurface,
    WeldOptions, append, bake_detail, bounding_box, bounding_sphere, center_on_origin, compute_mikktspace_tangents,
    compute_tangents, decimate_to_grid, decimate_vertex_clustering, extrude_faces, fill_vertex_colors, flip_normals,
    flip_winding, merge, normalize_uvs, paint_vertex_colors, recalculate_flat_normals, recalculate_smooth_normals,
    remove_degenerate_triangles, remove_unused_vertices, render_card, render_card_with, rotate, rotate_around, scale,
    subdivide, to_gltf, to_obj, transform, translate, uv_box_projection, uv_planar_projection, voxel_remesh,
    weld_vertices,
};

/// Undo/redo history for mesh editing (full snapshots with a memory cap).
///
/// ```
/// use space3d_assets::edit::mesh::{MeshEditHistory, subdivide};
/// use space3d_core::MeshData;
/// let mut h = MeshEditHistory::new(MeshData::cube(1.0));
/// h.apply("subdivide", subdivide);
/// assert_eq!(h.current().triangle_count(), 48);
/// h.undo();
/// assert_eq!(h.current().triangle_count(), 12);
/// ```
pub type MeshEditHistory = crate::edit::SnapshotHistory<MeshData>;

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    #[test]
    fn history_roundtrip() {
        let mut h = MeshEditHistory::new(MeshData::cube(2.0));
        h.apply("move", |m| translate(m, Vec3::X));
        h.apply("scale", |m| scale(m, Vec3::splat(2.0)));
        assert_eq!(h.current().aabb().1, Vec3::new(4.0, 2.0, 2.0));
        assert!(h.undo());
        assert_eq!(h.current().aabb().1, Vec3::new(2.0, 1.0, 1.0));
        assert!(h.undo());
        assert_eq!(h.current(), &MeshData::cube(2.0));
        assert!(!h.undo());
        assert!(h.redo());
        assert_eq!(h.redo_label(), Some("scale"));
        assert!(h.redo());
        assert_eq!(h.current().aabb().1, Vec3::new(4.0, 2.0, 2.0));
        assert_eq!(h.undo_len(), 2);
        let mut capped = MeshEditHistory::new(MeshData::cube(1.0)).with_max_steps(1);
        capped.apply("a", subdivide);
        capped.apply("b", subdivide);
        assert_eq!(capped.undo_len(), 1);
    }
}
