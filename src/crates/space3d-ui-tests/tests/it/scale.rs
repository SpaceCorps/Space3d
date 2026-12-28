//! The UI's scale from the screen's short side, as on a phone.

use space3d_core::App;
use space3d_core::glam::UVec2;
use space3d_platform::WindowState;
use space3d_ui::{EguiContext, UiPlugin};

/// The UI's pixels per point in a window of this size and scale.
fn scale_of(width: u32, height: u32, own: f64, short_side_only_shrinks: bool) -> f32 {
    let mut app = App::new();
    app.add_plugin(UiPlugin {
        install_tracing: false,
        short_side_points: Some(420.0),
        short_side_only_shrinks,
        ..UiPlugin::default()
    });
    app.insert_resource(WindowState {
        physical_size: UVec2::new(width, height),
        scale_factor: own,
        focused: true,
        suspended: false,
        title: String::new(),
        cursor_visible: true,
        cursor_grab: false,
    });
    app.step_ticks(1);
    app.resources.expect::<EguiContext>().pixels_per_point()
}

#[test]
fn a_rule_that_only_shrinks_leaves_a_tablet_its_own_scale() {
    // A phone, a tablet, and a small screen whose own scale is below 1: width, height, the scale of the window, what
    // the short side gives, and what it gives when it may only shrink.
    for (width, height, own, by_side, shrunk) in [
        (1080, 2400, 3.0, 1080.0 / 420.0, 1080.0 / 420.0),
        (2048, 1536, 2.0, 1536.0 / 420.0, 2.0),
        (600, 800, 0.75, 600.0 / 420.0, 1.0),
    ] {
        assert_eq!(scale_of(width, height, own, false), by_side, "{width} x {height}");
        assert_eq!(scale_of(width, height, own, true), shrunk, "{width} x {height}");
    }
}
