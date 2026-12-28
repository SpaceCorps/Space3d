//! The protocol of a multiplayer game written in C#, as the engine replicates it.
//!
//! The C# library describes a game's input, its replicated structs, its messages and its movement functions
//! ([`Protocol::parse`] reads that description). [`install`] registers them with `space3d-replication`, on the server
//! and on a client alike, so both speak of the same things. Every registered name carries a hash of its layout: a
//! client and a server built from different code are refused at the handshake.
//!
//! The engine needs a Rust type for every replicated type and message, and games have none. So there are numbered
//! slots ([`StateSlot`], [`MessageSlot`]) that hold the bytes of one, and [`state_slot!`] and [`message_slot!`]
//! turn a number into the type.

mod description;
mod layout;
mod movement;
mod register;
mod slots;

pub use description::{
    MAX_INPUT_BYTES, MAX_MESSAGE_BYTES, MAX_MOVEMENTS, MAX_STATE_BYTES, Message, Movement, Protocol, State,
};
pub use layout::{Field, Kind, Layout};
pub use movement::{MoveFn, MovementHost, MovementProblem, Pose};
pub use register::install;
pub use slots::{
    CsInput, Look, MESSAGE_SLOTS, MessageSlot, STATE_SLOTS, StateSlot, input_of, remove_state, set_state, state_of,
};
