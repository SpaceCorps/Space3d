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

/// The extensions, in the order they were added (an engine resource). `Resources` wants `Sync`; they are only
/// reached through `&mut`.
#[derive(Default)]
struct Extensions(Mutex<Vec<Box<dyn Extension>>>);

impl Extensions {
    fn list(&mut self) -> &mut Vec<Box<dyn Extension>> {
        self.0.get_mut().expect("no thread panicked")
    }
}

/// Add an extension to an app with a bridge. Each one hears that a game begins. A command or a call is offered to them
/// in the order they were added, until one takes it.
pub fn extend(app: &mut App, extension: impl Extension) {
    app.resources.init::<Extensions>().list().push(Box::new(extension));
}

/// Every extension hears that a new game begins.
pub(crate) fn begin(ctx: &mut SystemCtx) {
    with(ctx, |all, ctx| {
        all.iter_mut().for_each(|extension| extension.begin(ctx));
    });
}

/// The command for the first extension that takes it. `None` when none does.
pub(crate) fn command(ctx: &mut SystemCtx, op: u32, arguments: Reader) -> Option<()> {
    with(ctx, |all, ctx| {
        all.iter_mut()
            .find_map(|extension| extension.command(ctx, op, Reader(arguments.0)))
    })
}

/// The answer of the first extension that knows the call. `None` when none does.
pub(crate) fn call(ctx: &mut SystemCtx, op: u32, request: Reader, reply: &mut Writer) -> Option<Result<(), String>> {
    with(ctx, |all, ctx| {
        let written = reply.0.len();
        all.iter_mut().find_map(|extension| {
            let answer = extension.call(ctx, op, Reader(request.0), reply);
            if answer.is_none() {
                reply.0.truncate(written);
            }
            answer
        })
    })
}

/// Let the extensions do something.
fn with<R>(ctx: &mut SystemCtx, run: impl FnOnce(&mut [Box<dyn Extension>], &mut SystemCtx) -> R) -> R {
    // Out of the resources while they run, so they have the whole context.
    let mut all = ctx
        .resources
        .get_mut::<Extensions>()
        .map(|extensions| std::mem::take(extensions.list()))
        .unwrap_or_default();
    let result = run(&mut all, ctx);
    if let Some(extensions) = ctx.resources.get_mut::<Extensions>() {
        // One that was added while they ran comes after them.
        all.append(extensions.list());
        *extensions.list() = all;
    }
    result
}
