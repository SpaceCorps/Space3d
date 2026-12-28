use space3d_core::MeshData;
use space3d_core::glam::Vec3;
use space3d_placement::{ray_ground, ray_mesh, resting_on};

#[test]
fn a_ray_meets_the_nearest_side() {
    let cube = MeshData::cube(2.0);
    let (along, normal) = ray_mesh(&cube, Vec3::new(0.3, 5.0, 0.2), Vec3::NEG_Y).unwrap();
    assert!((along - 4.0).abs() < 1e-5);
    assert_eq!(normal, Vec3::Y);
    // From inside it meets the far side, whose normal then looks back.
    let (along, normal) = ray_mesh(&cube, Vec3::ZERO, Vec3::X * 0.5).unwrap();
    assert!((along - 2.0).abs() < 1e-5, "in lengths of the direction");
    assert_eq!(normal, Vec3::NEG_X);
    assert_eq!(
        ray_mesh(&cube, Vec3::new(0.0, 5.0, 0.0), Vec3::Y),
        None,
        "behind the ray"
    );
    assert_eq!(
        ray_mesh(&cube, Vec3::new(3.0, 5.0, 0.0), Vec3::NEG_Y),
        None,
        "beside it"
    );
}

#[test]
fn no_ray_slips_through_between_triangles() {
    let sphere = MeshData::sphere(0.5, 32, 16);
    for i in 0..2000 {
        // Over the whole ball, right on many of its edges.
        let turn = i as f32 * std::f32::consts::TAU / 32.0 / 4.0;
        let up = (i as f32 / 2000.0 - 0.5) * std::f32::consts::PI;
        let from = Vec3::new(up.cos() * turn.cos(), up.sin(), up.cos() * turn.sin());
        let (along, normal) = ray_mesh(&sphere, from * 3.0, -from).unwrap_or_else(|| panic!("{i}: {from}"));
        assert!((along - 2.5).abs() < 0.02, "{i}: {along}");
        assert!(normal.dot(from) > 0.9, "{i}: {normal}");
    }
}

#[test]
fn a_broken_mesh_is_passed_over() {
    let mut mesh = MeshData::plane(2.0);
    mesh.indices.extend([0, 1, 99, 4_000_000_000, 0, 1, 0]);
    let (along, _) = ray_mesh(&mesh, Vec3::Y, Vec3::NEG_Y).unwrap();
    assert!((along - 1.0).abs() < 1e-6);
    mesh.positions[0] = [f32::NAN; 3];
    mesh.positions[2] = [f32::INFINITY; 3];
    assert_eq!(ray_mesh(&mesh, Vec3::Y, Vec3::NEG_Y), None);
    let flat = MeshData {
        positions: vec![[0.0; 3]; 3],
        indices: vec![0, 1, 2],
        ..Default::default()
    };
    assert_eq!(ray_mesh(&flat, Vec3::Y, Vec3::NEG_Y), None);
    assert_eq!(ray_mesh(&MeshData::default(), Vec3::Y, Vec3::NEG_Y), None);
}

#[test]
fn the_ground_is_met_from_both_sides_and_not_at_the_horizon() {
    let down = Vec3::new(3.0, -4.0, 0.0).normalize();
    let point = ray_ground(Vec3::new(1.0, 4.0, 2.0), down, 100.0).unwrap();
    assert!(point.distance(Vec3::new(4.0, 0.0, 2.0)) < 1e-5);
    assert_eq!(point.y, 0.0);
    assert!(ray_ground(Vec3::new(0.0, -2.0, 0.0), Vec3::Y, 100.0).is_some());
    assert_eq!(ray_ground(Vec3::Y, Vec3::Y, 100.0), None);
    assert_eq!(ray_ground(Vec3::Y, Vec3::X, 100.0), None);
    assert_eq!(
        ray_ground(Vec3::Y, Vec3::new(1.0, -0.001, 0.0).normalize(), 100.0),
        None
    );
    assert_eq!(ray_ground(Vec3::NAN, Vec3::NEG_Y, 100.0), None);
}

#[test]
fn things_rest_on_what_they_are_put_on() {
    let half = Vec3::new(0.5, 1.0, 2.0);
    assert_eq!(resting_on(Vec3::ZERO, Vec3::Y, half), Vec3::Y);
    assert_eq!(resting_on(Vec3::ONE, Vec3::NEG_X, half), Vec3::new(0.5, 1.0, 1.0));
    // On a slope no corner is below the surface, and one touches it.
    let normal = Vec3::new(1.0, 1.0, 0.0).normalize();
    let middle = resting_on(Vec3::ZERO, normal, half);
    let lowest = (0..8)
        .map(|i| {
            let side = |bit: i32| if i & bit == 0 { -1.0 } else { 1.0 };
            (middle + half * Vec3::new(side(1), side(2), side(4))).dot(normal)
        })
        .fold(f32::INFINITY, f32::min);
    assert!(lowest.abs() < 1e-6, "{lowest}");
}
