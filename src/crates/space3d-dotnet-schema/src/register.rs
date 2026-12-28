//! Register a game's protocol with the engine.

use crate::description::{Message, Protocol, State};
use crate::slots::{CsInput, Look, MessageSlot, StateCodec, StateSlot};
use crate::{message_slot, movement, state_slot};
use space3d_core::App;
use space3d_replication::{AppReplicationExt, Audience, ComponentRule, Direction, MessageConfig, ReplicationPlugin};
use std::sync::Arc;

/// Register the protocol with an app: in each room of a server, and on a client. It adds the engine's
/// `ReplicationPlugin` (the transform, the name and the parent) too, so add it to an app once and before anything
/// that reads replication events.
pub fn install(protocol: &Arc<Protocol>, app: &mut App) {
    app.add_plugin(ReplicationPlugin::default());
    app.replicate::<Look>("cs.look");
    for (index, state) in protocol.states.iter().enumerate() {
        state_slot!(index, I => replicate::<I>(app, state));
    }
    app.add_input::<CsInput>(protocol.input_name);
    for (index, message) in protocol.messages.iter().enumerate() {
        message_slot!(index, I => {
            app.add_message::<MessageSlot<I>>(message.registered, config(message));
        });
    }
    movement::install(protocol, app);
}

fn replicate<const I: usize>(app: &mut App, state: &State) {
    let rule = ComponentRule::new(StateCodec::<I> {
        layout: state.layout.clone(),
        hash: state.hash,
    });
    let mut rule = if state.predicted {
        // The codec loses nothing, so there is nothing to round; rounding errors of the other processor are no
        // reason to replay.
        rule.predict_and_interpolate()
            .rollback_when(StateSlot::<I>::differs)
            .quantize_authoritative(false)
    } else {
        rule.interpolate()
    };
    if state.owner_only {
        rule = rule.audience(Audience::Owner);
    }
    app.replicate_with::<StateSlot<I>>(state.registered, rule);
}

fn config(message: &Message) -> MessageConfig {
    let direction = match (message.from_client, message.from_server) {
        (true, true) => Direction::Both,
        (true, false) => Direction::ClientToServer,
        _ => Direction::ServerToClient,
    };
    let config = if message.reliable {
        MessageConfig::reliable(direction)
    } else {
        MessageConfig::unreliable(direction)
    };
    // The engine's bytes are a length of up to 5 bytes, then ours. How many a player may send is one setting of the
    // server for all kinds together (`limits.messages_per_sec`), so no kind has a limit of its own.
    config.max_bytes(message.max_bytes as u32 + 5).rate_limit(0, 0)
}
