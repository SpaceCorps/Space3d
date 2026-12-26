//! What C# and this library call of each other (`dotnet/src/Space3d.Server/Native.cs`).
//!
//! C# functions return 0, or the length of the text of an error that they wrote to `error`. They must not unwind.
//! Every function may be called from any thread, and functions of different rooms at once. A `ctx` is only valid on
//! the thread and for the time of the call that got it.

use crate::room::RoomCtx;
use space3d_dotnet_schema::{MoveFn, Pose};
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};

/// The version of this interface. C# refuses another one.
pub const ABI: u32 = 1;

/// What a new room is made from.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct RoomInfo {
    pub room: u64,
    /// The room's own seed for random numbers.
    pub seed: u64,
    pub tick_hz: f64,
    pub max_players: u32,
}

pub type RoomNewFn = unsafe extern "C" fn(
    context: *mut c_void,
    info: *const RoomInfo,
    room: *mut *mut c_void,
    error: *mut u8,
    error_room: u32,
) -> u32;
pub type RoomFreeFn = unsafe extern "C" fn(room: *mut c_void);
/// Start, and a tick (`what` is the tick then).
pub type RoomCallFn =
    unsafe extern "C" fn(room: *mut c_void, ctx: *mut c_void, what: u32, error: *mut u8, error_room: u32) -> u32;
pub type JoinedFn = unsafe extern "C" fn(
    room: *mut c_void,
    ctx: *mut c_void,
    player: u64,
    name: *const u8,
    name_len: u32,
    error: *mut u8,
    error_room: u32,
) -> u32;
pub type LeftFn =
    unsafe extern "C" fn(room: *mut c_void, ctx: *mut c_void, player: u64, error: *mut u8, error_room: u32) -> u32;
/// A message of the protocol; entities in it are those of this room.
pub type MessageFn = unsafe extern "C" fn(
    room: *mut c_void,
    ctx: *mut c_void,
    player: u64,
    message: u32,
    bytes: *const u8,
    len: u32,
    error: *mut u8,
    error_room: u32,
) -> u32;

/// What the C# program gives: the protocol of its game and functions into it. The protocol is only read by
/// [`crate::CsGame::new`]; the functions and `context` have to be valid for as long as the server runs.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Callbacks {
    /// `size_of::<Callbacks>()`, so that another version is noticed.
    pub size: u32,
    pub protocol_len: u32,
    pub protocol: *const u8,
    pub context: *mut c_void,
    pub room_new: RoomNewFn,
    pub room_free: RoomFreeFn,
    pub start: RoomCallFn,
    pub joined: JoinedFn,
    pub left: LeftFn,
    pub message: MessageFn,
    pub tick: RoomCallFn,
    /// Its context is [`Self::context`]: the movement is the same in every room.
    pub movement: MoveFn,
}

/// The version of the interface ([`ABI`]).
#[unsafe(no_mangle)]
pub extern "C" fn s3ds_abi() -> u32 {
    ABI
}

/// Run the server until it has drained, with the program's arguments (without its name), each ending in a 0 byte.
/// `game` may only be null for `healthcheck` and the flags that print. Returns the exit code.
///
/// # Safety
///
/// `game` is null or a [`Callbacks`] whose protocol, functions and context are valid as documented there, and `args`
/// is valid for `args_len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3ds_run(game: *const Callbacks, args: *const u8, args_len: u32) -> i32 {
    // SAFETY: promised by the caller.
    let (game, args) = unsafe { (game.as_ref().copied(), slice(args, args_len)) };
    catch_unwind(AssertUnwindSafe(|| i32::from(crate::run::run(game, args)))).unwrap_or(2)
}

/// # Safety
///
/// `bytes` is valid for `len` bytes, or `len` is 0.
unsafe fn slice<'a>(bytes: *const u8, len: u32) -> &'a [u8] {
    if len == 0 || bytes.is_null() {
        return &[];
    }
    // SAFETY: promised by the caller.
    unsafe { std::slice::from_raw_parts(bytes, len as usize) }
}

/// # Safety
///
/// `bytes` is valid for writing `len` bytes, or `len` is 0.
unsafe fn slice_mut<'a>(bytes: *mut u8, len: u32) -> &'a mut [u8] {
    if len == 0 || bytes.is_null() {
        return &mut [];
    }
    // SAFETY: promised by the caller.
    unsafe { std::slice::from_raw_parts_mut(bytes, len as usize) }
}

/// Run `f` on the room of `ctx`; `no` without one, or if it panics (which would be a bug: a panic cannot cross into
/// C#).
///
/// # Safety
///
/// `ctx` is null, or the pointer of the call that runs now on this thread.
unsafe fn on<T: Copy>(ctx: *mut c_void, no: T, f: impl FnOnce(&mut RoomCtx<'_>) -> T) -> T {
    // SAFETY: promised by the caller.
    let Some(ctx) = (unsafe { ctx.cast::<RoomCtx<'_>>().as_mut() }) else {
        return no;
    };
    catch_unwind(AssertUnwindSafe(|| f(ctx))).unwrap_or(no)
}

/// Make a thing: what it is drawn as, where it is, who controls it (0: nobody) and its name (may be empty).
/// Gives it, or 0.
///
/// # Safety
///
/// As [`Callbacks`] documents for `ctx`; `look`, `name` and `pose` are valid for reading.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3ds_spawn(
    ctx: *mut c_void,
    look: *const u8,
    look_len: u32,
    pose: *const Pose,
    owner: u64,
    name: *const u8,
    name_len: u32,
) -> u64 {
    // SAFETY: promised by the caller.
    unsafe {
        let (look, name, pose) = (slice(look, look_len), slice(name, name_len), pose.as_ref());
        on(ctx, 0, |room| {
            pose.map_or(0, |pose| room.spawn(look, pose, owner, name))
        })
    }
}

/// Remove a thing. 1 if it was there.
///
/// # Safety
///
/// As [`Callbacks`] documents for `ctx`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3ds_despawn(ctx: *mut c_void, thing: u64) -> u32 {
    // SAFETY: promised by the caller.
    unsafe { on(ctx, 0, |room| u32::from(room.despawn(thing))) }
}

/// Where a thing is. 1 if it is there.
///
/// # Safety
///
/// As [`Callbacks`] documents for `ctx`; `pose` is valid for writing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3ds_pose(ctx: *mut c_void, thing: u64, pose: *mut Pose) -> u32 {
    // SAFETY: promised by the caller.
    unsafe {
        let pose = pose.as_mut();
        on(ctx, 0, |room| match (room.pose(thing), pose) {
            (Some(found), Some(to)) => {
                *to = found;
                1
            }
            _ => 0,
        })
    }
}

/// Move a thing. 1 if it is there and the numbers are finite.
///
/// # Safety
///
/// As [`Callbacks`] documents for `ctx`; `pose` is valid for reading.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3ds_set_pose(ctx: *mut c_void, thing: u64, pose: *const Pose) -> u32 {
    // SAFETY: promised by the caller.
    unsafe {
        let pose = pose.as_ref();
        on(ctx, 0, |room| {
            u32::from(pose.is_some_and(|pose| room.set_pose(thing, pose)))
        })
    }
}

/// Copy the replicated struct of a thing to `to`. 1 if it has one and `len` is its size.
///
/// # Safety
///
/// As [`Callbacks`] documents for `ctx`; `to` is valid for writing `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3ds_state(ctx: *mut c_void, thing: u64, state: u32, to: *mut u8, len: u32) -> u32 {
    // SAFETY: promised by the caller.
    unsafe {
        let to = slice_mut(to, len);
        on(ctx, 0, |room| u32::from(room.state(thing, state, to)))
    }
}

/// Put a replicated struct on a thing or change it. 1 if the thing is there and `len` is the struct's size.
///
/// # Safety
///
/// As [`Callbacks`] documents for `ctx`; `bytes` is valid for `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3ds_set_state(ctx: *mut c_void, thing: u64, state: u32, bytes: *const u8, len: u32) -> u32 {
    // SAFETY: promised by the caller.
    unsafe {
        let bytes = slice(bytes, len);
        on(ctx, 0, |room| u32::from(room.set_state(thing, state, bytes)))
    }
}

/// Take a replicated struct off a thing. 1 if it was on it.
///
/// # Safety
///
/// As [`Callbacks`] documents for `ctx`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3ds_remove_state(ctx: *mut c_void, thing: u64, state: u32) -> u32 {
    // SAFETY: promised by the caller.
    unsafe { on(ctx, 0, |room| u32::from(room.remove_state(thing, state))) }
}

/// Copy the input that drives a thing in this tick to `to`. 1 if a player controls it and `len` is an input's size.
///
/// # Safety
///
/// As [`Callbacks`] documents for `ctx`; `to` is valid for writing `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3ds_input(ctx: *mut c_void, thing: u64, to: *mut u8, len: u32) -> u32 {
    // SAFETY: promised by the caller.
    unsafe {
        let to = slice_mut(to, len);
        on(ctx, 0, |room| u32::from(room.input(thing, to)))
    }
}

/// Send a message to the player `to` (0: to everyone but `except`, 0 for no exception). Entities in it are those of
/// this room. 1 if it is a message that the server sends and `bytes` are one of it.
///
/// # Safety
///
/// As [`Callbacks`] documents for `ctx`; `bytes` is valid for `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3ds_send(
    ctx: *mut c_void,
    message: u32,
    to: u64,
    except: u64,
    bytes: *const u8,
    len: u32,
) -> u32 {
    // SAFETY: promised by the caller.
    unsafe {
        let bytes = slice(bytes, len);
        on(ctx, 0, |room| u32::from(room.send(message, to, except, bytes)))
    }
}

/// Disconnect a player for good. 1 if they were in the room.
///
/// # Safety
///
/// As [`Callbacks`] documents for `ctx`; `reason` is valid for `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3ds_kick(ctx: *mut c_void, player: u64, reason: *const u8, len: u32) -> u32 {
    // SAFETY: promised by the caller.
    unsafe {
        let reason = slice(reason, len);
        on(ctx, 0, |room| u32::from(room.kick(player, reason)))
    }
}
