//! The network of a multiplayer game in the browser: the client of the desktop player (`space3d-dotnet-client`,
//! with the sign-in of `space3d-dotnet-online`), with the two functions of C# that run inside the engine's ticks
//! reached through the page. It copies what they work on between this module and .NET, see `network` in
//! `dotnet/web/loader.js`.

use space3d::prelude::App;
use space3d_dotnet_client::Hooks;
use space3d_dotnet_schema::{MovementHost, Pose, Protocol};
use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::Arc;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    /// What the page gives of a multiplayer game. The numbers that stand for memory are addresses in this module's.
    pub type Network;

    /// Write the input of a tick, packed, to `to` (room for `room` bytes) and give its length.
    #[wasm_bindgen(method)]
    fn sample(this: &Network, to: u32, room: u32) -> u32;

    /// The arguments of `space3d_dotnet_schema::MoveFn`, and what it gives back.
    #[wasm_bindgen(method)]
    fn movement(
        this: &Network,
        movement: u32,
        input: u32,
        input_length: u32,
        pose: u32,
        state: u32,
        state_length: u32,
        dt: f32,
        error: u32,
        error_room: u32,
    ) -> u32;
}

thread_local! {
    /// What the game shares on the network, until the engine's app has it.
    static PROTOCOL: RefCell<Option<Arc<Protocol>>> = const { RefCell::new(None) };
    static PAGE: RefCell<Option<Network>> = const { RefCell::new(None) };
}

/// Make the game that [`start`](crate::start) runs a multiplayer one: `protocol` is what it shares, as
/// `NetProtocol` of the C# library describes it, and `page` runs its input and movement functions. Call it before
/// `start`.
#[wasm_bindgen]
pub fn network(protocol: &[u8], page: Network) -> Result<(), JsError> {
    PROTOCOL.set(Some(Protocol::parse(protocol).map_err(|error| JsError::new(&error))?));
    PAGE.set(Some(page));
    Ok(())
}

/// Put the client on the engine's app when the page made the game a multiplayer one, before the bridge.
pub(crate) fn add(app: &mut App) {
    let Some(protocol) = PROTOCOL.take() else {
        return;
    };
    // SAFETY: the browser runs everything on one thread, `movement` takes what it needs from that thread, and the
    // page catches whatever C# throws.
    let movement = unsafe { MovementHost::new(movement, std::ptr::null_mut()) };
    let input = Box::new(|to: &mut [u8]| {
        PAGE.with_borrow(|page| match page {
            Some(page) => page.sample(to.as_mut_ptr() as u32, to.len() as u32) as usize,
            None => 0,
        })
    });
    space3d_dotnet_client::add(app, protocol, Hooks { movement, input });
    space3d_dotnet_online::add(app);
}

/// A `space3d_dotnet_schema::MoveFn` that the page runs.
///
/// # Safety
///
/// The pointers hold what `MoveFn` says, as the engine gives them.
unsafe extern "C" fn movement(
    _context: *mut c_void,
    movement: u32,
    input: *const u8,
    input_length: u32,
    pose: *mut Pose,
    state: *mut u8,
    state_length: u32,
    dt: f32,
    error: *mut u8,
    error_room: u32,
) -> u32 {
    PAGE.with_borrow(|page| {
        page.as_ref().map_or(0, |page| {
            page.movement(
                movement,
                input as u32,
                input_length,
                pose as u32,
                state as u32,
                state_length,
                dt,
                error as u32,
                error_room,
            )
        })
    })
}
