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
pub const ABI: u32 = 5;

/// What [`LoadedFn`] is told: the value is there, nothing is saved, or it could not be read.
pub const LOADED_VALUE: u32 = 0;
pub const LOADED_NOTHING: u32 = 1;
pub const LOADED_FAILED: u32 = 2;

/// What a new room is made from.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct RoomInfo {
    pub room: u64,
    /// The room's own seed for random numbers.
    pub seed: u64,
    pub tick_hz: f64,
    pub max_players: u32,
    /// The room's mode, `mode_len` bytes of UTF-8.
    pub mode: *const u8,
    pub mode_len: u32,
    /// 1 for the room of a lobby: its players gathered by a code.
    pub lobby: u32,
}

/// A mode of the game, as a `[NetMode]` of it says.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ModeEntry {
    /// The name, `name_len` bytes of UTF-8: 1 to 32 of `A-Z a-z 0-9 _ . -`.
    pub name: *const u8,
    pub name_len: u32,
    /// The teams of a room; 0: none, and its players are each on their own.
    pub teams: u32,
    /// The players of a team, or of a room without teams.
    pub team_size: u32,
}

/// One line of the results of a match ([`s3ds_end_match`]).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct MatchPlayer {
    pub player: u64,
    pub score: i64,
    /// 1 is the winner; 0: not placed.
    pub place: u32,
    /// -1: no team.
    pub team: i32,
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
/// A player came: their name, the team that their ticket names (-1: none) and their rating (1500 when unknown).
pub type JoinedFn = unsafe extern "C" fn(
    room: *mut c_void,
    ctx: *mut c_void,
    player: u64,
    name: *const u8,
    name_len: u32,
    team: i32,
    rating: f64,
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

/// The answer of `s3ds_load`, by its `request`: `found` is [`LOADED_VALUE`] (`value` is the text),
/// [`LOADED_NOTHING`] or [`LOADED_FAILED`].
pub type LoadedFn = unsafe extern "C" fn(
    room: *mut c_void,
    ctx: *mut c_void,
    player: u64,
    request: u32,
    found: u32,
    value: *const u8,
    len: u32,
    error: *mut u8,
    error_room: u32,
) -> u32;

/// What the C# program gives: the protocol and the modes of its game, and functions into it. The protocol and the
/// modes are only read by [`crate::CsGame::new`]; the functions and `context` have to be valid for as long as the
/// server runs.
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
    pub loaded: LoadedFn,
    /// Its context is [`Self::context`]: the movement is the same in every room.
    pub movement: MoveFn,
    /// The modes of the game, `mode_count` of them; with none it has the one mode "play", of 16 players.
    pub modes: *const ModeEntry,
    pub mode_count: u32,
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

/// Ask for what is saved of a player under `key`: `loaded` answers in a later tick, with `request`. 1 if it is a
/// player and a key.
///
/// # Safety
///
/// As [`Callbacks`] documents for `ctx`; `key` is valid for `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3ds_load(ctx: *mut c_void, player: u64, key: *const u8, len: u32, request: u32) -> u32 {
    // SAFETY: promised by the caller.
    unsafe {
        let key = slice(key, len);
        on(ctx, 0, |room| u32::from(room.data.load(player, key, request)))
    }
}

/// Write `value` for a player under `key`, after this tick. 1 if it is a player, a key and a text of at most 16 KiB.
///
/// # Safety
///
/// As [`Callbacks`] documents for `ctx`; `key` and `value` are valid for their lengths.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3ds_save(
    ctx: *mut c_void,
    player: u64,
    key: *const u8,
    key_len: u32,
    value: *const u8,
    value_len: u32,
) -> u32 {
    // SAFETY: promised by the caller.
    unsafe {
        let (key, value) = (slice(key, key_len), slice(value, value_len));
        on(ctx, 0, |room| u32::from(room.data.save(player, key, value)))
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

/// Put a player's score on the leaderboard `board`, after this tick; a board keeps each player's highest, so only one
/// that is higher than the room's earlier ones goes out. 1 if it is a player and a key.
///
/// # Safety
///
/// As [`Callbacks`] documents for `ctx`; `board` is valid for `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3ds_submit_score(
    ctx: *mut c_void,
    player: u64,
    board: *const u8,
    len: u32,
    score: i64,
) -> u32 {
    // SAFETY: promised by the caller.
    unsafe {
        let board = slice(board, len);
        on(ctx, 0, |room| u32::from(room.submit_score(player, board, score)))
    }
}

/// The match of the room is over: its result goes to the player service after this tick, which records one for each
/// match of the room and rates it once, and the room takes no new players. `winning_team` is -1 for none. 1 if the
/// lines are results: players, places of at most 65535, teams of at most 65535.
///
/// # Safety
///
/// As [`Callbacks`] documents for `ctx`; `players` is valid for reading `count` of them.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3ds_end_match(
    ctx: *mut c_void,
    players: *const MatchPlayer,
    count: u32,
    winning_team: i32,
) -> u32 {
    // SAFETY: promised by the caller.
    unsafe {
        let players = if count == 0 || players.is_null() {
            &[]
        } else {
            std::slice::from_raw_parts(players, count as usize)
        };
        on(ctx, 0, |room| u32::from(room.end_match(players, winning_team)))
    }
}

/// Close the room after this tick: its players are disconnected for good, with `why`, and `left` is called for each.
/// 1 if the room is there.
///
/// # Safety
///
/// As [`Callbacks`] documents for `ctx`; `why` is valid for `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3ds_close(ctx: *mut c_void, why: *const u8, len: u32) -> u32 {
    // SAFETY: promised by the caller.
    unsafe {
        let why = slice(why, len);
        on(ctx, 0, |room| {
            room.close(why);
            1
        })
    }
}

/// 1 while new players are let into the room.
///
/// # Safety
///
/// As [`Callbacks`] documents for `ctx`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3ds_is_open(ctx: *mut c_void) -> u32 {
    // SAFETY: promised by the caller.
    unsafe { on(ctx, 0, |room| u32::from(room.is_open())) }
}

/// Whether new players are let into the room (0: not). A server that stops keeps its rooms closed, and a room whose
/// match ended stays closed.
///
/// # Safety
///
/// As [`Callbacks`] documents for `ctx`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn s3ds_set_open(ctx: *mut c_void, open: u32) {
    // SAFETY: promised by the caller.
    unsafe { on(ctx, (), |room| room.set_open(open != 0)) }
}
