//! Accounts for multiplayer games written in C#: where the server is, who the player is, and the way into a room.
//!
//! `Net.Connect("https://host")` of a game is a guest account at the server's player service, kept on this device by
//! a random secret ([`Device`]), and a place in a room by quick play, joined with the ticket that the service gives.
//! The engine's client of that room is `space3d-dotnet-client`. Nothing here is for the developer's `ws://` address.

mod account;
mod address;
mod device;
mod name;

pub use account::{Account, Trouble, sign_in};
pub use address::Address;
pub use device::Device;
pub use name::clean_name;
