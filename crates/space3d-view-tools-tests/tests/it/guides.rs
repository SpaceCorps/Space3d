use space3d_core::glam::{Mat4, Quat, Vec3};
use space3d_render::Projection;
use space3d_view_guides::{Line, camera_view, light_direction, light_range};

fn points(lines: &[Line]) -> impl Iterator<Item = Vec3> + '_ {
    lines.iter().flatten().copied()
}

#[test]
fn a_light_shines_along_its_own_axis_whatever_its_size() {
    // Turned to shine down.
    let place = Mat4::from_scale_rotation_translation(
        Vec3::splat(7.0),
        Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2),
        Vec3::new(1.0, 10.0, 2.0),
    );
    let lines = light_direction(place, 0.5);
    let lowest = points(&lines).min_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
    assert!(
        lowest.abs_diff_eq(Vec3::new(1.0, 7.25, 2.0), 1e-4),
        "the arrow: {lowest}"
    );
    assert!(points(&lines).all(|p| p.y <= 10.0 + 1e-4));
}

#[test]
fn a_point_light_reaches_as_far_as_its_range() {
    let at = Vec3::new(3.0, 1.0, 0.0);
    let lines = light_range(at, 6.0);
    assert!(points(&lines).all(|p| (p.distance(at) - 6.0).abs() < 1e-3));
    assert!(light_range(at, f32::INFINITY).is_empty(), "nothing to draw");
}

#[test]
fn a_camera_sees_a_pyramid_that_ends_somewhere() {
    let projection = Projection::Perspective {
        fov_y: 90f32.to_radians(),
        near: 0.1,
        far: 1000.0,
    };
    let place = Mat4::from_translation(Vec3::new(0.0, 2.0, 0.0));
    let lines = camera_view(place, projection, 2.0, 10.0);
    let far = points(&lines).fold(0f32, |far, p| far.min(p.z));
    assert!((far + 10.0).abs() < 0.05, "{far}");
    // At 10 away it is 20 high and 40 wide (and has a roof that says where up is).
    let across = points(&lines).fold(0f32, |most, p| most.max(p.x));
    assert!((across - 20.0).abs() < 0.1, "{across}");
    let bottom = points(&lines).fold(0f32, |least, p| least.min(p.y));
    assert!((bottom + 8.0).abs() < 0.1, "{bottom}");
    assert!(points(&lines).any(|p| p.y > 12.5));

    let flat = Projection::Orthographic {
        height: 4.0,
        near: 0.1,
        far: 1000.0,
    };
    let lines = camera_view(place, flat, 1.0, 10.0);
    let across = points(&lines).fold(0f32, |most, p| most.max(p.x));
    assert!((across - 2.0).abs() < 1e-3, "{across}");
}
