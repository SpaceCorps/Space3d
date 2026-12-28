//! Texts that stay on the screen until C# changes them, and the buttons of C#, drawn over them.

use crate::Bridge;
use space3d::core::SystemCtx;
use space3d::ui::egui;
use space3d_dotnet_buttons::{GAP, SIZE};
use space3d_dotnet_wire as wire;

/// One text.
#[derive(Clone, Debug)]
pub struct Text {
    pub value: String,
    pub corner: u32,
    pub size: f32,
    pub colour: [f32; 4],
}

pub fn draw(egui: &egui::Context, ctx: &mut SystemCtx) {
    let Some(bridge) = ctx.resources.get::<Bridge>() else {
        return;
    };
    use egui::Align2;
    let corners = [
        (wire::CORNER_TOP_LEFT, Align2::LEFT_TOP),
        (wire::CORNER_TOP_RIGHT, Align2::RIGHT_TOP),
        (wire::CORNER_BOTTOM_LEFT, Align2::LEFT_BOTTOM),
        (wire::CORNER_BOTTOM_RIGHT, Align2::RIGHT_BOTTOM),
        (wire::CORNER_CENTRE, Align2::CENTER_CENTER),
    ];
    for (corner, anchor) in corners {
        let mut texts = bridge.texts.values().filter(|text| text.corner == corner).peekable();
        if texts.peek().is_none() {
            continue;
        }
        let mut away = anchor.to_sign() * -16.0;
        // Buttons stand at the edge of their corner, and its texts past them.
        if corner != wire::CORNER_CENTRE && bridge.buttons.in_corner(corner) {
            away.y -= anchor.to_sign().y * (SIZE + GAP);
        }
        egui::Area::new(egui::Id::unique(("csharp", corner)))
            .anchor(anchor, away)
            .interactable(false)
            .show(egui, |ui| {
                for text in texts {
                    let [r, g, b, a] = text.colour;
                    let colour = egui::Color32::from(egui::Rgba::from_rgba_unmultiplied(r, g, b, a));
                    let line = egui::RichText::new(&text.value).size(text.size).color(colour);
                    ui.add(egui::Label::new(line).wrap_mode(egui::TextWrapMode::Extend));
                }
            });
    }
    bridge.buttons.draw(egui);
}
