use glam::{EulerRot, Quat, Vec3};
use space3d_view_fit::{Fit, Lens, fit, sees};

/// Where a point is in the view, from -1 to 1 to each side.
fn seen(view: &Fit, rotation: Quat, lens: Lens, point: Vec3) -> (f32, f32) {
    let eye = view.target - rotation * Vec3::NEG_Z * view.distance;
    let p = rotation.inverse() * (point - eye);
    match lens {
        Lens::Perspective { across, up } => {
            assert!(p.z < 0.0, "in front of the camera");
            (p.x / (-p.z * across), p.y / (-p.z * up))
        }
        Lens::Flat { aspect } => (p.x * 2.0 / (view.height * aspect), p.y * 2.0 / view.height),
    }
}

fn corners(min: Vec3, max: Vec3) -> [Vec3; 8] {
    std::array::from_fn(|i| {
        let pick = |bit: usize, a: f32, b: f32| if i & bit == 0 { a } else { b };
        Vec3::new(pick(1, min.x, max.x), pick(2, min.y, max.y), pick(4, min.z, max.z))
    })
}

fn lens(fov_y: f32, aspect: f32) -> Lens {
    let up = (fov_y.to_radians() * 0.5).tan();
    Lens::Perspective {
        across: up * aspect,
        up,
    }
}

#[test]
fn everything_is_in_view_and_as_large_as_it_can_be() {
    let floor = corners(Vec3::new(-8.0, -1.0, -8.0), Vec3::new(8.0, 0.0, 8.0));
    let tower = corners(Vec3::new(3.0, 0.0, 3.0), Vec3::new(4.0, 12.0, 4.0));
    let points: Vec<Vec3> = floor.into_iter().chain(tower).collect();
    for (yaw, pitch) in [
        (0.6, -0.45),
        (0.0, 0.0),
        (3.0, -1.5),
        (-2.0, 0.9),
        (0.0, -std::f32::consts::FRAC_PI_2),
    ] {
        let rotation = Quat::from_euler(EulerRot::YXZ, yaw, pitch, 0.0);
        let most_seen = |lens: Lens| {
            let view = fit(points.iter().copied(), rotation, lens, 0.1).unwrap();
            assert!(view.distance > 0.0);
            let seen = points.iter().map(|&p| seen(&view, rotation, lens, p));
            seen.fold(0.0f32, |most, (x, y)| most.max(x.abs()).max(y.abs()))
        };
        for lens in [
            lens(60.0, 1.78),
            lens(60.0, 0.4),
            lens(20.0, 1.0),
            Lens::Flat { aspect: 1.5 },
        ] {
            let most = most_seen(lens);
            assert!((most - 0.9).abs() < 0.01, "{yaw} {pitch} {lens:?}: {most}");
        }
        // One so wide that the camera could stand on the nearest corner and see it all.
        let most = most_seen(lens(110.0, 3.0));
        assert!(most < 0.91, "{yaw} {pitch}: {most}");
    }
}

#[test]
fn it_is_in_the_middle_of_what_it_shows() {
    let points = corners(Vec3::new(9.0, 0.0, -1.0), Vec3::new(11.0, 2.0, 1.0));
    let view = fit(points, Quat::IDENTITY, lens(60.0, 1.0), 0.0).unwrap();
    assert!(view.target.distance(Vec3::new(10.0, 1.0, 0.0)) < 1e-4, "{view:?}");
}

#[test]
fn what_is_fitted_is_seen_and_what_is_behind_or_cut_off_is_not() {
    let points = corners(Vec3::new(-1.0, 0.0, -1.0), Vec3::new(1.0, 3.0, 1.0));
    let rotation = Quat::from_euler(EulerRot::YXZ, 0.6, -0.5, 0.0);
    for lens in [lens(60.0, 1.78), lens(60.0, 0.4), Lens::Flat { aspect: 1.5 }] {
        let view = fit(points, rotation, lens, 0.2).unwrap();
        let sees = |view: &Fit, margin: f32| sees(points, view, rotation, lens, margin);
        assert!(sees(&view, 0.19), "{lens:?}");
        assert!(!sees(&view, 0.21), "{lens:?}: nearer to the edge than that");
        let from_the_middle = Fit { distance: 0.0, ..view };
        assert!(!sees(&from_the_middle, 0.0), "{lens:?}: half of it is behind");
        let elsewhere = Fit {
            target: view.target + rotation * Vec3::X * 50.0,
            ..view
        };
        assert!(!sees(&elsewhere, 0.0), "{lens:?}");
    }
    let view = fit(points, rotation, lens(60.0, 1.0), 0.0).unwrap();
    assert!(!sees([Vec3::NAN], &view, rotation, lens(60.0, 1.0), 0.0));
}

#[test]
fn one_point_is_no_trouble() {
    let point = Vec3::new(1.0, 2.0, 3.0);
    let view = fit([point], Quat::from_rotation_y(0.5), lens(60.0, 1.5), 0.1).unwrap();
    assert!(view.target.distance(point) < 1e-5);
    assert!(
        view.distance.abs() < 1e-3,
        "how near is for the caller to say: {view:?}"
    );
}

#[test]
fn numbers_that_make_no_sense_are_passed_over() {
    let lens = lens(60.0, 1.5);
    let bad = [Vec3::NAN, Vec3::INFINITY, Vec3::new(0.0, f32::NEG_INFINITY, 0.0)];
    assert_eq!(fit(bad, Quat::IDENTITY, lens, 0.1), None);
    assert_eq!(fit([], Quat::IDENTITY, lens, 0.1), None);
    let good = corners(Vec3::NEG_ONE, Vec3::ONE);
    let both = good.into_iter().chain(bad);
    assert_eq!(
        fit(both, Quat::IDENTITY, lens, 0.1),
        fit(good, Quat::IDENTITY, lens, 0.1)
    );
    assert_eq!(
        fit([Vec3::MAX, Vec3::MIN], Quat::IDENTITY, lens, 0.1),
        None,
        "too far apart"
    );
    for lens in [
        Lens::Perspective { across: 0.0, up: 0.0 },
        Lens::Perspective {
            across: f32::NAN,
            up: 1.0,
        },
        Lens::Flat { aspect: 0.0 },
    ] {
        if let Some(view) = fit(good, Quat::IDENTITY, lens, 0.1) {
            assert!(view.target.is_finite() && view.distance.is_finite() && view.height.is_finite());
        }
    }
}
