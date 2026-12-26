//! The test game: a walking pawn per player that can "fire" (a reliable command).

use serde::{Deserialize, Serialize};
use space3d_core::prelude::*;
use space3d_replication::ControlledBy;
use space3d_replication::prelude::*;

/// Held movement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Move {
    pub x: i8,
}

impl NetInput for Move {}

/// Client → server command, numbered so that a lost one shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fire(pub u32);

impl NetMessage for Fire {}

fn walk(ctx: &mut SystemCtx) {
    let dt = ctx.resources.expect::<SimTime>().dt_secs();
    for (t, input) in ctx
        .world
        .query_mut::<(&mut Transform, &PlayerInput<Move>)>()
        .with::<&Simulated>()
    {
        t.translation.x += f32::from(input.0.x) * 3.0 * dt;
    }
}

/// Shared by server and client.
pub struct Protocol;

impl Plugin for Protocol {
    fn build(&self, app: &mut App) {
        app.add_plugin(ReplicationPlugin::default())
            .add_input::<Move>("stall.move")
            .add_message::<Fire>(
                "stall.fire",
                MessageConfig::reliable(Direction::ClientToServer).rate_limit(10, 10),
            )
            .add_sim_system("stall::walk", walk);
    }
}

/// What the server saw: pawns per player and every command that arrived.
#[derive(Default)]
pub struct Room {
    pub pawns: Vec<(PlayerId, Entity)>,
    pub fired: Vec<(PlayerId, u32)>,
}

/// Server rules.
pub struct Rules;

impl Plugin for Rules {
    fn build(&self, app: &mut App) {
        app.init_resource::<Room>();
        let mut joined = EventReader::default();
        let mut fired = EventReader::default();
        app.add_system(Stage::Update, move |ctx| {
            let new: Vec<PlayerJoined> = joined
                .read(ctx.resources.expect::<Events<PlayerJoined>>())
                .cloned()
                .collect();
            for j in new {
                let x = ctx.resources.expect::<Room>().pawns.len() as f32 * 2.0;
                let e = ctx.world.spawn((
                    Replicated,
                    Simulated,
                    ControlledBy(j.identity.player),
                    Transform::from_xyz(x, 0.0, 0.0),
                ));
                ctx.resources.expect_mut::<Room>().pawns.push((j.identity.player, e));
            }
            let shots: Vec<(PlayerId, u32)> = fired
                .read(ctx.resources.expect::<Events<FromClient<Fire>>>())
                .map(|f| (f.player, f.message.0))
                .collect();
            ctx.resources.expect_mut::<Room>().fired.extend(shots);
        });
    }
}
