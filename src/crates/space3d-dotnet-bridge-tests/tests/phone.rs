//! What a game in C# uses on a phone: buttons on the screen, fingers on them that stay out of the mouse, and news of
//! the app leaving the screen. C# is played by Rust.

use space3d::core::BackgroundHooks;
use space3d::glam::Vec2;
use space3d::platform::touch_pointer::TouchMouse;
use space3d::platform::{Input, MouseButton, TouchPhase};
use space3d::prelude::*;
use space3d_dotnet_buttons::Buttons;
use space3d_dotnet_host::{Bridge, BridgePlugin, Rules, Writer};
use space3d_dotnet_rows::Slot;
use space3d_dotnet_wire as wire;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

const SCREEN: [Vec2; 2] = [Vec2::ZERO, Vec2::new(1280.0, 720.0)];
/// The middle of the one button of [`jump`].
const ON: Vec2 = Vec2::new(1220.0, 668.0);
const OFF: Vec2 = Vec2::new(600.0, 360.0);

/// A button in the bottom right corner, placed.
fn jump() -> Buttons {
    let mut buttons = Buttons::default();
    buttons.set(0, "Jump", wire::CORNER_BOTTOM_RIGHT);
    buttons.place(SCREEN, 1.0);
    buttons
}

/// Held, pressed, released.
fn state(buttons: &Buttons) -> (bool, bool, bool) {
    let state = buttons.of(0).expect("a button").state();
    (state.held, state.pressed, state.released)
}

#[test]
fn buttons_stand_in_their_corners_and_grow_with_the_screen() {
    let rect = |buttons: &Buttons, action| buttons.of(action).expect("a button").rect();
    let mut buttons = Buttons::default();
    buttons.set(0, "A", wire::CORNER_TOP_LEFT);
    buttons.set(1, "B", wire::CORNER_TOP_LEFT);
    buttons.set(2, "Jump", wire::CORNER_BOTTOM_RIGHT);
    buttons.place(SCREEN, 1.0);
    assert_eq!(rect(&buttons, 0), [Vec2::new(16.0, 16.0), Vec2::new(88.0, 88.0)]);
    assert_eq!(rect(&buttons, 1), [Vec2::new(104.0, 16.0), Vec2::new(176.0, 88.0)]);
    assert_eq!(rect(&buttons, 2), [Vec2::new(1176.0, 632.0), Vec2::new(1264.0, 704.0)]);
    // Two pixels a point, and a camera cutout at the left.
    buttons.place([Vec2::new(100.0, 0.0), SCREEN[1]], 2.0);
    assert_eq!(rect(&buttons, 0), [Vec2::new(132.0, 32.0), Vec2::new(276.0, 176.0)]);
    // One moves below the middle, one goes.
    buttons.set(0, "A", wire::CORNER_CENTRE);
    buttons.set(1, "", wire::CORNER_TOP_LEFT);
    buttons.place(SCREEN, 1.0);
    assert_eq!(rect(&buttons, 0), [Vec2::new(604.0, 416.0), Vec2::new(676.0, 488.0)]);
    assert!(buttons.of(1).is_none());
}

#[test]
fn a_finger_presses_the_button_it_comes_down_on_until_it_goes_up() {
    let (mut buttons, mut input) = (jump(), Input::default());
    // One that comes down elsewhere and slides onto it presses nothing.
    input.inject_touch(7, TouchPhase::Started, OFF);
    input.inject_touch(7, TouchPhase::Moved, ON);
    buttons.read(&input);
    assert_eq!(state(&buttons), (false, false, false));
    input.inject_touch(7, TouchPhase::Ended, ON);
    input.end_frame();

    input.inject_touch(1, TouchPhase::Started, ON);
    buttons.read(&input);
    assert_eq!(state(&buttons), (true, true, false));
    input.end_frame();
    input.inject_touch(1, TouchPhase::Moved, OFF); // dragged away, it holds on
    buttons.read(&input);
    assert_eq!(state(&buttons), (true, false, false));
    input.end_frame();
    input.inject_touch(1, TouchPhase::Ended, OFF);
    buttons.read(&input);
    assert_eq!(state(&buttons), (false, false, true));
    input.end_frame();

    // Down and up again between two frames is a press; taken away by the system, it is none.
    for (end, pressed) in [(TouchPhase::Ended, true), (TouchPhase::Cancelled, false)] {
        input.inject_touch(2, TouchPhase::Started, ON);
        input.inject_touch(2, end, ON);
        buttons.read(&input);
        assert_eq!(state(&buttons), (false, pressed, pressed));
        input.end_frame();
    }
}

#[test]
fn a_finger_that_came_down_on_a_button_is_the_buttons_whatever_the_buttons_do() {
    let (mut buttons, mut input) = (jump(), Input::default());
    // Where the middle button of a row below the middle stands.
    let below = Vec2::new(640.0, 452.0);
    input.inject_touch(1, TouchPhase::Started, below);
    input.inject_touch(2, TouchPhase::Started, ON);
    buttons.read(&input);
    assert_eq!((buttons.claims(1), buttons.claims(2)), (false, true));
    input.end_frame();
    // One button goes from under a finger, another comes under the other.
    buttons.set(0, "", wire::CORNER_BOTTOM_RIGHT);
    buttons.set(1, "Menu", wire::CORNER_CENTRE);
    buttons.place(SCREEN, 1.0);
    assert!(buttons.of(1).expect("a button").rect()[0].cmplt(below).all());
    buttons.read(&input);
    assert_eq!((buttons.claims(1), buttons.claims(2)), (false, true));
    assert!(!buttons.of(1).expect("a button").state().held);
    input.end_frame();
    input.inject_touch(2, TouchPhase::Ended, ON);
    buttons.read(&input);
    assert!(!buttons.claims(2));
}

#[test]
fn a_finger_that_is_the_mouse_presses_no_button_that_it_slides_onto() {
    // Still down when the mouse's button goes down, or up again before that.
    for lifted in [false, true] {
        let (mut buttons, mut input) = (jump(), Input::default());
        let mut mouse = TouchMouse::default();
        mouse.enabled = true;
        mouse.controls = buttons.rects().collect();
        mouse.touch_at(&mut input, 1, TouchPhase::Started, OFF, 0.0);
        mouse.touch_at(&mut input, 1, TouchPhase::Moved, ON, 0.0);
        if lifted {
            mouse.touch_at(&mut input, 1, TouchPhase::Ended, ON, 0.0);
        }
        mouse.frame_at(&mut input, 0.0);
        assert!(input.mouse_just_pressed(MouseButton::Left));
        assert_eq!(input.mouse_position(), Some(ON));
        buttons.read(&input);
        assert_eq!(state(&buttons), (false, false, false), "lifted: {lifted}");
    }
}

#[test]
fn a_number_that_goes_up_and_down_within_a_frame_is_two_fingers() {
    // The new one comes down beside the button, or on it.
    for (at, expected) in [(OFF, (false, false, true)), (ON, (true, true, true))] {
        let (mut buttons, mut input) = (jump(), Input::default());
        input.inject_touch(0, TouchPhase::Started, ON);
        buttons.read(&input);
        input.end_frame();
        input.inject_touch(0, TouchPhase::Ended, ON);
        input.inject_touch(0, TouchPhase::Started, at);
        buttons.read(&input);
        assert_eq!(state(&buttons), expected);
        assert_eq!(buttons.claims(0), at == ON);
    }
}

#[test]
fn the_mouse_presses_the_button_it_clicks() {
    let (mut buttons, mut input) = (jump(), Input::default());
    input.inject_mouse_move(ON);
    input.inject_mouse_button_down(MouseButton::Left);
    buttons.read(&input);
    assert_eq!(state(&buttons), (true, true, false));
    input.end_frame();
    input.inject_mouse_button_up(MouseButton::Left);
    buttons.read(&input);
    assert_eq!(state(&buttons), (false, false, true));
}

#[test]
fn a_finger_on_a_control_is_no_mouse() {
    let (mut mouse, mut input) = (TouchMouse::default(), Input::default());
    mouse.enabled = true;
    mouse.controls = vec![[Vec2::ZERO, Vec2::splat(100.0)]];
    mouse.touch_at(&mut input, 1, TouchPhase::Started, Vec2::splat(50.0), 0.0);
    mouse.frame_at(&mut input, 0.1);
    assert_eq!(input.mouse_position(), None);
    assert!(!input.mouse_pressed(MouseButton::Left));
    assert_eq!(input.touches().len(), 1);
    mouse.touch_at(&mut input, 1, TouchPhase::Ended, Vec2::splat(50.0), 0.2);
    assert!(input.touches().is_empty());
    input.end_frame();
    // Elsewhere a finger is the mouse, as ever.
    mouse.touch_at(&mut input, 2, TouchPhase::Started, Vec2::splat(300.0), 1.0);
    mouse.frame_at(&mut input, 1.1);
    assert_eq!(input.mouse_position(), Some(Vec2::splat(300.0)));
    assert!(input.mouse_pressed(MouseButton::Left));
}

/// What `Header::app_state` said at each call of the rules.
type Told = Arc<Mutex<Vec<u32>>>;

/// How many rows are in use and the first of them, as the rules saw them last.
type Seen = Arc<Mutex<(u32, wire::Row)>>;

struct Csharp {
    /// The bridge's memory, there once its plugin is.
    region: Arc<AtomicUsize>,
    told: Told,
    seen: Seen,
}

impl Csharp {
    /// A command, as C# writes it: the operation and how many words follow, then those.
    fn command(&self, op: u32, arguments: &[u8]) {
        let region = self.region.load(Relaxed) as *mut u8;
        let words = arguments.len() as u32 / 4;
        let command = [&(op | words << 16).to_le_bytes()[..], arguments].concat();
        // SAFETY: the region lives as long as the app, the engine waits while the rules run, and there is room for
        // these few bytes.
        unsafe {
            let out = &mut *region.add(wire::OUT_AT as usize).cast::<wire::Out>();
            let at = region.add((wire::COMMANDS_AT + out.commands_used) as usize);
            std::ptr::copy_nonoverlapping(command.as_ptr(), at, command.len());
            out.commands_used += command.len() as u32;
        }
    }
}

impl Rules for Csharp {
    fn start(&mut self) -> i32 {
        let mut button = Writer::default();
        button.u32(0);
        button.u32(wire::CORNER_TOP_RIGHT);
        button.text("II");
        self.command(wire::SCREEN_BUTTON, &button.0);
        0
    }

    fn tick(&mut self) -> i32 {
        let region = self.region.load(Relaxed) as *const u8;
        // SAFETY: the region begins with the header and has its rows, and the engine waits while the rules run.
        let (header, row) = unsafe {
            (
                *region.cast::<wire::Header>(),
                *region.add(wire::ROWS_AT as usize).cast::<wire::Row>(),
            )
        };
        *self.seen.lock().unwrap() = (header.rows_used, row);
        self.told.lock().unwrap().push(header.app_state);
        if header.app_state == wire::APP_PAUSED {
            self.command(wire::QUIT, &[]);
        }
        0
    }
}

/// A game that has started, without a window, with what its rules were told and saw.
fn game() -> (App, Told, Seen) {
    let mut plugins = DefaultPlugins::headless(1, 1);
    plugins.headless = None;
    plugins.ui = None;
    plugins.assets = None;
    let mut app = App::new();
    app.add_plugin(plugins);
    app.resources.expect_mut::<Input>().set_window_size(SCREEN[1]);
    let (region, told, seen) = (Arc::new(AtomicUsize::new(0)), Told::default(), Seen::default());
    app.add_plugin(BridgePlugin::new(Csharp {
        region: region.clone(),
        told: told.clone(),
        seen: seen.clone(),
    }));
    let bridge = app.resources.expect_mut::<Bridge>();
    region.store(bridge.region.address() as usize, Relaxed);
    bridge.begin();
    (app, told, seen)
}

#[test]
fn the_news_comes_with_the_rows_as_they_are() {
    let (mut app, _, seen) = game();
    app.step_ticks(2);
    // A thing that no frame has written a row for, as one that was spawned in the last tick.
    let thing = app.world.spawn((Transform::from_xyz(1.0, 2.0, 3.0), Slot(0)));
    assert!(app.resources.expect_mut::<Bridge>().slots.put(0, 7, thing));
    BackgroundHooks::run_all(&mut app.world, &mut app.resources, true);
    let (used, row) = *seen.lock().unwrap();
    assert_eq!(
        (used, row.flags, row.generation, row.position),
        (1, wire::ALIVE, 7, [1.0, 2.0, 3.0])
    );
}

#[test]
fn the_rules_hear_that_the_app_left_the_screen_and_what_they_ask_for_is_done() {
    let (mut app, told, _) = game();
    app.step_ticks(2);
    // The button that the rules asked for is in the window's top right corner.
    let button = app.resources.expect::<Bridge>().buttons.of(0).expect("a button");
    assert_eq!(button.rect()[0], Vec2::new(1192.0, 16.0));

    let ticked = told.lock().unwrap().len();
    assert!(told.lock().unwrap().iter().all(|&state| state == wire::APP_RUNS));
    BackgroundHooks::run_all(&mut app.world, &mut app.resources, true);
    BackgroundHooks::run_all(&mut app.world, &mut app.resources, true);
    assert!(app.resources.expect::<Bridge>().quit);
    BackgroundHooks::run_all(&mut app.world, &mut app.resources, false);
    app.step_ticks(1);
    assert_eq!(
        told.lock().unwrap()[ticked..],
        [wire::APP_PAUSED, wire::APP_RESUMED, wire::APP_RUNS]
    );
}
