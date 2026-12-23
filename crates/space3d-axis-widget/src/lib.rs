//! The small axes in the corner of a 3D view: they turn with the camera, and a click on the end of one
//! looks along it.
//!
//! [`AxisWidget::in_corner`] lays it out for a frame, [`AxisWidget::hit`] tells what the pointer is on
//! and [`AxisWidget::paint`] draws it.
#![warn(missing_docs)]

use egui::{Align2, Color32, FontId, Painter, Pos2, Rect, Stroke, pos2, vec2};
use space3d_core::glam::{Quat, Vec3};

/// Radius of all of it, in points.
const RADIUS: f32 = 44.0;
/// From the edges of the view.
const MARGIN: f32 = 12.0;
/// Radius of the end of an axis.
const END: f32 = 10.0;
/// How far from the middle the ends are.
const REACH: f32 = RADIUS - END - 1.0;
/// In a view smaller than this there is no room for it.
const LEAST_VIEW: f32 = 180.0;

const COLORS: [Color32; 3] = [
    Color32::from_rgb(235, 82, 86),
    Color32::from_rgb(122, 192, 66),
    Color32::from_rgb(72, 136, 245),
];
const LETTERS: [&str; 3] = ["X", "Y", "Z"];

/// An end of an axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct End {
    /// 0, 1 or 2: x, y or z.
    pub axis: usize,
    /// The end that the axis points to.
    pub positive: bool,
}

impl End {
    /// From the middle to this end, in the world.
    pub fn direction(self) -> Vec3 {
        let axis = Vec3::AXES[self.axis.min(2)];
        if self.positive { axis } else { -axis }
    }
}

/// The widget in one frame.
#[derive(Clone, Copy, Debug)]
pub struct AxisWidget {
    middle: Pos2,
    /// The ends, the one farthest from the viewer first, and how near each is (-1 to 1).
    ends: [(End, Pos2, f32); 6],
}

impl AxisWidget {
    /// In the top right corner of `view`, for a camera that is turned by `rotation` (it looks along its
    /// own -Z). `None` when the view is too small for it.
    pub fn in_corner(view: Rect, rotation: Quat) -> Option<Self> {
        if view.width() < LEAST_VIEW || view.height() < LEAST_VIEW || !rotation.is_finite() {
            return None;
        }
        let middle = view.right_top() + vec2(-MARGIN - RADIUS, MARGIN + RADIUS);
        let seen = rotation.inverse();
        let mut ends = std::array::from_fn(|i| {
            let end = End {
                axis: i / 2,
                positive: i % 2 == 0,
            };
            let at = seen * end.direction();
            (end, middle + vec2(at.x, -at.y) * REACH, at.z)
        });
        ends.sort_by(|a, b| a.2.total_cmp(&b.2));
        Some(Self { middle, ends })
    }

    /// Whether `pos` is on it: what is under it is not clicked then.
    pub fn contains(&self, pos: Pos2) -> bool {
        pos.distance(self.middle) <= RADIUS
    }

    /// The end at `pos`, the nearest to the viewer when there are two.
    pub fn hit(&self, pos: Pos2) -> Option<End> {
        let mut ends = self.ends.iter().rev();
        ends.find(|(_, at, _)| at.distance(pos) <= END + 1.0)
            .map(|(end, ..)| *end)
    }

    /// Draw it. `pointer` is where the pointer is, when it can click here.
    pub fn paint(&self, painter: &Painter, pointer: Option<Pos2>) {
        let over = pointer.filter(|&pos| self.contains(pos));
        let hot = over.and_then(|pos| self.hit(pos));
        if over.is_some() {
            painter.circle_filled(self.middle, RADIUS, Color32::from_white_alpha(22));
        }
        for (end, at, near) in self.ends {
            // What points away is darker.
            let strength = 0.55 + 0.45 * (near * 0.5 + 0.5);
            let color = COLORS[end.axis].gamma_multiply(strength);
            let is_hot = hot == Some(end);
            if end.positive {
                painter.line_segment([self.middle, at], Stroke::new(2.0, color));
                painter.circle_filled(at, END, opaque(color));
            } else {
                painter.circle_filled(at, END - 1.5, opaque(color.gamma_multiply(0.35)));
                painter.circle_stroke(at, END - 1.5, Stroke::new(1.2, color));
            }
            if is_hot {
                painter.circle_stroke(at, END + 0.5, Stroke::new(1.5, Color32::WHITE));
            }
            if end.positive || is_hot {
                let sign = if end.positive { "" } else { "-" };
                let ink = if end.positive {
                    Color32::from_rgb(18, 20, 26)
                } else {
                    Color32::WHITE
                };
                let text = format!("{sign}{}", LETTERS[end.axis]);
                painter.text(at, Align2::CENTER_CENTER, text, FontId::proportional(12.0), ink);
            }
        }
    }

    /// The square around it, on the screen.
    pub fn around(&self) -> Rect {
        Rect::from_center_size(self.middle, vec2(RADIUS, RADIUS) * 2.0)
    }

    /// Where an end is, on the screen.
    pub fn place_of(&self, end: End) -> Pos2 {
        let found = self.ends.iter().find(|(e, ..)| *e == end);
        found.map_or(pos2(f32::NAN, f32::NAN), |(_, at, _)| *at)
    }
}

/// The colour on a dark ground, so that nothing shines through an end.
fn opaque(color: Color32) -> Color32 {
    let ground = Color32::from_rgb(28, 31, 38);
    ground.blend(color)
}
