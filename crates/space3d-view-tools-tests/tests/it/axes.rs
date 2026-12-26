use egui::{Pos2, Rect, pos2};
use space3d_axis_widget::{AxisWidget, End};
use space3d_core::glam::{Quat, Vec3};
use std::f32::consts::{FRAC_PI_2, PI};

const VIEW: Rect = Rect {
    min: Pos2::new(100.0, 50.0),
    max: Pos2::new(900.0, 650.0),
};

fn end(axis: usize, positive: bool) -> End {
    End { axis, positive }
}

#[test]
fn it_is_in_the_top_right_corner_of_the_view() {
    let widget = AxisWidget::in_corner(VIEW, Quat::IDENTITY).unwrap();
    let around = widget.around();
    assert!(VIEW.contains_rect(around), "{around:?}");
    assert!(VIEW.right() - around.right() < 20.0 && around.top() - VIEW.top() < 20.0);
    assert!(widget.contains(around.center()) && !widget.contains(around.min));
    let small = Rect::from_min_size(VIEW.min, egui::vec2(120.0, 400.0));
    assert!(AxisWidget::in_corner(small, Quat::IDENTITY).is_none(), "no room");
    assert!(AxisWidget::in_corner(VIEW, Quat::from_xyzw(f32::NAN, 0.0, 0.0, 1.0)).is_none());
}

#[test]
fn it_shows_the_axes_as_the_camera_sees_them() {
    // From the front: x to the right, y up, z at the viewer and over -z.
    let widget = AxisWidget::in_corner(VIEW, Quat::IDENTITY).unwrap();
    let middle = widget.around().center();
    let place = |axis, positive| widget.place_of(end(axis, positive));
    assert!(place(0, true).x > middle.x + 20.0 && (place(0, true).y - middle.y).abs() < 0.01);
    assert!(place(1, true).y < middle.y - 20.0);
    assert_eq!(widget.hit(middle), Some(end(2, true)));
    // From the right (+x): z goes to the left.
    let widget = AxisWidget::in_corner(VIEW, Quat::from_rotation_y(FRAC_PI_2)).unwrap();
    assert!(widget.place_of(end(2, true)).x < middle.x - 20.0);
    assert_eq!(widget.hit(middle), Some(end(0, true)));
    // From behind.
    let widget = AxisWidget::in_corner(VIEW, Quat::from_rotation_y(PI)).unwrap();
    assert_eq!(widget.hit(middle), Some(end(2, false)));
}

#[test]
fn every_end_can_be_clicked_where_it_is() {
    let widget = AxisWidget::in_corner(
        VIEW,
        Quat::from_euler(space3d_core::glam::EulerRot::YXZ, 0.6, -0.45, 0.0),
    )
    .unwrap();
    for axis in 0..3 {
        for positive in [true, false] {
            let end = end(axis, positive);
            assert_eq!(widget.hit(widget.place_of(end)), Some(end));
            assert_eq!(end.direction(), Vec3::AXES[axis] * if positive { 1.0 } else { -1.0 });
        }
    }
    assert_eq!(widget.hit(pos2(0.0, 0.0)), None);
}
