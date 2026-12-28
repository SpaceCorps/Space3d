//! Accounts for multiplayer games written in C#: where the server is, who the player is, and the way into a room.
//!
//! `Net.Connect("https://host")` of a game is a guest account at the server's player service, kept on this device by
//! a random secret ([`Device`]), and a place in a room by quick play, joined with the ticket that the service gives.
//! `Net.Match` is a place in the queue of a mode instead, and the room of the match that the service makes.
//! `Net.Host` and `Net.Join` are a lobby, where friends who have its code wait until its host starts it, and then the
//! room that the service makes for them.
//! The engine's client of that room is `space3d-dotnet-client`. Nothing here is for the developer's `ws://` address.
//! `Net.Load`, `Net.Save` and `Net.Name` are the account's saved data and name, `Net.Leaderboard` and `Net.MyScore` the
//! server's leaderboards, and `Net.DeleteAccount` the end of the account: each works with a room or without one.
//!
//! [`add`] answers `NET_SIGN_IN`, `NET_MATCH`, `NET_HOST`, `NET_JOIN`, `NET_READY`, `NET_START_LOBBY`,
//! `NET_SIGN_OUT`, `NET_ACCOUNT`, `NET_LOBBY_STATE`, `NET_LOAD`, `NET_SAVE`, `NET_NAME`, `NET_LEADERBOARD`,
//! `NET_MY_SCORE`, `NET_DELETE_ACCOUNT` and `NET_DATA`, and takes one step a frame: nothing waits.

mod account;
mod address;
mod device;
mod lobby;
mod name;
mod requests;
mod saves;
mod signer;
mod way;

pub use account::{Account, Trouble, sign_in};
pub use address::Address;
pub use device::{Device, Secret};
pub use name::clean_name;

use space3d_core::{App, Stage};
use space3d_dotnet_host::extend;

/// Add the sign-in to an app that has the client of `space3d-dotnet-client`, after it.
pub fn add(app: &mut App) {
    app.insert_resource(way::Way::default());
    extend(app, requests::Requests);
    // After the client took stock of what came from the server.
    app.add_system_ordered(Stage::PreUpdate, 2, "net::online", requests::drive);
}
