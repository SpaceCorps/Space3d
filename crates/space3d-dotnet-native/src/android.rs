//! An Android app: its .NET activity derives from `NativeActivity`, which loads this library and starts the
//! engine's thread in it. C# is called on that thread. The game's files come through `s3d_file`, as on a
//! desktop, so the engine needs no asset manager.

use space3d::platform::{AndroidApp, android_main_run};
use std::sync::OnceLock;

/// What C# does on the engine's thread: it makes the app (`s3d_window`), gives it the files of the game
/// (`s3d_file`), says `s3d_begin` and runs it (`s3d_run`).
type Open = unsafe extern "C" fn();

static OPEN: OnceLock<Open> = OnceLock::new();

/// Say what the engine's thread calls. C# does this in its activity's `OnCreate`, before `base.OnCreate`, which
/// starts that thread. `open` returns when the game is over, or when it cannot start: then the activity is
/// finished, if it is still there, and the process ends.
#[unsafe(no_mangle)]
pub extern "C" fn s3d_android_open(open: Open) {
    let _ = OPEN.set(open);
}

/// What `android-activity` calls on the new thread.
#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    let Some(&open) = OPEN.get() else {
        // Nothing has started yet, so returning is enough: it finishes the activity.
        eprintln!("space3d: s3d_android_open was not called in this copy of the library before base.OnCreate");
        return;
    };
    // SAFETY: C# keeps the function as long as the process lives, and it does not unwind.
    android_main_run(app, || unsafe { open() });
}
