use space3d_core::{MeshData, glam::Vec3};
use space3d_mesh_edit::*;
use std::collections::BTreeMap;

#[test]
fn moving_body_lifts_cloth_and_pins_hold() {
    let mut m = MeshData::plane(2.);
    for _ in 0..3 {
        subdivide(&mut m);
    }
    let run = || {
        let mut cloth = Cloth::new(&m, ClothConfig::default()).unwrap();
        cloth.pin(0, m.positions[0].into()).unwrap();
        cloth.pin(1, m.positions[1].into()).unwrap();
        for i in 0..60 {
            let center = |i: i32| [Vec3::Y * (-0.55 + i as f32 / 120.); 2];
            let collider = ClothCollider {
                start: center(i),
                end: center(i + 1),
                radius: 0.5,
            };
            cloth.step(1. / 60., &[collider]).unwrap();
        }
        cloth.bake()
    };
    let result = run();
    assert_eq!(result, run());
    assert_eq!(&result.positions[..2], &m.positions[..2]);
    assert_eq!(result.uvs, m.uvs);
    assert_eq!(result.indices, m.indices);
    let center = m.positions.iter().position(|p| *p == [0.; 3]).unwrap();
    assert!(result.positions[center][1] > 0.3);
    assert!(result.positions.iter().any(|p| p[1] < -0.3));
    for p in &result.positions {
        assert!(Vec3::from(*p).distance(Vec3::Y * (-0.05)) >= 0.5029);
    }
}

#[test]
fn voxel_surface_is_closed_outward_and_joins_overlaps() {
    let mut m = MeshData::cube(1.);
    let mut b = m.clone();
    translate(&mut b, Vec3::X * 0.5);
    append(&mut m, &b);
    let result = voxel_remesh(&m, 24).unwrap();
    let mut edges = BTreeMap::new();
    for &[a, b, c] in result.indices.as_chunks::<3>().0 {
        for (u, v) in [(a, b), (b, c), (c, a)] {
            *edges.entry((u.min(v), u.max(v))).or_insert(0) += 1;
        }
        let [a, b, c] = [a, b, c].map(|i| Vec3::from(result.positions[i as usize]));
        assert!((b - a).cross(c - a).dot(a - Vec3::X * 0.25) > 0.);
    }
    assert!(edges.values().all(|n| *n == 2));
    assert_eq!(result.normals.len(), result.positions.len());
    assert!(result.uvs.is_empty());
}

#[test]
fn normal_projection_and_visibility_follow_detail() {
    let low = MeshData::plane(2.);
    let settings = BakeSettings {
        size: 16,
        ao_samples: 32,
        ao_radius: 1.,
        ..Default::default()
    };
    let flat = bake_detail(&low, &low, settings).unwrap();
    assert_eq!(flat.normal.get(8, 8), [128, 128, 255, 255]);
    assert_eq!(flat.occlusion.get(8, 8), [255; 4]);
    let mut high = low.clone();
    for n in &mut high.normals {
        *n = Vec3::new(0.6, 0.8, 0.).into();
    }
    let mut cover = low.clone();
    translate(&mut cover, Vec3::Y * 0.2);
    append(&mut high, &cover);
    let detail = bake_detail(&high, &low, settings).unwrap();
    assert!(detail.normal.get(8, 8)[0] > 195);
    assert!(detail.occlusion.get(8, 8)[0] < 128);
}

#[test]
fn card_preserves_straight_alpha_and_resolves_depth() {
    let mut m = MeshData::plane(2.);
    m.colors = vec![[1., 0., 0., 0.5]; 4];
    let card = render_card(&m, 64, Vec3::Y).unwrap();
    assert_eq!(card.get(0, 0), [0; 4]);
    assert_eq!(card.get(32, 32), [255, 0, 0, 128]);
    let mut back = m.clone();
    translate(&mut back, -Vec3::Y);
    back.colors = vec![[0., 0., 1., 1.]; 4];
    append(&mut back, &m);
    assert_eq!(render_card(&back, 64, Vec3::Y).unwrap().get(32, 32), [188, 0, 188, 255]);
}

#[test]
fn malformed_inputs_are_errors() {
    let mut m = MeshData::plane(1.);
    assert!(voxel_remesh(&m, 16).is_err());
    assert!(render_card(&m, 0, Vec3::Z).is_err());
    let mut cloth = Cloth::new(&m, ClothConfig::default()).unwrap();
    assert!(cloth.pin(9, Vec3::ZERO).is_err());
    assert!(cloth.step(f32::NAN, &[]).is_err());
    m.indices[0] = 100;
    assert!(Cloth::new(&m, ClothConfig::default()).is_err());
    assert!(bake_detail(&m, &m, Default::default()).is_err());
}

#[test]
fn thin_moving_surface_cannot_pass_through_the_garment() {
    let floor = MeshData::plane(3.);
    let surface = ClothSurface::new(&floor).unwrap();
    let mut cloth = Cloth::new(&MeshData::plane(1.), ClothConfig::default()).unwrap();
    cloth
        .step_with_surface(1. / 60., &[], &surface, [-Vec3::Y, Vec3::Y])
        .unwrap();
    for p in cloth.bake().positions {
        assert!((p[1] - 1.003).abs() < 0.0001);
    }
}

#[test]
fn shared_edges_do_not_extend_voxel_fill_past_a_closed_box() {
    // At this offset tiny ray perturbations round away. A ray through the
    // diagonal of just one face still has exactly one entry and one exit.
    let mut m = MeshData::cube(1.);
    translate(&mut m, Vec3::new(0., 4096., 4096.));
    let result = voxel_remesh(&m, 32).unwrap();
    let (lo, hi) = result.aabb();
    assert_eq!((lo.x, hi.x), (-0.5, 0.5));
}
