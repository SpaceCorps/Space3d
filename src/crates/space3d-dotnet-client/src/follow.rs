//! The entities that show a thing move with it: those that C# made and bound to it (`requests::bind`).

use crate::session::{Known, Session};
use space3d::core::hecs::World;
use space3d::core::{SystemCtx, Transform};

/// Put what shows each thing where the thing is now.
pub(crate) fn follow(ctx: &mut SystemCtx) {
    let Some(session) = ctx.resources.get::<Session>() else {
        return;
    };
    for known in session.known.values() {
        one(ctx.world, known);
    }
}

pub(crate) fn one(world: &mut World, known: &Known) {
    let Ok(pose) = world.get::<&Transform>(known.entity).map(|pose| *pose) else {
        return;
    };
    for (part, local) in &known.parts {
        // A part that C# removed is not there any more.
        let Ok(mut transform) = world.get::<&mut Transform>(*part) else {
            continue;
        };
        let around = around(&pose, local);
        // Physics takes every write as a move.
        if *transform != around {
            *transform = around;
        }
    }
}

/// `local` around `pose`, as a child of it would be.
fn around(pose: &Transform, local: &Transform) -> Transform {
    Transform {
        translation: pose.translation + pose.rotation * (pose.scale * local.translation),
        rotation: pose.rotation * local.rotation,
        scale: pose.scale * local.scale,
    }
}
