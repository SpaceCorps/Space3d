//! The network client of a multiplayer game written in C#, for the program that plays it.
//!
//! [`add`] puts the engine's client replication on an app of the bridge, and answers what C# asks of it: join a
//! room and leave it, the things that came and went, the messages, the replicated structs. C# makes the entities
//! that show a thing and binds them to it; they move with the thing, smoothed by the engine's interpolation and,
//! for the player's own thing, predicted with the game's movement function. Once a tick C# samples the input.
//!
//! C# names the address of a room itself on the developer's `ws://` path; a server with accounts gives it, with a
//! ticket, to `space3d-dotnet-online`, which hands it on with [`join`].
//!
//! Without this the bridge knows nothing of a network, and a game plays as before.

mod follow;
mod pace;
mod requests;
mod session;

use space3d::core::{App, Stage, SystemCtx};
use space3d::platform::Input;
use space3d_dotnet_host::{Bridge, during, extend};
use space3d_dotnet_schema::{CsInput, MAX_INPUT_BYTES, MovementHost, Protocol, install};
use space3d_replication::AppReplicationExt;
use space3d_replication::client::{ClientConfig, ClientReplicationPlugin, ConnectTarget, NetClient};
use std::sync::Arc;

use requests::Requests;
use session::Session;

/// Writes the input of this tick, packed, into the buffer and gives its length.
pub type ReadInput = Box<dyn FnMut(&mut [u8]) -> usize + Send>;

/// What the program around the game gives: the two functions of C# that run inside the engine's ticks.
pub struct Hooks {
    /// Runs the game's movement functions, on the server's ticks that this player predicts.
    pub movement: MovementHost,
    pub input: ReadInput,
}

/// Join the room at `url` with the ticket that a player service gave for it, in place of the room there is.
pub fn join(ctx: &mut SystemCtx, url: &str, ticket: &str) {
    let target = ConnectTarget::Ticket {
        url: url.to_owned(),
        ticket: ticket.to_owned(),
    };
    requests::connect(ctx, url, target);
}

/// Leave the room, and forget why an earlier connection ended.
pub fn leave(ctx: &mut SystemCtx) {
    if let Some(client) = ctx.resources.get_mut::<NetClient>() {
        client.disconnect();
    }
    if let Some(session) = ctx.resources.get_mut::<Session>() {
        session.why.clear();
        session.pace.cancel();
    }
}

/// Put the client of the game of `protocol` on an app. Add it before the bridge's plugin, so that C#'s tick
/// comes after the engine's.
pub fn add(app: &mut App, protocol: Arc<Protocol>, hooks: Hooks) {
    let config = ClientConfig {
        game_id: protocol.game.clone(),
        ..ClientConfig::default()
    };
    app.add_plugin(ClientReplicationPlugin { config });
    install(&protocol, app);
    app.insert_resource(hooks.movement);
    let mut input = hooks.input;
    app.set_input_sampler::<CsInput>(move |ctx: &mut SystemCtx| {
        // What was pressed since the last input, and where the mouse is, as C# sees them in a tick.
        ctx.resources
            .scope::<Bridge, _>(|resources, bridge| bridge.sample_input(resources.get::<Input>()));
        let mut bytes = [0; MAX_INPUT_BYTES];
        let length = during(ctx, || input(&mut bytes));
        CsInput::new(&bytes[..length.min(MAX_INPUT_BYTES)])
    });
    app.insert_resource(Session::new(protocol));
    extend(app, Requests);
    // After the engine took what came from the server.
    app.add_system_ordered(Stage::PreUpdate, 1, "net::collect", session::collect);
    // After the engine's tick, so that C# sees where the predicted things are now, and after the engine
    // interpolated, so that the picture shows where the others are.
    app.add_system_named(Stage::FixedUpdate, "net::follow", follow::follow);
    app.add_system_ordered(Stage::PostUpdate, -1, "net::follow", follow::follow);
}
