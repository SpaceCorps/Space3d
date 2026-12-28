//! Fingers as a mouse (`space3d_platform::WindowPlugin::touch_as_mouse`):
//! what a game whose controls and UI read the mouse gets from a touch screen.
//!
//! | gesture | the mouse |
//! |---|---|
//! | finger down | the pointer is there (a hover); the left button goes down on the **next frame** |
//! | tap | left press and release, a frame each, then the pointer leaves |
//! | drag | a left drag |
//! | long press (still for [`TouchPointerConfig::long_press`]) | a right click where the finger is; the left button stays down and is let go without a click when the finger lifts |
//! | two fingers, pinch | the wheel: one line per [`TouchPointerConfig::pinch_step`] of spread (apart is up), the pointer between the fingers |
//! | two fingers, anything | a gesture ([`Input::gesture`]): this frame's zoom, turn and pan |
//!
//! Two options for a game that steers by holding the button ([`TouchPointerConfig`]):
//! `press_on_move` holds the left press back until the finger leaves the slop (the press then
//! lands where the finger went down) or lifts (a tap), so a still finger presses nothing and a
//! long press is the right click alone; `pinch_wheel` off leaves two fingers to the gesture.
//!
//! The press waits a frame because a mouse hovers before it clicks and a finger does not: a UI
//! that decides whose click it is from where the pointer was at its last pass (egui's "is the
//! pointer over a window") would hand a tap on a button to the world behind it. For the same
//! reason a tap's release comes a frame after its press, and the pointer leaves a frame after
//! that, so nothing stays hovered where the finger was.
//!
//! A second finger ends the first one's press as a cancel (no click). When one finger of a
//! pinch lifts the pointer leaves; the other finger does nothing alone, and a finger put down
//! beside it begins a new gesture with it.
//!
//! `side_tap` is for a game played with two thumbs, one steering and one on the buttons: a
//! second finger that lands on a [`TouchPointer::tap_zones`] rectangle, or anywhere while the
//! first has been dragging for [`TouchPointerConfig::SIDE_TAP_AFTER`], is a tap of its own and
//! no gesture. There is one mouse, so when it lifts the mouse goes there for three frames
//! (the first finger's button is let go without a click, then hover, press, release) and comes
//! back to the first finger, whose press is made again where the finger is by then. Outside a
//! zone, a side finger that leaves the slop is a pinch with the first after all.
//!
//! [`TouchPointer`] is the state machine alone (no window, no clock). [`TouchMouse`] is the
//! resource around it that the window runner feeds every finger through, and that a test or a
//! script feeds the same way ([`TouchMouse::touch`]): it applies the [`PointerAction`]s to
//! [`Input`] and hands the raw touch on. Its per-frame call is a `PreUpdate` system of
//! [`InputPlugin`](crate::InputPlugin) at [`TouchMouse::ORDER`], so it also runs without a window.

use crate::input::{Input, MouseButton, MouseButtonCause, TouchPhase};
use glam::Vec2;
use web_time::Instant;

/// The thresholds of [`TouchPointer`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TouchPointerConfig {
    /// Physical pixels a finger may wander and still be a tap or a long press. The runner sets
    /// it to [`Self::SLOP_POINTS`] of the window's scale.
    pub slop: f32,
    /// Seconds a still finger is down before the right click. Default 0.5.
    pub long_press: f64,
    /// The ratio of the fingers' distance that is one wheel line. Default 1.05 (twice as far
    /// apart: about 14 lines).
    pub pinch_step: f32,
    /// Whether a pinch turns the wheel. Default `true`; a game that reads
    /// [`Input::gesture`] instead turns it off, so a pinch is not also a scroll.
    pub pinch_wheel: bool,
    /// The left press waits until the finger leaves the slop or lifts. Default `false`: the
    /// press comes on the frame after the finger.
    pub press_on_move: bool,
    /// A second finger can be a tap of its own while the first keeps its drag (see the
    /// module). Default `false`: a second finger is always a gesture.
    pub side_tap: bool,
}

impl TouchPointerConfig {
    /// Seconds the first finger must have been down before a second one, off every
    /// [`TouchPointer::tap_zones`], counts as a side tap and not as the second finger of a pinch
    /// (the fingers of a pinch land together).
    pub const SIDE_TAP_AFTER: f64 = 0.2;

    /// The slop in the window's own points (multiply by the scale factor for pixels).
    pub const SLOP_POINTS: f32 = 10.0;
}

impl Default for TouchPointerConfig {
    fn default() -> Self {
        Self {
            slop: Self::SLOP_POINTS,
            long_press: 0.5,
            pinch_step: 1.05,
            pinch_wheel: true,
            press_on_move: false,
            side_tap: false,
        }
    }
}

/// What the mouse does ([`TouchPointer`]), in order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PointerAction {
    /// The pointer appears at a position (no movement from where it was).
    Place(Vec2),
    /// The pointer moves to a position.
    Move(Vec2),
    /// The pointer is gone.
    Leave,
    /// A button goes down.
    Down(MouseButton),
    /// A button comes up.
    Up(MouseButton),
    /// A button comes up without a click (a second finger, a cancelled touch).
    Cancel(MouseButton),
    /// The wheel, in lines (up is positive).
    Wheel(f32),
    /// Two fingers are down, with this point between them.
    GestureStart(Vec2),
    /// The two fingers moved ([`crate::input::TouchGesture`]: the distance ratio, the turn in
    /// radians, the movement of the point between them and where it is now).
    Gesture {
        /// The fingers' distance over what it was.
        zoom: f32,
        /// Radians the line between the fingers turned (clockwise on the screen is positive).
        rotate: f32,
        /// Pixels the point between the fingers moved.
        pan: Vec2,
        /// The point between the fingers.
        center: Vec2,
    },
    /// One of the two fingers lifted.
    GestureEnd,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    /// No finger that counts.
    Idle,
    /// One finger is the pointer.
    One {
        id: u64,
        start: Vec2,
        since: f64,
        /// It left the slop: a drag, no long press any more.
        moved: bool,
        /// The long press's right click was sent.
        long: bool,
    },
    /// Two fingers pinch.
    Pinch { a: (u64, Vec2), b: (u64, Vec2) },
    /// A gesture is over but fingers are still down: no pointer. `rest` is the finger of the
    /// gesture that stayed, which a new finger makes a gesture with.
    Lifting { rest: Option<(u64, Vec2)> },
}

/// A second finger that may be a tap of its own ([`TouchPointerConfig::side_tap`]).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Side {
    id: u64,
    start: Vec2,
    /// It went down on a tap zone: a tap wherever it wanders.
    zone: bool,
}

/// The mouse's visit to a side tap: `next` is 1 before the press, 2 before the release, 3
/// before the way back to the first finger.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SideTap {
    next: u8,
    /// The first finger held the left button: it is pressed again afterwards.
    resume: bool,
}

/// The state machine of fingers as a mouse (see the module).
#[derive(Clone, Debug)]
pub struct TouchPointer {
    /// The thresholds.
    pub config: TouchPointerConfig,
    /// With [`TouchPointerConfig::side_tap`]: rectangles (minimum and maximum corner, physical
    /// pixels) where a second finger is always a tap, whatever the first one does. The game
    /// keeps them at its buttons.
    pub tap_zones: Vec<[Vec2; 2]>,
    side: Option<Side>,
    tap: Option<SideTap>,
    /// The press that waits is the first finger's again after a side tap.
    resume_due: bool,
    /// This frame's press was that one ([`Self::press_resumed`]).
    resumed: bool,
    state: State,
    /// Fingers down, whatever they do.
    fingers: Vec<u64>,
    /// Where the one finger that is the pointer was last.
    last: Option<Vec2>,
    /// The left button is down for the game.
    left: bool,
    /// The left press waits for the next frame.
    press_due: bool,
    /// The left release waits for the frame after the press (`true`: a cancel).
    release_due: Option<bool>,
    /// The right button of a long press comes up on the next frame.
    right_due: bool,
    /// The pointer leaves on the next frame with nothing else to do.
    leave_due: bool,
    /// `press_on_move`: where the finger is by now, for the move right after the press that
    /// still waits at the finger's start.
    after_press: Option<Vec2>,
}

impl Default for TouchPointer {
    fn default() -> Self {
        Self::new(TouchPointerConfig::default())
    }
}

impl TouchPointer {
    /// A machine with `config`.
    pub fn new(config: TouchPointerConfig) -> Self {
        Self {
            config,
            tap_zones: Vec::new(),
            side: None,
            tap: None,
            resume_due: false,
            resumed: false,
            state: State::Idle,
            fingers: Vec::new(),
            last: None,
            left: false,
            press_due: false,
            release_due: None,
            right_due: false,
            leave_due: false,
            after_press: None,
        }
    }

    /// A touch event at `now` (seconds on any clock that [`Self::frame`] shares).
    pub fn touch(&mut self, id: u64, phase: TouchPhase, p: Vec2, now: f64, out: &mut Vec<PointerAction>) {
        match phase {
            TouchPhase::Started => {
                if !self.fingers.contains(&id) {
                    self.fingers.push(id);
                }
                match self.state {
                    State::Idle => {
                        // A tap right after a tap: the first one's press and release are not lost.
                        self.flush(out);
                        self.resume_due = false;
                        self.leave_due = false;
                        out.push(PointerAction::Place(p));
                        self.press_due = !self.config.press_on_move;
                        self.state = State::One {
                            id,
                            start: p,
                            since: now,
                            moved: false,
                            long: false,
                        };
                    }
                    State::One {
                        id: first,
                        start,
                        since,
                        moved,
                        ..
                    } if first != id => {
                        if self.side.is_some() {
                            // A third finger.
                            return;
                        }
                        let zone = self.in_zone(p);
                        let dragging = moved
                            && (self.left || self.press_due || self.tap.is_some())
                            && now - since >= TouchPointerConfig::SIDE_TAP_AFTER;
                        if self.config.side_tap && (zone || dragging) {
                            self.side = Some(Side { id, start: p, zone });
                        } else {
                            self.pinch((first, self.last.unwrap_or(start)), (id, p), out);
                        }
                    }
                    State::Lifting { rest: Some(a) } if a.0 != id && self.fingers.len() == 2 => {
                        self.pinch(a, (id, p), out);
                    }
                    _ => {}
                }
            }
            TouchPhase::Moved => {
                if let (Some(side), State::One { id: first, start, .. }) = (self.side, self.state)
                    && side.id == id
                {
                    // Off the buttons a side finger that travels is a pinch after all.
                    if !side.zone && side.start.distance(p) > self.config.slop {
                        self.side = None;
                        self.pinch((first, self.last.unwrap_or(start)), (id, p), out);
                    }
                    return;
                }
                let visiting = self.tap.is_some();
                match &mut self.state {
                    State::One {
                        id: first,
                        start,
                        moved,
                        ..
                    } if *first == id => {
                        let was_still = !*moved;
                        if start.distance(p) > self.config.slop {
                            *moved = true;
                        }
                        self.last = Some(p);
                        if visiting {
                            // The mouse is at a side tap: it comes back to where this finger is.
                        } else if self.config.press_on_move && *moved && !self.left {
                            // The held-back press: it lands where the finger went down, on the
                            // next frame, and the pointer follows the finger from there.
                            // (after a long press too: a finger that rested and then goes is a drag)
                            if was_still {
                                out.push(PointerAction::Move(*start));
                                self.press_due = true;
                            }
                            self.after_press = Some(p);
                        } else {
                            out.push(PointerAction::Move(p));
                        }
                    }
                    State::Pinch { a, b } if a.0 == id || b.0 == id => {
                        let (line, middle) = (b.1 - a.1, (a.1 + b.1) * 0.5);
                        let before = line.length();
                        if a.0 == id {
                            a.1 = p;
                        } else {
                            b.1 = p;
                        }
                        let (line_now, center) = (b.1 - a.1, (a.1 + b.1) * 0.5);
                        let after = line_now.length();
                        out.push(PointerAction::Place(center));
                        let apart = before > 1.0 && after > 1.0;
                        out.push(PointerAction::Gesture {
                            zoom: if apart { after / before } else { 1.0 },
                            // The angle between the two lines, the short way round.
                            rotate: if apart {
                                line.perp_dot(line_now).atan2(line.dot(line_now))
                            } else {
                                0.0
                            },
                            pan: center - middle,
                            center,
                        });
                        if apart && self.config.pinch_wheel && self.config.pinch_step > 1.0 {
                            let lines = (after / before).ln() / self.config.pinch_step.ln();
                            if lines != 0.0 {
                                out.push(PointerAction::Wheel(lines));
                            }
                        }
                    }
                    State::Lifting { rest: Some(rest) } if rest.0 == id => rest.1 = p,
                    _ => {}
                }
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                self.fingers.retain(|f| *f != id);
                if let Some(side) = self.side.filter(|s| s.id == id) {
                    self.side = None;
                    if phase == TouchPhase::Ended {
                        // The mouse leaves the first finger for the tap; a visit still under
                        // way ends at once.
                        let resume = self.finish_tap(out) || self.left || self.press_due;
                        self.press_due = false;
                        self.after_press = None;
                        if self.left {
                            self.left = false;
                            out.push(PointerAction::Cancel(MouseButton::Left));
                        }
                        out.push(PointerAction::Place(side.start));
                        self.tap = Some(SideTap { next: 1, resume });
                    }
                    return;
                }
                match self.state {
                    State::One {
                        id: first, moved, long, ..
                    } if first == id => {
                        self.last = None;
                        // A side tap's click is not lost; its way back is.
                        self.finish_tap(out);
                        // A drag after the long press's right click ends as a drag does.
                        let long = long && !(self.config.press_on_move && moved);
                        if let Some(side) = self.side.take() {
                            // The side finger is still down: this one ends now, and the side
                            // finger is the pointer from here.
                            if self.press_due {
                                self.press_due = false;
                                if phase == TouchPhase::Ended {
                                    self.left = true;
                                    out.push(PointerAction::Down(MouseButton::Left));
                                }
                            }
                            self.after_press = None;
                            out.push(PointerAction::Move(p));
                            self.release(phase == TouchPhase::Cancelled || long, out);
                            out.push(PointerAction::Place(side.start));
                            self.last = Some(side.start);
                            self.press_due = !self.config.press_on_move;
                            self.state = State::One {
                                id: side.id,
                                start: side.start,
                                since: now,
                                moved: false,
                                long: false,
                            };
                            return;
                        }
                        if self.press_due && self.after_press.is_some() {
                            // The held-back press has not happened yet: the lift's place
                            // comes after it.
                            self.after_press = Some(p);
                        } else {
                            out.push(PointerAction::Move(p));
                        }
                        if self.config.press_on_move
                            && phase == TouchPhase::Ended
                            && !self.left
                            && !self.press_due
                            && !moved
                            && !long
                        {
                            // A tap: the press it held back, then the release.
                            self.press_due = true;
                        }
                        if phase == TouchPhase::Cancelled {
                            // Not a click: a press that was still waiting never happens.
                            if self.press_due {
                                self.press_due = false;
                                self.after_press = None;
                            } else {
                                self.release_due = Some(true);
                            }
                        } else {
                            // After a long press's right click the lift is no left click too.
                            self.release_due = Some(long);
                        }
                        self.state = State::Idle;
                        self.leave_due = true;
                    }
                    State::Pinch { a, b } if a.0 == id || b.0 == id => {
                        self.last = None;
                        out.push(PointerAction::GestureEnd);
                        let rest = if a.0 == id { b } else { a };
                        self.state = if self.fingers.is_empty() {
                            State::Idle
                        } else {
                            State::Lifting {
                                rest: Some(rest).filter(|r| self.fingers.contains(&r.0)),
                            }
                        };
                        self.leave_due = true;
                    }
                    State::Lifting { .. } if self.fingers.is_empty() => self.state = State::Idle,
                    State::Lifting { rest: Some(rest) } if rest.0 == id => {
                        self.state = State::Lifting { rest: None };
                    }
                    _ => {}
                }
            }
        }
    }

    /// Once a frame, before the game runs: what waited for this frame, and the long press.
    pub fn frame(&mut self, now: f64, out: &mut Vec<PointerAction>) {
        self.resumed = false;
        if self.right_due {
            self.right_due = false;
            out.push(PointerAction::Up(MouseButton::Right));
        }
        if let Some(tap) = &mut self.tap {
            match tap.next {
                1 => out.push(PointerAction::Down(MouseButton::Left)),
                2 => out.push(PointerAction::Up(MouseButton::Left)),
                _ => {
                    // Back to the first finger: a hover where it is now, and its press again
                    // on the next frame if it had one (or earned one meanwhile).
                    let resume = tap.resume;
                    self.tap = None;
                    if let State::One { start, moved, .. } = self.state {
                        out.push(PointerAction::Place(self.last.unwrap_or(start)));
                        self.press_due = resume || (self.config.press_on_move && moved);
                        self.resume_due = self.press_due;
                    }
                    return;
                }
            }
            tap.next += 1;
            return;
        }
        if self.press_due {
            self.press_due = false;
            self.left = true;
            self.resumed = std::mem::take(&mut self.resume_due);
            out.push(PointerAction::Down(MouseButton::Left));
            if let Some(p) = self.after_press.take() {
                out.push(PointerAction::Move(p));
            }
            // Its release, if the finger is up already, is the next frame's.
            return;
        }
        if let Some(cancel) = self.release_due.take() {
            self.release(cancel, out);
            return;
        }
        if let State::One { since, moved, long, .. } = &mut self.state
            && (self.left || self.config.press_on_move)
            && !*moved
            && !*long
            && now - *since >= self.config.long_press
        {
            *long = true;
            self.right_due = true;
            out.push(PointerAction::Down(MouseButton::Right));
            return;
        }
        // (with fingers left over from a gesture too: the pointer is not parked between them)
        if self.leave_due && matches!(self.state, State::Idle | State::Lifting { .. }) {
            self.leave_due = false;
            out.push(PointerAction::Leave);
        }
    }

    /// Forget every finger (the app went to the background or lost the focus, and the ends of
    /// the touches that were down may never come): held buttons are let go without a click
    /// and the pointer leaves, now.
    pub fn reset(&mut self, out: &mut Vec<PointerAction>) {
        let was_active = self.active() || !self.fingers.is_empty();
        if std::mem::take(&mut self.right_due) {
            out.push(PointerAction::Up(MouseButton::Right));
        }
        if std::mem::take(&mut self.left) || self.tap.is_some_and(|t| t.next == 2) {
            out.push(PointerAction::Cancel(MouseButton::Left));
        }
        self.tap = None;
        self.side = None;
        self.resume_due = false;
        self.resumed = false;
        if matches!(self.state, State::Pinch { .. }) {
            out.push(PointerAction::GestureEnd);
        }
        if was_active {
            out.push(PointerAction::Leave);
        }
        self.after_press = None;
        self.state = State::Idle;
        self.fingers.clear();
        self.last = None;
        self.press_due = false;
        self.release_due = None;
        self.leave_due = false;
    }

    /// Whether the left press of this frame ([`Self::frame`]) is the first finger's own, made
    /// again after the mouse's visit to a side tap: the drag it had goes on, and a game does
    /// not take it for a new click on what is under the finger.
    pub fn press_resumed(&self) -> bool {
        self.resumed
    }

    /// Whether a finger is the pointer or a gesture is going on.
    pub fn active(&self) -> bool {
        self.state != State::Idle || self.press_due || self.release_due.is_some() || self.right_due || self.leave_due
    }

    fn in_zone(&self, p: Vec2) -> bool {
        self.tap_zones
            .iter()
            .any(|[min, max]| p.x >= min.x && p.y >= min.y && p.x <= max.x && p.y <= max.y)
    }

    /// Two fingers become a gesture: whatever one of them pressed is no click.
    fn pinch(&mut self, a: (u64, Vec2), b: (u64, Vec2), out: &mut Vec<PointerAction>) {
        self.finish_tap(out);
        self.resume_due = false;
        self.press_due = false;
        self.release_due = None;
        self.after_press = None;
        if self.left {
            self.left = false;
            out.push(PointerAction::Cancel(MouseButton::Left));
        }
        self.state = State::Pinch { a, b };
        out.push(PointerAction::Place((a.1 + b.1) * 0.5));
        out.push(PointerAction::GestureStart((a.1 + b.1) * 0.5));
    }

    /// The rest of a side tap's click, now, without the way back; whether the first finger's
    /// press was to come again.
    fn finish_tap(&mut self, out: &mut Vec<PointerAction>) -> bool {
        let Some(tap) = self.tap.take() else {
            return false;
        };
        if tap.next <= 1 {
            out.push(PointerAction::Down(MouseButton::Left));
        }
        if tap.next <= 2 {
            out.push(PointerAction::Up(MouseButton::Left));
        }
        tap.resume
    }

    fn release(&mut self, cancel: bool, out: &mut Vec<PointerAction>) {
        if self.left {
            self.left = false;
            out.push(if cancel {
                PointerAction::Cancel(MouseButton::Left)
            } else {
                PointerAction::Up(MouseButton::Left)
            });
        }
    }

    /// Everything that waited for a frame, now (a new finger is down before that frame came).
    fn flush(&mut self, out: &mut Vec<PointerAction>) {
        if self.right_due {
            self.right_due = false;
            out.push(PointerAction::Up(MouseButton::Right));
        }
        if self.press_due {
            self.press_due = false;
            self.left = true;
            out.push(PointerAction::Down(MouseButton::Left));
            if let Some(p) = self.after_press.take() {
                out.push(PointerAction::Move(p));
            }
        }
        if let Some(cancel) = self.release_due.take() {
            self.release(cancel, out);
        }
    }
}

/// What the [`PointerAction`]s do to the mouse and the gesture of `input`.
pub fn apply(input: &mut Input, actions: &[PointerAction]) {
    use PointerAction as A;
    for action in actions {
        match *action {
            A::Place(p) => input.set_mouse_position(Some(p)),
            A::Move(p) => input.inject_mouse_move(p),
            A::Leave => input.inject_mouse_left(),
            A::Down(b) => input.inject_mouse_button_down(b),
            A::Up(b) => input.inject_mouse_button_up(b),
            A::Cancel(b) => input.release_mouse_button(b, MouseButtonCause::FocusLost),
            A::Wheel(lines) => input.inject_wheel(Vec2::new(0.0, lines)),
            A::GestureStart(center) => input.inject_gesture_start(center),
            A::Gesture {
                zoom,
                rotate,
                pan,
                center,
            } => input.inject_gesture(zoom, rotate, pan, center),
            A::GestureEnd => input.inject_gesture_end(),
        }
    }
}

/// Fingers as the mouse, as a resource ([`InputPlugin`](crate::InputPlugin) adds it, off):
/// the one way a finger gets into [`Input`]. The window runner calls [`Self::touch`] for
/// every touch the system reports, with `space3d_platform::WindowPlugin::touch_as_mouse`
/// as [`Self::enabled`]; a test or a scripted run calls the same, so what it sees is what a
/// finger does.
#[derive(Clone, Debug)]
pub struct TouchMouse {
    /// Whether fingers move the mouse and make gestures. Off: [`Self::touch`] only records
    /// the touch ([`Input::touches`]), and a mouse that rests is taken out of the window by a
    /// finger that goes down, until it moves again.
    pub enabled: bool,
    /// The state machine and its thresholds (but the slop: see [`Self::scale`]).
    pub pointer: TouchPointer,
    /// Physical pixels a point of the screen: the slop is
    /// [`TouchPointerConfig::SLOP_POINTS`] of it. The window runner keeps it at the window's
    /// scale factor.
    pub scale: f32,
    /// Rectangles (minimum and maximum corner, physical pixels) of controls that a finger works
    /// by itself, such as a game's buttons on the screen: a finger that goes down on one is only
    /// a touch of [`Input`], never the mouse nor part of a gesture. Empty by default.
    pub controls: Vec<[Vec2; 2]>,
    /// The fingers that went down on one.
    on_controls: Vec<u64>,
    clock: Instant,
}

impl Default for TouchMouse {
    fn default() -> Self {
        Self {
            enabled: false,
            pointer: TouchPointer::default(),
            scale: 1.0,
            controls: Vec::new(),
            on_controls: Vec::new(),
            clock: Instant::now(),
        }
    }
}

impl TouchMouse {
    /// Where [`Self::frame`] runs in `Stage::PreUpdate`. A system that feeds touches for the
    /// same frame, as the window's events do, has a lower order.
    pub const ORDER: i32 = -1000;

    /// Seconds on the clock of [`Self::touch`] and [`Self::frame`].
    pub fn now(&self) -> f64 {
        self.clock.elapsed().as_secs_f64()
    }

    /// A finger's event, now: the mouse and the gesture follow it (when [`Self::enabled`]),
    /// and `input` gets the touch itself.
    pub fn touch(&mut self, input: &mut Input, id: u64, phase: TouchPhase, p: Vec2) {
        self.touch_at(input, id, phase, p, self.now());
    }

    /// [`Self::touch`] at `now` seconds (a test's own clock, shared with [`Self::frame_at`]).
    pub fn touch_at(&mut self, input: &mut Input, id: u64, phase: TouchPhase, p: Vec2, now: f64) {
        if phase == TouchPhase::Started {
            self.on_controls.retain(|&on| on != id);
            if self
                .controls
                .iter()
                .any(|[min, max]| p.cmpge(*min).all() && p.cmple(*max).all())
            {
                self.on_controls.push(id);
            }
        }
        let on_control = self.on_controls.contains(&id);
        if on_control && matches!(phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            self.on_controls.retain(|&on| on != id);
        }
        // The mouse first: the UI takes a finger for its pointer only while there is no mouse.
        let buttons = [MouseButton::Left, MouseButton::Right, MouseButton::Middle];
        if self.enabled {
            if !on_control {
                let mut actions = Vec::new();
                self.pointer.config.slop = TouchPointerConfig::SLOP_POINTS * self.scale.max(1.0);
                self.pointer.touch(id, phase, p, now, &mut actions);
                apply(input, &actions);
            }
        } else if phase == TouchPhase::Started && !buttons.iter().any(|&b| input.mouse_pressed(b)) {
            // Whoever has both, as on a laptop with a touch screen, uses the finger now.
            input.inject_mouse_left();
        }
        input.inject_touch(id, phase, p);
    }

    /// Once a frame before the game reads `input`: the press a frame after its hover, a long
    /// press's right click.
    pub fn frame(&mut self, input: &mut Input) {
        self.frame_at(input, self.now());
    }

    /// [`Self::frame`] at `now` seconds.
    pub fn frame_at(&mut self, input: &mut Input, now: f64) {
        if !self.enabled || !self.pointer.active() {
            return;
        }
        let mut actions = Vec::new();
        self.pointer.frame(now, &mut actions);
        apply(input, &actions);
    }

    /// Forget every finger ([`TouchPointer::reset`]) and every touch of `input`.
    pub fn reset(&mut self, input: &mut Input) {
        self.on_controls.clear();
        input.clear_touches();
        let mut actions = Vec::new();
        self.pointer.reset(&mut actions);
        apply(input, &actions);
    }
}

#[cfg(test)]
mod tests;
