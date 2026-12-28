//! The player of games: a window, and C# asked once a frame what it wants (`space3d-dotnet-window`).

use super::{Callback, NetSetup, Pointers, net, span, text};
use space3d::prelude::{App, Vec2};
use space3d_dotnet_host::binding;
use space3d_dotnet_window::{Mail, Shell};
use std::ffi::c_void;

/// What C# is asked once a frame. It answers 0 to close the window.
type FrameCallback = unsafe extern "C" fn(*mut c_void, *mut Mail) -> u32;

struct Program {
    frame: FrameCallback,
    who: *mut c_void,
}

// SAFETY: C# gives the function and `who` to the thread that runs the window, and there they stay.
unsafe impl Send for Program {}

impl Shell for Program {
    fn frame(&mut self, mail: &mut Mail) -> bool {
        // SAFETY: C# keeps the function and `who` while the window runs.
        unsafe { (self.frame)(self.who, mail) != 0 }
    }
}

/// An app with a window, files and sound. The window is not open yet: give it files with `s3d_file`, say
/// `s3d_begin`, then `s3d_run` it.
///
/// `network` is null, or a multiplayer game's network. When that cannot be used, no app is made: null comes back,
/// and at most `room` bytes of why go to `to`, their number to `length`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3d_window(
    start: Callback,
    tick: Callback,
    who: *mut c_void,
    title: *const u8,
    title_len: u32,
    network: *const NetSetup,
    to: *mut u8,
    room: u32,
    length: *mut u32,
) -> *mut App {
    // SAFETY: C# gives a span that lives during the call.
    let title = unsafe { text(title, title_len) };
    // SAFETY: C# keeps the functions of the network and what they are given as long as the app lives.
    let client = match unsafe { network.as_ref().map(|setup| net::client(setup)) }.transpose() {
        Ok(client) => client,
        Err(problem) => {
            // SAFETY: C# gives room for this many bytes, and a place for their number.
            unsafe { *length = give(&problem, to, room) };
            return std::ptr::null_mut();
        }
    };
    let app = space3d_dotnet_window::new(&title, Pointers { start, tick, who }, |app| {
        if let Some(add) = client {
            add(app);
        }
    });
    Box::into_raw(Box::new(app))
}

/// Open the window of an app of [`s3d_window`] and run until it is closed, on the program's first thread. The app
/// is gone afterwards: no `s3d_free`. Writes at most `room` bytes of what went wrong to `to` and gives their
/// number, 0 when nothing did.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3d_run(app: *mut App, frame: FrameCallback, who: *mut c_void, to: *mut u8, room: u32) -> u32 {
    // SAFETY: made by `s3d_window`, and given back once.
    let app = unsafe { *Box::from_raw(app) };
    let Err(problem) = space3d_dotnet_window::run(app, Program { frame, who }) else {
        return 0;
    };
    // SAFETY: C# has room for this many bytes.
    unsafe { give(&problem, to, room) }
}

/// Write as much of `words` as fits, and say how much that is.
pub(crate) unsafe fn give(words: &str, to: *mut u8, room: u32) -> u32 {
    let length = words.floor_char_boundary(room as usize);
    // SAFETY: the caller has room for this many bytes.
    unsafe { std::ptr::copy_nonoverlapping(words.as_ptr(), to, length) };
    length as u32
}

/// Ticks since the game began.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3d_mail_ticks(mail: *mut Mail) -> u32 {
    // SAFETY: the engine's `frame` call gives it, for the time of the call.
    unsafe { &*mail }.ticks
}

/// Take the oldest problem that did not stop the game, as `s3d_problem` does.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3d_mail_problem(mail: *mut Mail, to: *mut u8, room: u32) -> u32 {
    // SAFETY: as above.
    let Some(problem) = unsafe { &mut *mail }.problems.pop_front() else {
        return 0;
    };
    // SAFETY: C# has room for this many bytes.
    unsafe { give(&problem, to, room) }
}

/// Give the game a file, before the tick of this frame.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3d_mail_file(mail: *mut Mail, path: *const u8, path_len: u32, bytes: *const u8, len: u32) {
    // SAFETY: C# gives two spans that live during the call.
    let (path, bytes) = unsafe { (text(path, path_len), span(bytes, len)) };
    // SAFETY: as above.
    unsafe { &mut *mail }.files.push((path, bytes.to_vec()));
}

/// Begin the game, again if one runs, with this frame.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3d_mail_begin(mail: *mut Mail) {
    // SAFETY: as above.
    unsafe { &mut *mail }.begin = true;
}

/// Press (1) or release (0) a key or a mouse button. 0 when there is none of this name.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3d_mail_key(mail: *mut Mail, name: *const u8, len: u32, down: u32) -> u32 {
    // SAFETY: C# gives a span that lives during the call.
    let name = unsafe { text(name, len) };
    if binding(&name).is_none() {
        return 0;
    }
    // SAFETY: as above.
    unsafe { &mut *mail }.keys.push((name, down != 0));
    1
}

/// Move the mouse, in pixels from the top left.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3d_mail_mouse(mail: *mut Mail, x: f32, y: f32) {
    // SAFETY: as above.
    unsafe { &mut *mail }.mouse = Some(Vec2::new(x, y));
}

/// Show this text over the picture, until it is changed. Empty shows nothing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3d_mail_message(mail: *mut Mail, words: *const u8, len: u32) {
    // SAFETY: C# gives a span that lives during the call.
    let words = unsafe { text(words, len) };
    // SAFETY: as above.
    unsafe { &mut *mail }.message = words;
}
