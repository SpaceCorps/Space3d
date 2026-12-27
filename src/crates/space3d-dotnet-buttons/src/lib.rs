//! The buttons that a game in C# puts on the screen, for a finger or the mouse: where they stand, what presses
//! them, and how they look. The bridge (`space3d-dotnet-host`) makes each one act as a button of the game.
//!
//! They stand in the corners of the part of the screen that texts use (inside a phone's camera cutout), or in a row
//! below the middle. A finger presses the button that it comes down on, for as long as it stays down; the mouse the
//! button that it clicks.

use space3d::glam::Vec2;
use space3d::platform::{Input, MouseButton, Touch};
use space3d::ui::egui;
use space3d_dotnet_wire as wire;

/// The height of a button, and its least width, in points. Android asks for targets of at least 48.
pub const SIZE: f32 = 72.0;
/// From the edges of the screen, and from button to button, in points.
pub const GAP: f32 = 16.0;
/// How far below the middle the row of the middle starts, so that a text there stays clear.
const BELOW_MIDDLE: f32 = 56.0;
/// How large a label is, and about how wide one of its letters, in points.
const FONT: f32 = 24.0;
const LETTER: f32 = 13.0;

/// One button.
#[derive(Clone, Debug)]
pub struct Button {
    /// The action of the game that it presses.
    pub action: u32,
    /// What is written on it.
    pub label: String,
    /// Where it stands: one of the wire's `CORNER_` numbers.
    pub corner: u32,
    /// Minimum and maximum corner in pixels, as last placed.
    rect: [Vec2; 2],
    holder: Option<Holder>,
    state: State,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Holder {
    Finger(u64),
    Mouse,
}

/// What a button did at the last read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// A finger or the mouse holds it.
    pub held: bool,
    /// It went down.
    pub pressed: bool,
    /// It went up.
    pub released: bool,
}

impl Button {
    /// What it did at the last [`Buttons::read`].
    pub fn state(&self) -> State {
        self.state
    }

    /// Minimum and maximum corner in pixels, as the last [`Buttons::place`] put it.
    pub fn rect(&self) -> [Vec2; 2] {
        self.rect
    }
}

/// The buttons of a game, in the order they were made.
#[derive(Debug, Default)]
pub struct Buttons(Vec<Button>);

impl Buttons {
    /// Put a button for `action`, or change the one it has. An empty label takes it away.
    pub fn set(&mut self, action: u32, label: &str, corner: u32) {
        let at = self.0.iter().position(|button| button.action == action);
        match (at, label.is_empty()) {
            (Some(at), true) => {
                self.0.remove(at);
            }
            (Some(at), false) => {
                let button = &mut self.0[at];
                (button.label, button.corner) = (label.into(), corner);
            }
            (None, false) => self.0.push(Button {
                action,
                label: label.into(),
                corner,
                rect: [Vec2::ZERO; 2],
                holder: None,
                state: State::default(),
            }),
            (None, true) => {}
        }
    }

    /// Take them all away.
    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The button of this action.
    pub fn of(&self, action: u32) -> Option<&Button> {
        self.0.iter().find(|button| button.action == action)
    }

    /// Where they are, in pixels: minimum and maximum corner of each.
    pub fn rects(&self) -> impl Iterator<Item = [Vec2; 2]> + '_ {
        self.0.iter().map(Button::rect)
    }

    /// Whether this pixel is on one of them.
    pub fn covers(&self, at: Vec2) -> bool {
        self.0.iter().any(|button| on(button.rect, at))
    }

    /// Whether one stands in this corner.
    pub fn in_corner(&self, corner: u32) -> bool {
        self.0.iter().any(|button| button.corner == corner)
    }

    /// Stand them in `area` (minimum and maximum corner in pixels) of a screen with `ppp` pixels a point.
    pub fn place(&mut self, area: [Vec2; 2], ppp: f32) {
        let px = |points: f32| points * ppp.max(0.1);
        let width = |label: &str| SIZE.max(label.chars().count() as f32 * LETTER + SIZE / 2.0);
        // The row below the middle is centred as a whole.
        let row: f32 = self
            .0
            .iter()
            .filter(|button| button.corner == wire::CORNER_CENTRE)
            .map(|button| px(width(&button.label) + GAP))
            .sum();
        let mut middle = (area[0].x + area[1].x - (row - px(GAP))) / 2.0;
        // How far each corner is filled from its side.
        let mut filled = [px(GAP); 4];
        for button in &mut self.0 {
            let size = Vec2::new(px(width(&button.label)), px(SIZE));
            let at = if button.corner == wire::CORNER_CENTRE {
                let x = middle;
                middle += size.x + px(GAP);
                Vec2::new(x, (area[0].y + area[1].y) / 2.0 + px(BELOW_MIDDLE))
            } else {
                let corner = button.corner.min(wire::CORNER_BOTTOM_RIGHT);
                let x = if corner == wire::CORNER_TOP_LEFT || corner == wire::CORNER_BOTTOM_LEFT {
                    area[0].x + filled[corner as usize]
                } else {
                    area[1].x - filled[corner as usize] - size.x
                };
                filled[corner as usize] += size.x + px(GAP);
                let y = if corner == wire::CORNER_TOP_LEFT || corner == wire::CORNER_TOP_RIGHT {
                    area[0].y + px(GAP)
                } else {
                    area[1].y - px(GAP) - size.y
                };
                Vec2::new(x, y)
            };
            button.rect = [at, at + size];
        }
    }

    /// Read what fingers and the mouse do with them: once a frame, after [`Self::place`].
    pub fn read(&mut self, input: &Input) {
        for button in &mut self.0 {
            let (rect, before) = (button.rect, button.holder);
            let mut holder = match before {
                Some(Holder::Finger(id)) if input.touch(id).is_some() => before,
                Some(Holder::Mouse) if input.mouse_pressed(MouseButton::Left) => before,
                _ => None,
            };
            // Down and up again between two reads.
            let mut tapped = false;
            if holder.is_none() {
                let came_down =
                    |finger: &Touch| input.just_started_touches().contains(&finger.id) && on(rect, finger.start);
                let cancelled = |id: u64| input.just_cancelled_touches().iter().any(|finger| finger.id == id);
                if let Some(finger) = input.touches().iter().find(|finger| came_down(finger)) {
                    holder = Some(Holder::Finger(finger.id));
                } else if input
                    .just_ended_touches()
                    .iter()
                    .any(|finger| came_down(finger) && !cancelled(finger.id))
                {
                    tapped = true;
                } else if input.mouse_just_pressed(MouseButton::Left)
                    && input.mouse_position().is_some_and(|at| on(rect, at))
                {
                    if input.mouse_pressed(MouseButton::Left) {
                        holder = Some(Holder::Mouse);
                    } else {
                        tapped = true;
                    }
                }
            }
            button.holder = holder;
            let changed = holder != before;
            button.state = State {
                held: holder.is_some(),
                pressed: tapped || (changed && holder.is_some()),
                released: tapped || (changed && before.is_some()),
            };
        }
    }

    /// Draw them over the picture.
    pub fn draw(&self, egui: &egui::Context) {
        if self.0.is_empty() {
            return;
        }
        let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("csharp.buttons"));
        let painter = egui.layer_painter(layer);
        let ppp = egui.pixels_per_point();
        let points = |at: Vec2| egui::pos2(at.x / ppp, at.y / ppp);
        // One that was made since the last `place` has no size yet.
        for button in self.0.iter().filter(|button| button.rect[0] != button.rect[1]) {
            let rect = egui::Rect::from_min_max(points(button.rect[0]), points(button.rect[1]));
            let fill = if button.state.held {
                egui::Color32::from_white_alpha(110)
            } else {
                egui::Color32::from_black_alpha(120)
            };
            let edge = egui::Stroke::new(2.0, egui::Color32::from_white_alpha(180));
            painter.rect(rect, rect.height() / 2.0, fill, edge, egui::StrokeKind::Inside);
            let font = egui::FontId::proportional(FONT);
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                &button.label,
                font,
                egui::Color32::WHITE,
            );
        }
    }
}

/// Whether the pixel is in the rectangle.
fn on(rect: [Vec2; 2], at: Vec2) -> bool {
    at.cmpge(rect[0]).all() && at.cmple(rect[1]).all()
}
