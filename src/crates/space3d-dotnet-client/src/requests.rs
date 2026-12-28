//! What C# asks of the client: commands (join, leave, send, bind) and direct calls (what happened, a struct of a
//! thing). `Net` of the C# library makes them.

use crate::follow;
use crate::pace::now;
use crate::session::{Known, Session, gave_up};
use space3d::core::hecs::{Entity, World};
use space3d::core::{Name, SystemCtx, Transform};
use space3d::glam::Vec3;
use space3d::physics::{GravityScale, RigidBody, Velocity};
use space3d_dotnet_host::{Bridge, Extension, Reader, Writer};
use space3d_dotnet_schema::{Look, MessageSlot, message_slot, state_of};
use space3d_dotnet_wire as wire;
use space3d_replication::client::{ConnectTarget, ConnectionState, NetClient};
use space3d_replication::transport::TransportError;
use space3d_replication::{Controlled, NetEntity, NetId};
use std::collections::BTreeMap;

/// The longest path of a look, and the longest name, that C# is told: a server's names are far shorter.
const MOST_LOOK: usize = 1024;
const MOST_NAME: usize = 256;

pub(crate) struct Requests;

impl Extension for Requests {
    fn begin(&mut self, ctx: &mut SystemCtx) {
        if let Some(client) = ctx.resources.get_mut::<NetClient>() {
            client.disconnect();
        }
        ctx.resources
            .scope::<Session, _>(|resources, session| session.forget(resources));
    }

    fn command(&mut self, ctx: &mut SystemCtx, op: u32, mut words: Reader) -> Option<()> {
        match op {
            wire::NET_CONNECT => ask(ctx, words.text()?, words.text()?),
            wire::NET_LEAVE => {
                ctx.resources.get_mut::<Session>()?.pace.cancel();
                ctx.resources.get_mut::<NetClient>()?.disconnect();
            }
            wire::NET_SEND => send(ctx, words.u32()?, words.counted()?),
            wire::NET_BIND => bind(ctx, &mut words)?,
            _ => return None,
        }
        Some(())
    }

    fn call(
        &mut self,
        ctx: &mut SystemCtx,
        op: u32,
        mut words: Reader,
        reply: &mut Writer,
    ) -> Option<Result<(), String>> {
        match op {
            wire::NET_POLL => Some(poll(ctx, reply).ok_or_else(|| "there is no network client".into())),
            wire::NET_STATE => Some(state(ctx, &mut words, reply).ok_or_else(|| "bad request".into())),
            _ => None,
        }
    }
}

/// Tell the person, and the game when it asks why it is not connected.
fn problem(ctx: &mut SystemCtx, text: String) {
    if let Some(session) = ctx.resources.get_mut::<Session>() {
        session.why.clone_from(&text);
    }
    if let Some(bridge) = ctx.resources.get_mut::<Bridge>() {
        bridge.problem(text);
    }
}

/// Whether `url` can be the address of a room; says what is wrong when it cannot.
fn is_room(ctx: &mut SystemCtx, url: &str) -> bool {
    let fits = url.starts_with("ws://") || url.starts_with("wss://");
    if !fits {
        let text = format!("{url} is not the address of a server: it starts with ws:// or wss://");
        // Said once, not in every tick that the game asks.
        if ctx.resources.get::<Session>().is_none_or(|session| session.why != text) {
            problem(ctx, text);
        }
    }
    fits
}

/// What the game asks with `NET_CONNECT`: the room at `url` with just a name, at once or in its turn, in place of
/// the one there is.
fn ask(ctx: &mut SystemCtx, url: &str, name: &str) {
    if !is_room(ctx, url) {
        return;
    }
    let now = now(ctx);
    let failed = match ctx.resources.get::<NetClient>().map(NetClient::state) {
        Some(ConnectionState::Failed(reason)) => Some(gave_up(reason)),
        _ => None,
    };
    let Some(session) = ctx.resources.get_mut::<Session>() else {
        return;
    };
    // Trying the same again: what went wrong stays said until this try ends.
    if !session.pace.is_again(url, name) {
        session.why.clear();
    } else if let Some(failed) = failed {
        session.why = failed;
    }
    let target = session.pace.ask(url, name, now);
    let Some(client) = ctx.resources.get_mut::<NetClient>() else {
        return;
    };
    if *client.state() != ConnectionState::Idle {
        client.disconnect();
    }
    if let Some(target) = target {
        client.connect(target);
    }
}

/// Start a connection to the room at `url`, in place of the one there is or that waits.
pub(crate) fn connect(ctx: &mut SystemCtx, url: &str, target: ConnectTarget) {
    if let Some(session) = ctx.resources.get_mut::<Session>() {
        session.pace.cancel();
    }
    if !is_room(ctx, url) {
        return;
    }
    let Some(client) = ctx.resources.get_mut::<NetClient>() else {
        return;
    };
    if *client.state() != ConnectionState::Idle {
        client.disconnect();
    }
    client.connect(target);
}

fn send(ctx: &mut SystemCtx, index: u32, bytes: &[u8]) {
    let index = index as usize;
    let Some(message) = ctx
        .resources
        .get::<Session>()
        .and_then(|session| session.protocol.messages.get(index))
        .filter(|message| message.from_client)
        .map(|message| message.name.clone())
    else {
        return;
    };
    let Some(client) = ctx.resources.get_mut::<NetClient>() else {
        return;
    };
    let sent = message_slot!(index, I => client.send(&MessageSlot::<I>(bytes.to_vec())));
    match sent {
        // Not connected any more: C# learns it with its next question.
        Some(Ok(()) | Err(TransportError::Closed)) | None => {}
        Some(Err(err)) => problem(ctx, format!("A {message} was not sent: {err}")),
    }
}

/// The entities that show a thing: they stand around it where they stand now around `at`, and move with it.
fn bind(ctx: &mut SystemCtx, words: &mut Reader) -> Option<()> {
    let id = words.u32()?;
    let at = Vec3::from(words.floats::<3>()?);
    let count = words.u32()?;
    let slots: Vec<(u32, u32)> = (0..count)
        .map(|_| Some((words.u32()?, words.u32()?)))
        .collect::<Option<_>>()?;
    let bridge = ctx.resources.get_mut::<Bridge>()?;
    let entities: Vec<Entity> = slots
        .iter()
        .filter_map(|&(slot, generation)| bridge.slots.get(slot, generation))
        .collect();
    let parts = entities
        .into_iter()
        .filter_map(|entity| {
            let mut local = *ctx.world.get::<&Transform>(entity).ok()?;
            local.translation -= at;
            still(ctx.world, entity);
            Some((entity, local))
        })
        .collect();
    let known = ctx.resources.get_mut::<Session>()?.known.get_mut(&id)?;
    known.parts = parts;
    follow::one(ctx.world, known);
    Some(())
}

/// The server says where a thing is, so physics must not move what shows it.
fn still(world: &mut World, entity: Entity) {
    let dynamic = world
        .get::<&mut RigidBody>(entity)
        .is_ok_and(|mut body| std::mem::replace(&mut *body, RigidBody::KinematicPosition) == RigidBody::Dynamic);
    if dynamic {
        let _ = world.remove::<(Velocity, GravityScale)>(entity);
    }
}

/// A thing as the engine has it now.
struct Seen {
    entity: Entity,
    name: String,
    mine: bool,
    look: String,
    pose: Transform,
}

fn cut(text: &str, most: usize) -> &str {
    &text[..text.floor_char_boundary(most)]
}

fn things(ctx: &SystemCtx, client: &NetClient) -> BTreeMap<u32, Seen> {
    ctx.world
        .query::<(
            Entity,
            &NetEntity,
            &Look,
            &Transform,
            Option<&Name>,
            Option<&Controlled>,
        )>()
        .iter()
        // Not one that is gone and waits for the end of the frame.
        .filter(|(entity, net, ..)| client.entity(net.0) == Some(*entity))
        .map(|(entity, net, look, pose, name, mine)| {
            let seen = Seen {
                entity,
                name: name.map_or_else(String::new, |name| cut(&name.0, MOST_NAME).to_owned()),
                mine: mine.is_some(),
                look: cut(&look.0, MOST_LOOK).to_owned(),
                pose: *pose,
            };
            (net.0.0, seen)
        })
        .collect()
}

/// The records of an answer, which has room for so many.
struct Records<'a> {
    reply: &'a mut Writer,
    full: bool,
}

impl Records<'_> {
    /// Add a record, unless the answer is full: then it comes with the next question.
    fn push(&mut self, write: impl FnOnce(&mut Writer)) -> bool {
        if !self.full {
            let mut record = Writer::default();
            write(&mut record);
            self.full = self.reply.0.len() + record.0.len() > wire::CALL_BYTES as usize;
            if !self.full {
                self.reply.0.extend(record.0);
            }
        }
        !self.full
    }
}

/// Write the connection and what happened since the last answer.
fn poll(ctx: &mut SystemCtx, reply: &mut Writer) -> Option<()> {
    let client = ctx.resources.get::<NetClient>()?;
    let session = ctx.resources.get::<Session>()?;
    let (status, why) = match client.state() {
        // A connect that waits for its turn.
        ConnectionState::Idle if session.pace.is_waiting() => (wire::NET_CONNECTING, session.why.clone()),
        ConnectionState::Idle => (wire::NET_OFFLINE, session.why.clone()),
        ConnectionState::Connecting { .. } | ConnectionState::Handshaking | ConnectionState::Syncing => {
            // The whole way back to a room after the link broke is one thing to the game, not a new connection.
            let status = if session.returning {
                wire::NET_RECONNECTING
            } else {
                wire::NET_CONNECTING
            };
            (status, session.why.clone())
        }
        ConnectionState::Connected => (wire::NET_ONLINE, String::new()),
        ConnectionState::Reconnecting { .. } => (wire::NET_RECONNECTING, session.why.clone()),
        ConnectionState::Failed(reason) => (wire::NET_OFFLINE, gave_up(reason)),
    };
    let player = client.player_id().map_or(0, |player| player.0);
    let now = things(ctx, client);
    reply.u32(status);
    let more_at = reply.0.len();
    reply.u32(0);
    reply.u32(player as u32);
    reply.u32((player >> 32) as u32);
    reply.text(cut(&why, MOST_LOOK));
    let session = ctx.resources.get_mut::<Session>()?;
    let mut records = Records { reply, full: false };
    write_things(session, &now, &mut records);
    let more = u32::from(records.full);
    reply.0[more_at..more_at + 4].copy_from_slice(&more.to_le_bytes());
    Some(())
}

fn went(id: u32) -> impl FnOnce(&mut Writer) {
    move |to| {
        to.u32(wire::NET_WENT);
        to.u32(id);
    }
}

/// What came and changed, then the messages, then what went: a message can name a thing that is just gone.
fn write_things(session: &mut Session, now: &BTreeMap<u32, Seen>, records: &mut Records) {
    // First those whose number another thing has now.
    let replaced: Vec<u32> = session
        .known
        .iter()
        .filter(|(id, known)| now.get(id).is_some_and(|seen| seen.entity != known.entity))
        .map(|(id, _)| *id)
        .collect();
    for id in replaced {
        if !records.push(went(id)) {
            return;
        }
        session.known.remove(&id);
    }
    for (&id, seen) in now {
        match session.known.get_mut(&id) {
            None => {
                let came = records.push(|to| {
                    to.u32(wire::NET_CAME);
                    to.u32(id);
                    to.u32(seen.mine.into());
                    to.text(&seen.name);
                    to.text(&seen.look);
                    to.floats(&seen.pose.translation.to_array());
                    to.floats(&seen.pose.rotation.to_array());
                    to.floats(&seen.pose.scale.to_array());
                });
                if !came {
                    return;
                }
                let known = Known {
                    entity: seen.entity,
                    name: seen.name.clone(),
                    mine: seen.mine,
                    parts: Vec::new(),
                };
                session.known.insert(id, known);
            }
            Some(known) if known.name != seen.name || known.mine != seen.mine => {
                let changed = records.push(|to| {
                    to.u32(wire::NET_CHANGED);
                    to.u32(id);
                    to.u32(seen.mine.into());
                    to.text(&seen.name);
                });
                if !changed {
                    return;
                }
                known.name.clone_from(&seen.name);
                known.mine = seen.mine;
            }
            Some(_) => {}
        }
    }
    while let Some((message, bytes)) = session.inbox.front() {
        let taken = records.push(|to| {
            to.u32(wire::NET_MESSAGE);
            to.u32(*message);
            to.counted(bytes);
        });
        if !taken {
            return;
        }
        session.inbox.pop_front();
    }
    let gone: Vec<u32> = session
        .known
        .keys()
        .filter(|id| !now.contains_key(id))
        .copied()
        .collect();
    for id in gone {
        if !records.push(went(id)) {
            return;
        }
        session.known.remove(&id);
    }
}

/// A replicated struct of a thing, with the entities in it as their numbers in the network.
fn state(ctx: &mut SystemCtx, words: &mut Reader, reply: &mut Writer) -> Option<()> {
    let (id, index) = (words.u32()?, words.u32()? as usize);
    let layout = ctx
        .resources
        .get::<Session>()?
        .protocol
        .states
        .get(index)?
        .layout
        .clone();
    let client = ctx.resources.get::<NetClient>()?;
    match client
        .entity(NetId(id))
        .and_then(|thing| state_of(ctx.world, thing, index))
    {
        None => reply.u32(0),
        Some(mut bytes) => {
            layout.map_entities(&mut bytes, |bits| {
                let id = Entity::from_bits(bits).and_then(|entity| client.net_id(entity));
                id.map_or(0, |id| id.0.into())
            });
            reply.u32(1);
            reply.0.extend(bytes);
        }
    }
    Some(())
}
