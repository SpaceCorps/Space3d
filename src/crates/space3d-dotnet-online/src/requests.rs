//! What C# asks: sign in, look for a match, make or join a lobby, sign out, where the sign-in stands, the player's
//! saved data and name, leaderboards, and the deletion of the account. `Net` of the C# library makes these.

use crate::saves::{Answer, Found, Saves, What, Who};
use crate::way::{Build, Goal, Target, Way};
use crate::{Address, clean_name};
use space3d_core::SystemCtx;
use space3d_dotnet_host::{Bridge, Extension, Reader, Writer};
use space3d_dotnet_wire as wire;
use space3d_replication::ReplicationRegistry;
use space3d_replication::client::NetClient;

/// The longest reason that C# is told. A server's text can be in it, and an answer has room for 64 KiB.
pub(crate) const MOST_WHY: usize = 1024;
/// The most players of a lobby, as the service has it, and the longest code of one that C# is told.
const MOST_MEMBERS: usize = 256;
const MOST_CODE: usize = 64;

pub(crate) struct Requests;

impl Extension for Requests {
    fn begin(&mut self, ctx: &mut SystemCtx) {
        sign_out(ctx);
        forget(ctx);
    }

    fn command(&mut self, ctx: &mut SystemCtx, op: u32, mut words: Reader) -> Option<()> {
        match op {
            wire::NET_SIGN_IN | wire::NET_MATCH | wire::NET_HOST | wire::NET_JOIN => {
                let mut text = || Some(words.text()?.to_owned());
                // The last text is the mode, or for a join the code.
                let (url, name, profile, folder, last) = (text()?, text()?, text()?, text()?, text()?);
                let (mode, goal) = match op {
                    wire::NET_MATCH => (last, Goal::Match),
                    wire::NET_HOST => (last, Goal::Host(u16::try_from(words.u32()?).unwrap_or(u16::MAX))),
                    wire::NET_JOIN => (String::new(), Goal::Join(last)),
                    _ => (last, Goal::Play),
                };
                let target = Target {
                    url,
                    name,
                    profile,
                    folder,
                    mode,
                    goal,
                };
                start(ctx, target);
            }
            wire::NET_READY => {
                let ready = words.u32()? != 0;
                ctx.resources.get_mut::<Way>()?.ready(ready);
            }
            wire::NET_START_LOBBY => ctx.resources.get_mut::<Way>()?.start_lobby(),
            wire::NET_SIGN_OUT => sign_out(ctx),
            wire::NET_LOAD | wire::NET_SAVE => {
                let who = who(&mut words)?;
                let id = words.u32()?;
                let key = words.text()?.to_owned();
                let what = if op == wire::NET_SAVE {
                    What::Save(key, words.text()?.to_owned())
                } else {
                    What::Load(key)
                };
                ctx.resources.get_mut::<Way>()?.saves.ask(id, who, what);
            }
            wire::NET_LEADERBOARD | wire::NET_MY_SCORE => {
                let who = who(&mut words)?;
                let id = words.u32()?;
                let board = words.text()?.to_owned();
                let what = if op == wire::NET_LEADERBOARD {
                    // As many as the service gives at once.
                    What::Leaderboard(board, words.u32()?.clamp(1, 100) as u16)
                } else {
                    What::MyScore(board)
                };
                ctx.resources.get_mut::<Way>()?.saves.ask(id, who, what);
            }
            wire::NET_NAME => {
                let who = who(&mut words)?;
                ctx.resources.get_mut::<Way>()?.rename(who);
            }
            wire::NET_DELETE_ACCOUNT => {
                let who = who(&mut words)?;
                let id = words.u32()?;
                ctx.resources.get_mut::<Way>()?.delete(id, who);
            }
            _ => return None,
        }
        Some(())
    }

    fn call(
        &mut self,
        ctx: &mut SystemCtx,
        op: u32,
        _request: Reader,
        reply: &mut Writer,
    ) -> Option<Result<(), String>> {
        let done = match op {
            wire::NET_ACCOUNT => account(ctx, reply),
            wire::NET_LOBBY_STATE => lobby(ctx, reply),
            wire::NET_DATA => data(ctx, reply),
            _ => return None,
        };
        Some(done.ok_or_else(|| "there is no sign-in".into()))
    }
}

/// Whose account a command is about.
fn who(words: &mut Reader) -> Option<Who> {
    let mut text = || Some(words.text()?.to_owned());
    Some(Who {
        url: text()?,
        name: text()?,
        profile: text()?,
        folder: text()?,
    })
}

/// The next answer of a load, a save or a leaderboard.
fn data(ctx: &mut SystemCtx, reply: &mut Writer) -> Option<()> {
    let answer = ctx.resources.get_mut::<Way>()?.saves.answer();
    reply.u32(answer.is_some().into());
    let Some(Answer { id, found }) = answer else {
        return Some(());
    };
    reply.u32(id);
    match found {
        Ok(Found::Value(Some(value))) => {
            reply.u32(wire::DATA_VALUE);
            reply.text(&value);
        }
        Ok(Found::Value(None)) => {
            reply.u32(wire::DATA_DONE);
            reply.text("");
        }
        Ok(Found::Scores(rows)) => {
            reply.u32(wire::DATA_SCORES);
            reply.u32(rows.len() as u32);
            for row in rows {
                long(reply, row.rank);
                long(reply, row.score as u64);
                reply.u32(row.me.into());
                reply.text(&row.name);
            }
        }
        Err(why) => {
            reply.u32(wire::DATA_FAILED);
            reply.text(&why);
        }
    }
    Some(())
}

/// Who is in the lobby that the player is in.
fn lobby(ctx: &mut SystemCtx, reply: &mut Writer) -> Option<()> {
    let way = ctx.resources.get::<Way>()?;
    let Some(lobby) = way.lobby() else {
        reply.u32(0);
        return Some(());
    };
    let (state, me) = (lobby.state(), lobby.me());
    reply.u32(1);
    reply.text(&state.code[..state.code.floor_char_boundary(MOST_CODE)]);
    reply.u32((state.host == me).into());
    reply.u32(state.max_players.into());
    long(reply, me.0);
    let members = &state.members[..state.members.len().min(MOST_MEMBERS)];
    reply.u32(members.len() as u32);
    for member in members {
        long(reply, member.player_id.0);
        reply.u32(member.ready.into());
        reply.u32((member.player_id == state.host).into());
        reply.text(&clean_name(&member.display_name));
    }
    Some(())
}

/// A 64-bit number as two words, the lower one first.
fn long(reply: &mut Writer, value: u64) {
    reply.u32(value as u32);
    reply.u32((value >> 32) as u32);
}

/// Drop the calls of a game that is over.
fn forget(ctx: &mut SystemCtx) {
    if let Some(way) = ctx.resources.get_mut::<Way>() {
        way.saves = Saves::default();
    }
}

/// Sign in as asked, in place of what there was: a room of the developer's `ws://` path too.
fn start(ctx: &mut SystemCtx, target: Target) {
    if ctx.resources.get::<Way>().is_none_or(|way| way.is_going(&target)) {
        return;
    }
    space3d_dotnet_client::leave(ctx);
    let server = Address::parse(&target.url);
    let Some(way) = ctx.resources.get_mut::<Way>() else {
        return;
    };
    match server {
        Ok(server) => way.start(target, server),
        Err(why) => {
            if way.refuse(why.clone())
                && let Some(bridge) = ctx.resources.get_mut::<Bridge>()
            {
                bridge.problem(why);
            }
        }
    }
}

fn sign_out(ctx: &mut SystemCtx) {
    let Some(way) = ctx.resources.get_mut::<Way>() else {
        return;
    };
    let asked = way.is_asked();
    // A refusal is forgotten too: else it would stand in the way of what `ws://` says.
    way.stop();
    // Without a sign-in there is nothing of its own to leave: a `ws://` room stays.
    if asked {
        space3d_dotnet_client::leave(ctx);
    }
}

fn account(ctx: &mut SystemCtx, reply: &mut Writer) -> Option<()> {
    let view = ctx.resources.get::<Way>()?.view();
    // Without `owns` the status is not looked at: NET_POLL has it.
    let status = match (view.owns && !view.gave_up, view.returning) {
        (false, _) => wire::NET_OFFLINE,
        (true, true) => wire::NET_RECONNECTING,
        (true, false) if view.lobby.is_some() => wire::NET_LOBBY,
        (true, false) if view.searching => wire::NET_SEARCHING,
        (true, false) => wire::NET_CONNECTING,
    };
    reply.u32(view.owns.into());
    reply.u32(status);
    reply.text(&view.why[..view.why.floor_char_boundary(MOST_WHY)]);
    reply.text(view.name);
    reply.floats(&[view.waited]);
    reply.u32(view.lobby.unwrap_or(0));
    Some(())
}

/// Once a frame, after the engine took what came from the server: the next step of the way into a room.
pub(crate) fn drive(ctx: &mut SystemCtx) {
    if !ctx.resources.get::<Bridge>().is_some_and(Bridge::is_playing) {
        sign_out(ctx);
        forget(ctx);
        return;
    }
    // A `ws://` room is the client's alone.
    if !ctx
        .resources
        .get::<Way>()
        .is_some_and(|way| way.is_asked() || way.saves.is_busy())
    {
        return;
    }
    let Some(client) = ctx.resources.get::<NetClient>() else {
        return;
    };
    let link = client.state().clone();
    if ctx.resources.get::<Way>().is_some_and(|way| way.build.is_none()) {
        let build = build(ctx);
        if let Some(way) = ctx.resources.get_mut::<Way>() {
            way.build = build;
        }
    }
    let Some(way) = ctx.resources.get_mut::<Way>() else {
        return;
    };
    let assignment = way.advance(&link);
    if way.advance_saves() {
        // The account that was in the room is deleted.
        space3d_dotnet_client::leave(ctx);
    } else if let Some(assignment) = assignment {
        space3d_dotnet_client::join(ctx, &assignment.server_url, &assignment.join_ticket);
    }
}

/// The game and its schema, which quick play asks rooms for.
fn build(ctx: &mut SystemCtx) -> Option<Build> {
    let game = ctx.resources.get::<NetClient>()?.config().game_id.clone();
    let registry = ctx.resources.get_mut::<ReplicationRegistry>()?;
    registry.freeze();
    Some(Build {
        game,
        schema_hash: registry.schema_hash(),
    })
}
