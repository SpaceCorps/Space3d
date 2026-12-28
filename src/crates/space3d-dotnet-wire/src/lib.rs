//! The memory that Rust, C# and JavaScript share, written by hand here and nowhere else.
//!
//! `space3d-dotnet-gen` turns the tables of this crate into `Wire.g.cs`, `wire.g.js` and
//! `dotnet/docs/wire.md`. [`layout_hash`] is the same number in all of them; a game does not start when
//! two halves have different ones.
//!
//! Each half holds one region of [`REGION_BYTES`] bytes at an address of its own:
//!
//! | offset | what | direction |
//! | --- | --- | --- |
//! | 0 | [`Header`] | engine to C# |
//! | [`ACTIONS_AT`] | [`Action`] x [`MAX_ACTIONS`] | engine to C# |
//! | [`EVENTS_AT`] | [`Event`] x [`MAX_EVENTS`] | engine to C# |
//! | [`ROWS_AT`] | [`Row`] x [`MAX_ROWS`] | both ways |
//! | [`OUT_AT`] | [`Out`], then [`COMMAND_BYTES`] of commands | C# to engine |
//! | [`CALL_AT`] | [`CALL_BYTES`] for the request and the reply of a direct call | both ways |
//!
//! Only 32-bit values, so there is no padding.

/// The type of a field: how many 32-bit values, and of which sort.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// `u32`
    U32,
    /// `f32`
    F32,
    /// three `f32`
    Vec3,
    /// four `f32`
    Quat,
}

/// One field of a block.
#[derive(Clone, Copy, Debug)]
pub struct Field {
    /// Name, as in Rust.
    pub name: &'static str,
    /// What it holds.
    pub kind: Kind,
    /// Bytes from the start of the block.
    pub offset: usize,
}

/// One `#[repr(C)]` struct, described.
#[derive(Clone, Copy, Debug)]
pub struct Block {
    /// Name, as in Rust.
    pub name: &'static str,
    /// Size in bytes.
    pub size: usize,
    /// Its fields, in order.
    pub fields: &'static [Field],
}

/// An operation: a command (no answer) or a direct call (with one).
#[derive(Clone, Copy, Debug)]
pub struct Op {
    /// Name of the constant.
    pub name: &'static str,
    /// Its number.
    pub number: u32,
    /// Arguments in order, and `->` with the answer of a call. Part of the hash.
    pub args: &'static str,
}

macro_rules! kind {
    (u32) => {
        Kind::U32
    };
    (f32) => {
        Kind::F32
    };
    ([f32; 3]) => {
        Kind::Vec3
    };
    ([f32; 4]) => {
        Kind::Quat
    };
}

macro_rules! block {
    ($(#[$m:meta])* $name:ident, $table:ident { $( $(#[$d:meta])* $field:ident : $ty:tt ),* $(,)? }) => {
        $(#[$m])*
        #[repr(C)]
        #[derive(Clone, Copy, Debug, Default, PartialEq)]
        pub struct $name { $( $(#[$d])* pub $field: $ty ),* }
        #[doc = concat!("The layout of [`", stringify!($name), "`].")]
        pub const $table: Block = Block {
            name: stringify!($name),
            size: size_of::<$name>(),
            fields: &[$( Field {
                name: stringify!($field),
                kind: kind!($ty),
                offset: std::mem::offset_of!($name, $field),
            } ),*],
        };
    };
}

block! {
    /// What C# is told before each tick.
    Header, HEADER {
        /// [`layout_hash`], lower half.
        hash_low: u32,
        /// [`layout_hash`], upper half.
        hash_high: u32,
        /// Fixed ticks since the game started.
        tick: u32,
        /// Frames since the page started.
        frame: u32,
        /// Seconds of one fixed tick.
        step: f32,
        /// Rows up to here can be in use.
        rows_used: u32,
        /// Events of this tick.
        events_used: u32,
        /// Events that did not fit: they come with the next ticks.
        events_waiting: u32,
        /// Where the mouse was last, in pixels from the left.
        mouse_x: f32,
        /// The same from the top.
        mouse_y: f32,
        /// How wide the picture of the game is, in pixels.
        width: f32,
        /// How high it is.
        height: f32,
        /// [`APP_RUNS`] on a tick. With [`APP_PAUSED`] or [`APP_RESUMED`] the rules run for that news alone: no
        /// tick.
        app_state: u32,
    }
}

block! {
    /// One named action: a stick (`x`, `y`) or a button (`x`).
    Action, ACTION {
        /// To the right, or how far a button is down.
        x: f32,
        /// Up, away from the player.
        y: f32,
        /// [`HELD`], [`PRESSED`], [`RELEASED`].
        bits: u32,
        /// Not used.
        spare: u32,
    }
}

block! {
    /// Something that happened between two things in the physics step before this tick.
    Event, EVENT {
        /// [`TOUCH_BEGAN`] or [`TOUCH_ENDED`].
        kind: u32,
        /// Slot of the first thing.
        a_slot: u32,
        /// Its generation.
        a_generation: u32,
        /// Slot of the second thing.
        b_slot: u32,
        /// Its generation.
        b_generation: u32,
        /// Not used.
        spare: u32,
    }
}

block! {
    /// One thing that C# can name. The number of the row is its slot.
    Row, ROW {
        /// World position.
        position: [f32; 3],
        /// [`ALIVE`], [`BODY`].
        flags: u32,
        /// Rotation: x, y, z, w.
        rotation: [f32; 4],
        /// Scale.
        scale: [f32; 3],
        /// What C# wrote: [`CHANGED_POSITION`] and so on. The engine clears it.
        changed: u32,
        /// Metres per second.
        velocity: [f32; 3],
        /// Goes up each time the slot is given to another thing.
        generation: u32,
        /// Radians per second.
        spin: [f32; 3],
        /// Not used.
        spare: u32,
    }
}

block! {
    /// What C# hands back after each tick; the commands follow it.
    Out, OUT {
        /// Bytes of commands.
        commands_used: u32,
        /// Not 0 when at least one row was changed.
        rows_changed: u32,
        /// Rows up to here can be in use.
        rows_used: u32,
        /// Not used.
        spare: u32,
    }
}

/// Every block, in the order of the hash.
pub const BLOCKS: [Block; 5] = [HEADER, ACTION, EVENT, ROW, OUT];

macro_rules! numbers {
    ($(#[$m:meta])* $table:ident { $( $(#[$d:meta])* $name:ident = $value:expr ),* $(,)? }) => {
        $( $(#[$d])* pub const $name: u32 = $value; )*
        $(#[$m])*
        pub const $table: &[(&str, u32)] = &[$( (stringify!($name), $value) ),*];
    };
}

const fn align16(n: usize) -> usize {
    n.next_multiple_of(16)
}

numbers! {
    /// Sizes, places and bits.
    NUMBERS {
        /// Actions that a game can bind.
        MAX_ACTIONS = 32,
        /// Events in one tick. More of them wait for the next one.
        MAX_EVENTS = 1024,
        /// Things that C# can name at once.
        MAX_ROWS = 16384,
        /// Room for commands between two flushes.
        COMMAND_BYTES = 256 * 1024,
        /// Room for the request, and for the reply, of a direct call.
        CALL_BYTES = 64 * 1024,
        /// Start of the actions.
        ACTIONS_AT = align16(size_of::<Header>()) as u32,
        /// Start of the events.
        EVENTS_AT = ACTIONS_AT + MAX_ACTIONS * size_of::<Action>() as u32,
        /// Start of the rows.
        ROWS_AT = align16((EVENTS_AT + MAX_EVENTS * size_of::<Event>() as u32) as usize) as u32,
        /// Start of [`Out`].
        OUT_AT = ROWS_AT + MAX_ROWS * size_of::<Row>() as u32,
        /// Start of the commands.
        COMMANDS_AT = OUT_AT + size_of::<Out>() as u32,
        /// Start of the call buffer.
        CALL_AT = COMMANDS_AT + COMMAND_BYTES,
        /// Everything.
        REGION_BYTES = CALL_AT + CALL_BYTES,

        /// An action is down.
        HELD = 1,
        /// It went down since the last tick.
        PRESSED = 2,
        /// It went up since the last tick.
        RELEASED = 4,

        /// Two things began to touch.
        TOUCH_BEGAN = 1,
        /// Two things stopped touching.
        TOUCH_ENDED = 2,

        /// The row belongs to a thing that is there.
        ALIVE = 1,
        /// It has a dynamic body, so `velocity` and `spin` mean something.
        BODY = 2,

        /// C# wrote the position.
        CHANGED_POSITION = 1,
        /// C# wrote the rotation.
        CHANGED_ROTATION = 2,
        /// C# wrote the scale.
        CHANGED_SCALE = 4,
        /// C# wrote the velocity.
        CHANGED_VELOCITY = 8,
        /// C# wrote the spin.
        CHANGED_SPIN = 16,

        /// Part of an action: the button itself.
        PART_BUTTON = 0,
        /// Part of a stick.
        PART_LEFT = 1,
        /// Part of a stick.
        PART_RIGHT = 2,
        /// Part of a stick.
        PART_UP = 3,
        /// Part of a stick.
        PART_DOWN = 4,
        /// The whole stick: a finger, dragged from where it came down. It has no key.
        PART_DRAG = 5,

        /// A value in a scene file: true or false, as 1 or 0.
        VALUE_BOOL = 0,
        /// A number.
        VALUE_NUMBER = 1,
        /// Text.
        VALUE_TEXT = 2,
        /// A list of numbers: how many, then each.
        VALUE_NUMBERS = 3,

        /// Where a text stands on the screen.
        CORNER_TOP_LEFT = 0,
        /// Where a text stands on the screen.
        CORNER_TOP_RIGHT = 1,
        /// Where a text stands on the screen.
        CORNER_BOTTOM_LEFT = 2,
        /// Where a text stands on the screen.
        CORNER_BOTTOM_RIGHT = 3,
        /// Where a text stands on the screen.
        CORNER_CENTRE = 4,

        /// The rules run for a tick.
        APP_RUNS = 0,
        /// The app left the screen, as on a phone: no tick comes until it is back.
        APP_PAUSED = 1,
        /// The app is back.
        APP_RESUMED = 2,

        /// The connection of a multiplayer game: not connected.
        NET_OFFLINE = 0,
        /// Connecting, or the things of the room are still coming.
        NET_CONNECTING = 1,
        /// In the room.
        NET_ONLINE = 2,
        /// The link broke, and the player comes back into the room.
        NET_RECONNECTING = 3,
        /// Looking for a match (NET_MATCH): not in a room yet.
        NET_SEARCHING = 4,
        /// In a lobby (NET_HOST, NET_JOIN), until its host starts it.
        NET_LOBBY = 5,

        /// A record of `NET_POLL`: a thing came (`id, mine, name, look, position, rotation, scale`).
        NET_CAME = 1,
        /// A thing is gone (`id`).
        NET_WENT = 2,
        /// The name of a thing, or whose it is, changed (`id, mine, name`).
        NET_CHANGED = 3,
        /// A message arrived (`message, length, bytes`).
        NET_MESSAGE = 4,

        /// An answer of `NET_DATA`: it did not work, and the text says why.
        DATA_FAILED = 0,
        /// The text is what was loaded.
        DATA_VALUE = 1,
        /// The value is saved, or nothing was saved under the key.
        DATA_DONE = 2,
        /// The rows of a leaderboard follow in place of the text.
        DATA_SCORES = 3,
    }
}

macro_rules! counts {
    ($(#[$m:meta])* $name:ident, $table:ident { $( $(#[$d:meta])* $field:ident ),* $(,)? }) => {
        $(#[$m])*
        #[repr(C)]
        #[derive(Clone, Copy, Debug, Default)]
        pub struct $name { $( $(#[$d])* pub $field: f64 ),* }
        #[doc = concat!("The names in [`", stringify!($name), "`], in order.")]
        pub const $table: &[&str] = &[$( stringify!($field) ),*];
    };
}

counts! {
    /// What the last tick cost and what there is, for the shells and the tests. It is not in
    /// the shared memory; it keeps its address, so a page can read it at any time. Times are in milliseconds.
    Counts, COUNTS {
        /// Ticks since the page started.
        ticks,
        /// Writing header, input, events and rows.
        pack,
        /// The other half, with the way there and back.
        rules,
        /// Doing the commands.
        commands,
        /// Reading the changed rows.
        rows,
        /// The whole frame before this one, on this thread.
        frame,
        /// Things that C# can name.
        things,
        /// Entities of the engine.
        entities,
        /// Bodies in the physics world.
        bodies,
        /// Meshes on the GPU.
        meshes,
        /// Sounds that C# started.
        sounds,
        /// Sounds that play now.
        sounding,
        /// Commands and rows for things that were gone already.
        stale,
        /// Values that were no numbers, and were dropped.
        not_finite,
    }
}

macro_rules! ops {
    ($( $(#[$d:meta])* $name:ident = $number:literal, $args:literal; )*) => {
        $( $(#[$d])* pub const $name: u32 = $number; )*
        /// Every operation.
        pub const OPS: &[Op] = &[$( Op { name: stringify!($name), number: $number, args: $args } ),*];
    };
}

// A command is `op | words << 16` (words after this one), then its arguments. Text is its length in
// bytes, then UTF-8 filled up to four bytes. A call has the same arguments without the first word.
ops! {
    /// Spawn a scene file into slots that C# chose.
    SPAWN = 1, "path text, placed u32, at vec3, count u32, count x (slot u32, generation u32)";
    /// Remove a thing.
    DESPAWN = 2, "slot u32, generation u32";
    /// Give a thing another colour (linear).
    COLOUR = 3, "slot u32, generation u32, red f32, green f32, blue f32, alpha f32";
    /// Play a sound file once.
    SOUND = 4, "path text, volume f32, pitch f32";
    /// Show, change or (empty) remove a text on the screen.
    TEXT = 5, "name text, value text, corner u32, size f32, red f32, green f32, blue f32, alpha f32";
    /// Bind a key to a part of an action, or (`PART_DRAG`, no key) a finger to a stick.
    BIND = 6, "action u32, part u32, key text";
    /// Light from everywhere.
    AMBIENT = 7, "red f32, green f32, blue f32, intensity f32";
    /// Write a line to the engine's log.
    LOG = 8, "level u32, line text";
    /// Join a room of a multiplayer game.
    NET_CONNECT = 9, "url text, name text";
    /// Leave it.
    NET_LEAVE = 10, "";
    /// Send a message to the server.
    NET_SEND = 11, "message u32, length u32, bytes";
    /// These things are what a networked thing looks like: they move with it from where they stand around `at`.
    NET_BIND = 12, "id u32, at vec3, count u32, count x (slot u32, generation u32)";
    /// Sign in at a server with accounts (`https://host`), find a room by quick play in the mode and join it. An
    /// empty name keeps the account's own, an empty profile takes the first that no running copy holds; the folder
    /// keeps the account on a desktop, and is empty on the web.
    NET_SIGN_IN = 13, "url text, name text, profile text, folder text, mode text";
    /// Stop that (or a NET_MATCH, NET_HOST or NET_JOIN): leave the room that it joined or the lobby, or give up the
    /// search.
    NET_SIGN_OUT = 14, "";
    /// Read a key of the player's saved data, signing in as NET_SIGN_IN would when need be; no room is needed. The
    /// answer, with the same id, comes by NET_DATA.
    NET_LOAD = 15, "url text, name text, profile text, folder text, id u32, key text";
    /// Keep a text under a key of the player's saved data, likewise.
    NET_SAVE = 16, "url text, name text, profile text, folder text, id u32, key text, value text";
    /// The account takes this name; without a sign-in, the next one does.
    NET_NAME = 17, "url text, name text, profile text, folder text";
    /// Read the best `top` players of a leaderboard, signing in as NET_LOAD does; the rows come by NET_DATA.
    NET_LEADERBOARD = 18, "url text, name text, profile text, folder text, id u32, board text, top u32";
    /// Read the player's own row of a leaderboard, likewise: one row, or none while they are not on it.
    NET_MY_SCORE = 19, "url text, name text, profile text, folder text, id u32, board text";
    /// Sign in as NET_SIGN_IN does, look for a match of the mode, and join its room. Its status is NET_SEARCHING until
    /// there is one; a match that is lost, or not found, ends as NET_OFFLINE.
    NET_MATCH = 20, "url text, name text, profile text, folder text, mode text";
    /// Sign in as NET_SIGN_IN does, make a lobby of the mode for at most so many players, and wait in it. Its status is
    /// NET_LOBBY, and NET_LOBBY_STATE says who is in it; once its host starts it, the player joins its room. A lobby
    /// room that is lost ends as NET_OFFLINE.
    NET_HOST = 21, "url text, name text, profile text, folder text, mode text, most u32";
    /// Likewise, but join the lobby that has this code.
    NET_JOIN = 22, "url text, name text, profile text, folder text, code text";
    /// In a lobby: whether the player is ready. Elsewhere it does nothing.
    NET_READY = 23, "ready u32";
    /// In a lobby that the player hosts: start it, so that everyone goes into one room. Elsewhere it does nothing.
    NET_START_LOBBY = 24, "";
    /// Put a button on the screen for an action, or change it; an empty label takes it away.
    SCREEN_BUTTON = 25, "action u32, corner u32, label text";
    /// Close the window, or on Android the app. An iPhone app and a web page stay.
    QUIT = 26, "";
    /// Delete the player's account and what the server keeps about them, signing in as NET_LOAD does; the device
    /// forgets the account's secret, and the room or lobby that a sign-in of that account joined is left. Calls for the
    /// account that are asked before the answer fail. The answer, DATA_DONE or DATA_FAILED, comes by NET_DATA.
    NET_DELETE_ACCOUNT = 27, "url text, name text, profile text, folder text, id u32";

    /// What a scene file holds. It can be longer than one answer: ask again from where the last one ended.
    DESCRIBE = 64, "path text, from u32 -> length u32, then the bytes that fit of: count u32, count x (name text, body u32, position vec3, rotation quat, scale vec3, components u32, components x (name text, fields u32, fields x (name text, value)))";
    /// Cast one ray or many.
    RAYS = 65, "count u32, count x (origin vec3, direction vec3, longest f32, ignored slot + 1 u32) -> count x (hit slot + 1 u32, generation u32, distance f32, point vec3, normal vec3)";
    /// Do the commands so far now, because the buffer is full.
    FLUSH = 66, "-> nothing";
    /// The state of the connection, and what happened since the last question. Ask again while `more` is not 0.
    NET_POLL = 67, "-> status u32, more u32, player lo u32, player hi u32, reason text, then records (NET_CAME, NET_WENT, NET_CHANGED, NET_MESSAGE)";
    /// A replicated struct of a networked thing, with entities as the numbers of the network.
    NET_STATE = 68, "id u32, state u32 -> there u32, then the bytes";
    /// The sign-in of a server with accounts. While `owns` is 1, its status (NET_OFFLINE and the others) and reason
    /// count, not those of NET_POLL. The name is the player's as the server has it, empty until signed in; `waited` is
    /// how long the search for a match has been, in seconds (0 when there is none); `lobby` is 0 when the player is in
    /// no lobby, and otherwise a number that changes whenever NET_LOBBY_STATE says something else.
    NET_ACCOUNT = 69, "-> owns u32, status u32, reason text, name text, waited f32, lobby u32";
    /// The next answer of a NET_LOAD, a NET_SAVE, a NET_LEADERBOARD, a NET_MY_SCORE or a NET_DELETE_ACCOUNT, if there is
    /// one; the outcome is DATA_FAILED or another of those. DATA_SCORES gives rows in place of the text, best first.
    NET_DATA = 70, "-> there u32, id u32, outcome u32, then text, or for DATA_SCORES: count u32, count x (rank lo u32, rank hi u32, score lo u32, score hi u32, me u32, name text)";
    /// The lobby that the player is in: its code, whether they host it, how many it takes, their own account's number,
    /// and who is in it, in the order they came.
    NET_LOBBY_STATE = 71, "-> there u32, then code text, hosting u32, most u32, me lo u32, me hi u32, count u32, count x (player lo u32, player hi u32, ready u32, host u32, name text)";
}

/// A 64-bit number (FNV-1a) over all of the above.
pub fn layout_hash() -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut eat = |bytes: &[u8]| {
        for byte in bytes.iter().chain(&[0xff]) {
            hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for block in BLOCKS {
        eat(block.name.as_bytes());
        eat(&(block.size as u32).to_le_bytes());
        for field in block.fields {
            eat(field.name.as_bytes());
            eat(&[field.kind as u8]);
            eat(&(field.offset as u32).to_le_bytes());
        }
    }
    for (name, value) in NUMBERS {
        eat(name.as_bytes());
        eat(&value.to_le_bytes());
    }
    for op in OPS {
        eat(op.name.as_bytes());
        eat(&op.number.to_le_bytes());
        eat(op.args.as_bytes());
    }
    for name in COUNTS {
        eat(name.as_bytes());
    }
    hash
}
