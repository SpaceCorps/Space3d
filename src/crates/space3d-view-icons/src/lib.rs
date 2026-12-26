//! Icons for what has no shape in a 3D view: lights, cameras and empty things. They are drawn with
//! lines, so they are sharp on every screen.
#![warn(missing_docs)]

use egui::{Color32, Painter, Pos2, Shape, Stroke, StrokeKind, Vec2, pos2, vec2};
use std::f32::consts::TAU;

/// How far from its middle an icon can be clicked, in points.
pub const REACH: f32 = 12.0;

/// What an icon stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    /// A light from one direction: a sun.
    Sun,
    /// A light from one place: a bulb.
    Bulb,
    /// A camera.
    Camera,
    /// Something with nothing to show: a small cross.
    Empty,
}

/// Whether something is selected or under the pointer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Emphasis {
    /// Neither.
    #[default]
    None,
    /// Under the pointer.
    Hovered,
    /// Selected.
    Selected,
}

/// Draw an icon around `at`. A light has its own `tint`; the others leave it white.
pub fn paint(painter: &Painter, icon: Icon, at: Pos2, tint: Color32, emphasis: Emphasis) {
    let (ink, ring) = match emphasis {
        Emphasis::None => (tint.gamma_multiply(0.92), None),
        Emphasis::Hovered => (tint, Some(Color32::from_rgb(204, 224, 255))),
        Emphasis::Selected => (tint, Some(Color32::from_rgb(255, 140, 31))),
    };
    // A dark disc, so that it can be seen on anything.
    painter.circle_filled(at, REACH, Color32::from_black_alpha(185));
    if let Some(ring) = ring {
        painter.circle_stroke(at, REACH, Stroke::new(1.8, ring));
    }
    let line = Stroke::new(1.5, ink);
    match icon {
        Icon::Sun => {
            painter.circle_filled(at, 3.4, ink);
            for i in 0..8 {
                let out = Vec2::angled(TAU * i as f32 / 8.0);
                painter.line_segment([at + out * 5.4, at + out * 8.0], line);
            }
        }
        Icon::Bulb => {
            painter.circle_stroke(at - vec2(0.0, 1.8), 4.2, line);
            painter.circle_filled(at - vec2(0.0, 1.8), 2.0, ink);
            for (y, half) in [(3.9, 2.0), (6.0, 1.4)] {
                painter.line_segment([at + vec2(-half, y), at + vec2(half, y)], line);
            }
        }
        Icon::Camera => {
            let body = egui::Rect::from_min_max(at + vec2(-7.0, -3.8), at + vec2(2.2, 3.8));
            painter.rect_stroke(body, 1.5, line, StrokeKind::Middle);
            let lens = [(3.6, -1.0), (7.0, -3.4), (7.0, 3.4), (3.6, 1.0)];
            let lens = lens.map(|(x, y)| pos2(at.x + x, at.y + y));
            painter.add(Shape::convex_polygon(lens.to_vec(), ink, Stroke::NONE));
        }
        Icon::Empty => {
            for out in [vec2(6.0, 0.0), vec2(0.0, 6.0)] {
                painter.line_segment([at - out, at + out], line);
            }
        }
    }
}
