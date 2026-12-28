//! Round-trip exported meshes through the public asset loaders.

use space3d_assets::LoadContext;
use space3d_assets::edit::mesh::{to_gltf, to_obj};
use space3d_assets::loaders::{load_gltf, load_obj};
use space3d_core::MeshData;

fn sample() -> MeshData {
    let mut m = MeshData::sphere(1.5, 8, 5);
    m.colors = (0..m.vertex_count())
        .map(|i| [i as f32 / 100.0, 0.5, 0.25, 1.0])
        .collect();
    m
}

#[test]
fn gltf_roundtrip_is_exact() {
    let m = sample();
    let text = to_gltf(&m);
    let model = load_gltf(text.as_bytes(), &LoadContext::new("m.gltf"), true).unwrap();
    assert_eq!(model.meshes.len(), 1);
    assert_eq!(model.meshes[0].primitives[0].mesh, m);
    assert_eq!(model.roots, vec![0]);
    let empty = to_gltf(&MeshData::default());
    assert!(
        load_gltf(empty.as_bytes(), &LoadContext::new("e.gltf"), true)
            .unwrap()
            .meshes
            .is_empty()
    );
}

#[test]
fn obj_roundtrip() {
    let m = sample();
    let text = to_obj(&m);
    assert!(text.contains("\nf 1/1/1 2/2/2"));
    let model = load_obj(text.as_bytes(), &LoadContext::new("m.obj"), false).unwrap();
    let back = &model.meshes[0].primitives[0].mesh;
    // tobj re-indexes vertices in order of first use, so compare triangle corners.
    assert_eq!(back.triangle_count(), m.triangle_count());
    assert_eq!(back.vertex_count(), m.vertex_count());
    for (&i, &j) in back.indices.iter().zip(&m.indices) {
        let (i, j) = (i as usize, j as usize);
        assert_eq!(back.positions[i], m.positions[j]);
        assert_eq!(back.normals[i], m.normals[j]);
        assert!((back.uvs[i][0] - m.uvs[j][0]).abs() < 1e-6 && (back.uvs[i][1] - m.uvs[j][1]).abs() < 1e-6);
        assert_eq!(&back.colors[i][..3], &m.colors[j][..3]);
    }
    let mut bare = MeshData::cube(1.0);
    bare.uvs.clear();
    bare.normals.clear();
    assert!(to_obj(&bare).contains("\nf 1 2 3\n"));
}
