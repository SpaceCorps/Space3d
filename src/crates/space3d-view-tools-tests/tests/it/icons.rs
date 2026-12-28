use egui::{Color32, Rect, pos2, vec2};
use space3d_view_icons::{Emphasis, Icon, REACH, paint};

/// What an icon is drawn with.
fn shapes(icon: Icon, emphasis: Emphasis) -> (usize, Rect) {
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 200.0))),
        ..Default::default()
    };
    let output = ctx.run_ui(input, |ui| {
        paint(ui.painter(), icon, pos2(100.0, 100.0), Color32::WHITE, emphasis);
    });
    let around = output
        .shapes
        .iter()
        .fold(Rect::NOTHING, |all, one| all.union(one.shape.visual_bounding_rect()));
    let shapes = output.shapes.len();
    output.drop_without_applying_deltas();
    (shapes, around)
}

#[test]
fn icons_stay_where_they_can_be_clicked_and_show_what_is_selected() {
    let reach = Rect::from_center_size(pos2(100.0, 100.0), vec2(REACH, REACH) * 2.0);
    for icon in [Icon::Sun, Icon::Bulb, Icon::Camera, Icon::Empty] {
        let (plain, around) = shapes(icon, Emphasis::None);
        assert!(reach.expand(1.0).contains_rect(around), "{icon:?}: {around:?}");
        for emphasis in [Emphasis::Hovered, Emphasis::Selected] {
            assert_eq!(shapes(icon, emphasis).0, plain + 1, "{icon:?}: a ring");
        }
    }
}
