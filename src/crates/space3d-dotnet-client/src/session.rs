//! What the client keeps for C#: the things C# was told of, and the messages that C# has not taken yet.

use crate::pace::{Pace, now};
use space3d::core::hecs::Entity;
use space3d::core::{EventReader, Events, Resources, SystemCtx, Transform};
use space3d::tracing;
use space3d_dotnet_host::Bridge;
use space3d_dotnet_schema::{MessageSlot, MovementProblem, Protocol, message_slot};
use space3d_replication::FromServer;
use space3d_replication::client::{ConnectionEvent, ConnectionState, FailReason, NetClient};
use space3d_replication::protocol::handshake::{DisconnectCode, RejectCode};
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

/// Messages that may wait for C#: more than a second of a busy game. The oldest go first.
const MOST_WAITING: usize = 4096;

/// A thing that C# knows of.
pub(crate) struct Known {
    /// The engine's entity of the thing.
    pub entity: Entity,
    pub name: String,
    pub mine: bool,
    /// The entities that C# made to show it, and where each stands around the thing.
    pub parts: Vec<(Entity, Transform)>,
}

/// The client's memory, an engine resource.
pub(crate) struct Session {
    pub protocol: Arc<Protocol>,
    /// By the thing's number in the network.
    pub known: BTreeMap<u32, Known>,
    /// The messages that came: the number of their type, and their bytes.
    pub inbox: VecDeque<(u32, Vec<u8>)>,
    /// Why the connection broke or ended, for C#.
    pub why: String,
    /// The link to a room broke, and the client is on its way back.
    pub returning: bool,
    /// When what the game asks with `NET_CONNECT` starts.
    pub pace: Pace,
    readers: Vec<EventReader>,
    connection: EventReader,
}

impl Session {
    pub fn new(protocol: Arc<Protocol>) -> Self {
        Self {
            readers: protocol.messages.iter().map(|_| EventReader::default()).collect(),
            connection: EventReader::default(),
            protocol,
            known: BTreeMap::new(),
            inbox: VecDeque::new(),
            why: String::new(),
            returning: false,
            pace: Pace::default(),
        }
    }

    /// Forget the game that ran: its things, and what it has not taken.
    pub fn forget(&mut self, resources: &Resources) {
        self.read(resources);
        self.known.clear();
        self.inbox.clear();
        self.why.clear();
        self.pace = Pace::default();
    }

    /// Take the new events of the engine's client.
    fn read(&mut self, resources: &Resources) {
        for (index, (message, reader)) in self.protocol.messages.iter().zip(&mut self.readers).enumerate() {
            if !message.from_server {
                continue;
            }
            message_slot!(index, I => {
                if let Some(events) = resources.get::<Events<FromServer<MessageSlot<I>>>>() {
                    self.inbox.extend(reader.read(events).map(|event| (index as u32, event.message.0.clone())));
                }
            });
        }
        let Some(events) = resources.get::<Events<ConnectionEvent>>() else {
            return;
        };
        for event in self.connection.read(events) {
            match event {
                // A new connection, or one that never had a room.
                ConnectionEvent::Connecting => self.returning = false,
                ConnectionEvent::Reconnecting { .. } => self.returning = true,
                ConnectionEvent::Connected { player, resumed, .. } => {
                    tracing::info!(player = player.0, resumed, "connected");
                    self.why.clear();
                }
                ConnectionEvent::Disconnected {
                    code,
                    reason,
                    will_reconnect,
                } => {
                    tracing::info!(reason, will_reconnect, "disconnected");
                    // Its own leaving (to leave, to join again, because the game stops) is no reason to tell, and
                    // comes a frame later: it would hide the reason of what was asked since.
                    if *code != Some(DisconnectCode::Leave) {
                        self.why.clone_from(reason);
                    }
                }
                ConnectionEvent::Rejected(reject) => {
                    tracing::warn!(code = ?reject.code, message = %reject.message, "refused");
                    self.why.clone_from(&reject.message);
                }
                _ => {}
            }
        }
    }
}

/// Why a connection that gave up gave up, for a person.
pub(crate) fn gave_up(reason: &FailReason) -> String {
    match reason {
        // Only a name, at a server that takes players from its player service.
        FailReason::Rejected(reject) if reject.code == RejectCode::DevAuthDisabled => {
            "this server needs accounts: connect with https://host".to_owned()
        }
        FailReason::Rejected(reject) => reject.message.clone(),
        FailReason::Disconnected(code, message) => format!("{code:?}: {message}"),
        FailReason::Unreachable(why) => why.clone(),
    }
}

/// Once a frame, after the engine took what came from the server.
pub(crate) fn collect(ctx: &mut SystemCtx) {
    let playing = ctx.resources.get::<Bridge>().is_some_and(Bridge::is_playing);
    let now = now(ctx);
    // A connect that waited for its turn: none once the game stopped.
    let due = ctx.resources.get_mut::<Session>().and_then(|session| {
        if !playing {
            session.pace.cancel();
        }
        session.pace.due(now)
    });
    let Some(client) = ctx.resources.get_mut::<NetClient>() else {
        return;
    };
    // A game that stopped leaves its room.
    if !playing && *client.state() != ConnectionState::Idle {
        client.disconnect();
    }
    if let Some(target) = due {
        client.connect(target);
    }
    let syncing = matches!(client.state(), ConnectionState::Syncing | ConnectionState::Connected);
    let online = *client.state() == ConnectionState::Connected;
    if let Some(bridge) = ctx.resources.get_mut::<Bridge>()
        && !syncing
    {
        bridge.skip_samples();
    }
    // The movement of C# says itself what went wrong and stops the game; here it is only logged.
    if let Some(MovementProblem(Some(problem))) = ctx.resources.remove::<MovementProblem>() {
        tracing::error!("the movement failed: {problem}");
    }
    ctx.resources.scope::<Session, _>(|resources, session| {
        session.read(resources);
        // Back in the room. (The engine's `Connected` comes at the welcome, before the things did.)
        session.returning &= !online;
        if !playing {
            session.inbox.clear();
        }
        let over = session.inbox.len().saturating_sub(MOST_WAITING);
        if over > 0 {
            session.inbox.drain(..over);
            if let Some(bridge) = resources.get_mut::<Bridge>() {
                bridge.problem(format!(
                    "More than {MOST_WAITING} messages waited, so the oldest were dropped."
                ));
            }
        }
    });
}
