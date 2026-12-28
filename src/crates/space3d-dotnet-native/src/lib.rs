//! The prebuilt engine as a native library: without a window for the C# tests, and with one for the player
//! of games (`window`) and for an Android app (`android`).
//!
//! Here C# uses the engine's own copy of the shared memory, so nothing is copied.
//!
//! Every function takes the pointer that [`s3d_new`] or `s3d_window` gave, on the thread that made it.
#![cfg(not(target_arch = "wasm32"))]
#![allow(clippy::missing_safety_doc, reason = "one rule for all of them, above")]

#[cfg(target_os = "android")]
mod android;
mod net;
mod window;

pub use net::NetSetup;

use space3d::platform::TouchPhase;
use space3d::platform::touch_pointer::TouchMouse;
use space3d::prelude::*;
use space3d_dotnet_host::{Bridge, BridgePlugin, Counts, Rules, press};
use space3d_dotnet_rows::Slot;
use std::ffi::c_void;

type Callback = unsafe extern "C" fn(*mut c_void) -> i32;

/// The way to C#: two function pointers and what they want to be given.
struct Pointers {
    start: Callback,
    tick: Callback,
    who: *mut c_void,
}

// SAFETY: C# promises to use an app on one thread only.
unsafe impl Send for Pointers {}

impl Rules for Pointers {
    fn start(&mut self) -> i32 {
        // SAFETY: C# keeps both functions and `who` until `s3d_free`.
        unsafe { (self.start)(self.who) }
    }

    fn tick(&mut self) -> i32 {
        // SAFETY: as above.
        unsafe { (self.tick)(self.who) }
    }
}

/// Binary API major in the upper 16 bits, backward-compatible minor in the lower 16.
#[unsafe(no_mangle)]
pub extern "C" fn s3d_abi_version() -> u32 {
    1 << 16
}

/// Native extensions must use the exact same copies of these crates as the engine.
/// Only the C functions above and below are a stable binary interface.
#[cfg(feature = "sdk")]
pub mod sdk {
    /// Build capability only. The driver and GPU must also support DLSS.
    pub const DLSS_COMPILED: bool = cfg!(all(
        feature = "sdk",
        target_arch = "x86_64",
        any(target_os = "windows", target_os = "linux")
    ));
    #[cfg(all(target_arch = "x86_64", any(target_os = "windows", target_os = "linux")))]
    pub use ash;
    pub use bytemuck;
    pub use egui;
    pub use postcard;
    pub use reqwest;
    pub use serde;
    pub use serde_json;
    pub use space3d as engine;
    pub use space3d_render_geometry as geometry;
    pub use space3d_render_pipeline as pipeline;
    pub use space3d_replication as replication;
    pub use space3d_server as server;
    pub use tracing;
    pub use tracing_log;
    pub use tracing_subscriber;
}

/// The layout this engine was built with.
#[unsafe(no_mangle)]
pub extern "C" fn s3d_hash() -> u64 {
    space3d_dotnet_wire::layout_hash()
}

/// A headless app: no window, no renderer, no sound. Its picture is 1280 by 720, as the window of a game is.
#[unsafe(no_mangle)]
pub extern "C" fn s3d_new(start: Callback, tick: Callback, who: *mut c_void) -> *mut App {
    let mut plugins = DefaultPlugins::headless(1, 1);
    plugins.headless = None;
    plugins.ui = None;
    plugins.assets = None;
    let mut app = App::new();
    app.add_plugin(plugins);
    app.resources
        .expect_mut::<Input>()
        .set_window_size(Vec2::new(1280.0, 720.0));
    app.add_plugin(BridgePlugin::new(Pointers { start, tick, who }));
    Box::into_raw(Box::new(app))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3d_free(app: *mut App) {
    // SAFETY: made by `s3d_new`, and given back once.
    drop(unsafe { Box::from_raw(app) });
}

fn bridge(app: &mut App) -> &mut Bridge {
    app.resources.expect_mut::<Bridge>()
}

/// Address of the shared memory.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3d_region(app: *mut App) -> *mut u8 {
    // SAFETY: see the top.
    bridge(unsafe { &mut *app }).region.address()
}

/// Give the game a file.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3d_file(app: *mut App, path: *const u8, path_len: u32, bytes: *const u8, len: u32) {
    // SAFETY: C# gives two spans that live during the call.
    let (path, bytes) = unsafe { (text(path, path_len), span(bytes, len)) };
    // SAFETY: see the top.
    bridge(unsafe { &mut *app }).file(&path, bytes.to_vec());
}

/// The bytes that C# gives. It gives no address for an empty span, which a slice must not be made of.
unsafe fn span<'a>(start: *const u8, len: u32) -> &'a [u8] {
    if len == 0 {
        return &[];
    }
    // SAFETY: the caller has a span of this length.
    unsafe { std::slice::from_raw_parts(start, len as usize) }
}

unsafe fn text(start: *const u8, len: u32) -> String {
    // SAFETY: the caller has a span of this length.
    String::from_utf8_lossy(unsafe { span(start, len) }).into_owned()
}

/// Begin the game, again if one runs, with the next step.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3d_begin(app: *mut App) {
    // SAFETY: see the top.
    bridge(unsafe { &mut *app }).begin();
}

/// Run `ticks` fixed ticks, a frame for each. 1 while the game plays, 0 when it does not.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3d_step(app: *mut App, ticks: u32) -> u32 {
    // SAFETY: see the top.
    let app = unsafe { &mut *app };
    app.step_ticks(ticks.into());
    bridge(app).is_playing().into()
}

/// Press (1) or release (0) a key or a mouse button before the next step. 0 when there is none of this name.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3d_key(app: *mut App, name: *const u8, len: u32, down: u32) -> u32 {
    // SAFETY: C# gives a span that lives during the call.
    let name = unsafe { text(name, len) };
    // SAFETY: see the top.
    let input = unsafe { &mut *app }.resources.expect_mut::<Input>();
    press(input, &name, down != 0).into()
}

/// Move the mouse before the next step, in pixels from the top left.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3d_mouse(app: *mut App, x: f32, y: f32) {
    // SAFETY: see the top.
    let input = unsafe { &mut *app }.resources.expect_mut::<Input>();
    input.inject_mouse_move(Vec2::new(x, y));
}

/// The finger of this number comes down (0), moves (1) or goes up (2) before the next step. It goes the way of a
/// finger on a window, so it is the mouse too after `s3d_touch_mouse`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3d_finger(app: *mut App, finger: u32, what: u32, x: f32, y: f32) {
    let phase = match what {
        0 => TouchPhase::Started,
        1 => TouchPhase::Moved,
        _ => TouchPhase::Ended,
    };
    // SAFETY: see the top.
    let app = unsafe { &mut *app };
    app.resources.scope::<TouchMouse, _>(|resources, touch| {
        touch.touch(resources.expect_mut::<Input>(), finger.into(), phase, Vec2::new(x, y));
    });
}

/// Whether fingers are the mouse too (1), as in a phone's app, or not (0), as on a desktop.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3d_touch_mouse(app: *mut App, on: u32) {
    // SAFETY: see the top.
    let app = unsafe { &mut *app };
    app.resources.expect_mut::<TouchMouse>().enabled = on != 0;
}

/// Pretend that the app left the screen (1) or came back (0), as on a phone, for the C# tests.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3d_background(app: *mut App, away: u32) {
    // SAFETY: see the top.
    let app = unsafe { &mut *app };
    space3d::core::BackgroundHooks::run_all(&mut app.world, &mut app.resources, away != 0);
}

/// Where the button on the screen of `action` is: its middle, x then y in pixels, to `to`. 0 when it has none that
/// a frame has placed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3d_button(app: *mut App, action: u32, to: *mut f32) -> u32 {
    // SAFETY: see the top.
    let buttons = &bridge(unsafe { &mut *app }).buttons;
    let Some([min, max]) = buttons
        .of(action)
        .map(|button| button.rect())
        .filter(|[min, max]| min != max)
    else {
        return 0;
    };
    let middle = (min + max) / 2.0;
    // SAFETY: C# has room for two numbers.
    unsafe { to.cast::<[f32; 2]>().write_unaligned(middle.to_array()) };
    1
}

/// A direct call from C#, see `space3d_dotnet_host::call`.
#[unsafe(no_mangle)]
pub extern "C" fn s3d_call(op: u32, length: u32) -> i32 {
    space3d_dotnet_host::call(op, length)
}

/// Costs and counts.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3d_numbers(app: *mut App) -> *const Counts {
    // SAFETY: see the top.
    &raw const *bridge(unsafe { &mut *app }).numbers
}

/// Take the oldest problem that did not stop the game: writes at most `room` bytes of text and gives their
/// number, 0 when there is none.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3d_problem(app: *mut App, to: *mut u8, room: u32) -> u32 {
    // SAFETY: see the top.
    let problems = &mut bridge(unsafe { &mut *app }).problems;
    if problems.is_empty() {
        return 0;
    }
    let text = problems.remove(0);
    // SAFETY: C# has room for this many bytes.
    unsafe { window::give(&text, to, room) }
}

/// A number over the exact bits of every thing (place, turn, size, speed, spin, slot) and every text
/// on the screen. Equal worlds have equal numbers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3d_fingerprint(app: *mut App) -> u64 {
    // SAFETY: see the top.
    let app = unsafe { &mut *app };
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut eat = |word: u32| hash = (hash ^ u64::from(word)).wrapping_mul(0x0000_0100_0000_01b3);
    let mut things: Vec<_> = app
        .world
        .query_mut::<(&Slot, &Transform, Option<&Velocity>)>()
        .into_iter()
        .map(|(slot, transform, velocity)| (slot.0, *transform, velocity.copied().unwrap_or_default()))
        .collect();
    things.sort_by_key(|thing| thing.0);
    for (slot, transform, velocity) in things {
        eat(slot);
        let vectors = [
            transform.translation,
            transform.scale,
            velocity.linear,
            velocity.angular,
        ];
        vectors
            .iter()
            .flat_map(|v| v.to_array())
            .chain(transform.rotation.to_array())
            .for_each(|v| eat(v.to_bits()));
    }
    for (name, text) in &bridge(app).texts {
        name.bytes().chain(text.value.bytes()).for_each(|byte| eat(byte.into()));
    }
    hash
}
