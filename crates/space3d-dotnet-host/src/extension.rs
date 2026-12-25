//! What a program adds to the bridge: more commands and direct calls for C#. The network client of a multiplayer
//! game is one (`space3d-dotnet-client`), so that nothing here knows of a network.

use crate::{Reader, Writer};
use space3d::core::{App, SystemCtx};
use std::sync::Mutex;

/// More of what C# can ask for.
pub trait Extension: Send + 'static {
    /// A new game begins; forget what belongs to the old one. Called before the world is cleared.
    fn begin(&mut self, ctx: &mut SystemCtx);
    /// Do a command of C#. `None` when it is none of these, or its arguments are bad.
    fn command(&mut self, ctx: &mut SystemCtx, op: u32, arguments: Reader) -> Option<()>;
    /// Answer a direct call of C# into `reply`. `None` when it is none of these.
    fn call(&mut self, ctx: &mut SystemCtx, op: u32, request: Reader, reply: &mut Writer)
    -> Option<Result<(), String>>;
}

/// `Resources` wants `Sync`; the extension is only reached through `&mut`.
struct TheExtension(Mutex<Option<Box<dyn Extension>>>);

/// Add an extension to an app with a bridge. There can be one.
pub fn extend(app: &mut App, extension: impl Extension) {
    app.insert_resource(TheExtension(Mutex::new(Some(Box::new(extension)))));
}

/// Let the extension do something, if there is one.
pub(crate) fn with<R>(ctx: &mut SystemCtx, run: impl FnOnce(&mut dyn Extension, &mut SystemCtx) -> R) -> Option<R> {
    // Out of the resources while it runs, so it has the whole context.
    let mut extension = ctx
        .resources
        .get_mut::<TheExtension>()?
        .0
        .get_mut()
        .expect("no thread panicked")
        .take()?;
    let result = run(extension.as_mut(), ctx);
    if let Some(slot) = ctx.resources.get_mut::<TheExtension>() {
        *slot.0.get_mut().expect("no thread panicked") = Some(extension);
    }
    Some(result)
}
