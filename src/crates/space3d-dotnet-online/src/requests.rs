//! What C# asks: sign in, sign out, and where the sign-in stands. `Net` of the C# library makes these.

use crate::Address;
use crate::way::{Build, Target, Way};
use space3d_core::SystemCtx;
use space3d_dotnet_host::{Bridge, Extension, Reader, Writer};
use space3d_dotnet_wire as wire;
use space3d_replication::ReplicationRegistry;
use space3d_replication::client::NetClient;

/// The longest reason that C# is told.
const MOST_WHY: usize = 1024;

pub(crate) struct Requests;

impl Extension for Requests {
    fn begin(&mut self, ctx: &mut SystemCtx) {
        sign_out(ctx);
    }

    fn command(&mut self, ctx: &mut SystemCtx, op: u32, mut words: Reader) -> Option<()> {
        match op {
            wire::NET_SIGN_IN => {
                let mut text = || Some(words.text()?.to_owned());
                let target = Target {
                    url: text()?,
                    name: text()?,
                    profile: text()?,
                    folder: text()?,
                    mode: text()?,
                };
                start(ctx, target);
            }
            wire::NET_SIGN_OUT => sign_out(ctx),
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
        (op == wire::NET_ACCOUNT).then(|| account(ctx, reply).ok_or_else(|| "there is no sign-in".into()))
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
        (true, false) => wire::NET_CONNECTING,
    };
    reply.u32(view.owns.into());
    reply.u32(status);
    reply.text(&view.why[..view.why.floor_char_boundary(MOST_WHY)]);
    reply.text(view.name);
    Some(())
}

/// Once a frame, after the engine took what came from the server: the next step of the way into a room.
pub(crate) fn drive(ctx: &mut SystemCtx) {
    if !ctx.resources.get::<Bridge>().is_some_and(Bridge::is_playing) {
        sign_out(ctx);
        return;
    }
    // A `ws://` room is the client's alone.
    if !ctx.resources.get::<Way>().is_some_and(Way::is_asked) {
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
    if let Some(assignment) = way.advance(&link) {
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
