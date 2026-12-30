use crate::credits::Roll;
use egui::{Context, Pos2, RawInput, Rect, vec2};

#[test]
fn roll_opens_advances_and_closes_on_escape() {
    let ctx = Context::default();
    let roll = Roll::new("Orbit", &[("Ada", "Art")]);
    let frame = |n: u32, start, escape| {
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(320.0, 480.0))),
            time: Some(n as f64 / 120.0),
            ..Default::default()
        };
        if escape {
            input.events.push(egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            });
        }
        // Match the engine's split UI pass. Context::run_ui also increments the frame number.
        ctx.begin_pass(input);
        let shown = roll.show(&ctx, start);
        let mut output = ctx.end_pass();
        output.textures_delta.clear();
        (shown, output.shapes)
    };
    assert!(!frame(0, false, false).0);
    assert!(frame(1, true, false).0);
    let mut titles = vec![];
    for n in 2..140 {
        let (shown, shapes) = frame(n, false, false);
        assert!(shown);
        for s in shapes {
            if let egui::Shape::Text(t) = s.shape
                && t.galley.text() == "Orbit"
            {
                titles.push(t.pos.y);
            }
        }
    }
    assert!(titles.len() > 10);
    assert!(titles[5] > titles.last().copied().unwrap() + 10.0);
    assert!(!frame(140, false, true).0);
    assert!(!frame(141, false, false).0);
    assert!(frame(142, true, false).0);
}
