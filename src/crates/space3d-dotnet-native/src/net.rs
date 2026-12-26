//! What C# gives the player of a multiplayer game (`space3d-dotnet-client`, with the sign-in of
//! `space3d-dotnet-online`): the protocol of the game, and the two functions that run inside the engine's ticks.

use super::span;
use space3d::prelude::App;
use space3d_dotnet_client::Hooks;
use space3d_dotnet_schema::{MoveFn, MovementHost, Protocol};
use std::ffi::c_void;

/// Writes the input of this tick, packed, to `to` (room for `room` bytes) and gives its length.
type InputFn = unsafe extern "C" fn(context: *mut c_void, to: *mut u8, room: u32) -> u32;

/// The network of a game, as C# gives it.
#[repr(C)]
pub struct NetSetup {
    /// The protocol as `NetProtocol` describes it.
    protocol: *const u8,
    protocol_len: u32,
    input: InputFn,
    movement: MoveFn,
    /// What both functions want to be given.
    context: *mut c_void,
}

struct Context(*mut c_void);

// SAFETY: C# promises to use an app on one thread only.
unsafe impl Send for Context {}

impl Context {
    fn get(&self) -> *mut c_void {
        self.0
    }
}

/// How to put the network client of `setup` on an app.
///
/// # Safety
///
/// `setup.protocol` must be readable for `protocol_len` bytes during the call, and both functions must be sound to
/// call with `context` on the thread that runs the app, for as long as it lives, without unwinding.
pub(crate) unsafe fn client(setup: &NetSetup) -> Result<impl FnOnce(&mut App), String> {
    // SAFETY: promised by the caller.
    let protocol = Protocol::parse(unsafe { span(setup.protocol, setup.protocol_len) })?;
    // SAFETY: promised by the caller.
    let movement = unsafe { MovementHost::new(setup.movement, setup.context) };
    let (input, context) = (setup.input, Context(setup.context));
    let hooks = Hooks {
        movement,
        input: Box::new(move |to: &mut [u8]| {
            // SAFETY: promised by the caller; `to` has this much room.
            unsafe { input(context.get(), to.as_mut_ptr(), to.len() as u32) as usize }
        }),
    };
    Ok(move |app: &mut App| {
        space3d_dotnet_client::add(app, protocol, hooks);
        space3d_dotnet_online::add(app);
    })
}
