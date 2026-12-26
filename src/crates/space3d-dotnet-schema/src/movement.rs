//! The predicted movement: a C# function over (input, pose, state) that runs once per tick on the server and once
//! per predicted (and replayed) tick on the owner's client, through a function pointer.

use crate::description::Protocol;
use crate::layout::Layout;
use crate::slots::{CsInput, StateSlot};
use crate::{MAX_INPUT_BYTES, state_slot};
use space3d_core::glam::{Quat, Vec3};
use space3d_core::{App, SystemCtx, Transform};
use space3d_replication::{AppReplicationExt, PlayerInput, SimTime, Simulated};
use std::ffi::c_void;
use std::sync::Arc;

/// Where a thing is, as the movement function sees it.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub position: [f32; 3],
    /// x y z w.
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
}

impl From<Transform> for Pose {
    fn from(t: Transform) -> Self {
        Self {
            position: t.translation.to_array(),
            rotation: t.rotation.to_array(),
            scale: t.scale.to_array(),
        }
    }
}

impl Pose {
    /// Whether every number is finite.
    pub fn is_finite(&self) -> bool {
        self.position
            .iter()
            .chain(&self.rotation)
            .chain(&self.scale)
            .all(|v| v.is_finite())
    }

    /// Write this pose, keeping what cannot be used: numbers that are not finite, a rotation of no length.
    pub fn apply(&self, to: &mut Transform) {
        if !self.is_finite() {
            return;
        }
        let rotation = Quat::from_array(self.rotation);
        to.translation = Vec3::from_array(self.position);
        to.scale = Vec3::from_array(self.scale);
        if rotation.length_squared() > 1e-6 {
            to.rotation = if rotation.is_normalized() {
                rotation
            } else {
                rotation.normalize()
            };
        }
    }
}

/// The movement function of C#. `input` and `state` are packed fields; it changes `pose` and `state`. It returns 0,
/// or the length of the text of an error that it wrote to `error` (at most `error_room` bytes).
pub type MoveFn = unsafe extern "C" fn(
    context: *mut c_void,
    movement: u32,
    input: *const u8,
    input_len: u32,
    pose: *mut Pose,
    state: *mut u8,
    state_len: u32,
    dt: f32,
    error: *mut u8,
    error_room: u32,
) -> u32;

/// Resource: whom the movement calls. Without it (in the scratch app that computes a schema) nothing moves.
#[derive(Clone, Copy)]
pub struct MovementHost {
    call: MoveFn,
    context: *mut c_void,
}

// SAFETY: a host is only made by `new`, whose caller promises that the function may run on any thread with this
// context.
unsafe impl Send for MovementHost {}
// SAFETY: see above.
unsafe impl Sync for MovementHost {}

impl MovementHost {
    /// # Safety
    ///
    /// `call` must be sound to call with `context` from the thread that steps the app, for as long as the app lives,
    /// and must not unwind.
    pub unsafe fn new(call: MoveFn, context: *mut c_void) -> Self {
        Self { call, context }
    }

    fn run(&self, movement: u32, input: &[u8], pose: &mut Pose, state: &mut [u8], dt: f32) -> Result<(), String> {
        let mut error = [0u8; 1024];
        // SAFETY: promised to `new`; every pointer is valid for the length beside it.
        let n = unsafe {
            (self.call)(
                self.context,
                movement,
                input.as_ptr(),
                input.len() as u32,
                pose,
                state.as_mut_ptr(),
                state.len() as u32,
                dt,
                error.as_mut_ptr(),
                error.len() as u32,
            )
        };
        if n == 0 {
            return Ok(());
        }
        Err(String::from_utf8_lossy(&error[..(n as usize).min(error.len())]).into_owned())
    }
}

/// Resource: what the movement function said when it failed. The program that steps the app takes it out after the
/// tick: a server rebuilds the room, a client stops the game.
#[derive(Debug, Default)]
pub struct MovementProblem(pub Option<String>);

pub(crate) fn install(protocol: &Arc<Protocol>, app: &mut App) {
    for (number, movement) in protocol.movements.iter().enumerate() {
        let number = number as u32;
        let input = protocol.input.clone();
        let size = protocol.input_size;
        match movement.state {
            Some(index) => {
                let moved = protocol.states[index].layout.clone();
                state_slot!(index, I => {
                    app.add_sim_system(movement.system, move |ctx| {
                        run_with_state::<I>(ctx, number, &input, size, &moved);
                    });
                });
            }
            None => {
                app.add_sim_system(movement.system, move |ctx| run(ctx, number, &input, size));
            }
        }
    }
}

fn host(ctx: &SystemCtx) -> Option<(MovementHost, f32)> {
    let host = *ctx.resources.get::<MovementHost>()?;
    Some((host, ctx.resources.get::<SimTime>()?.dt_secs()))
}

fn report(ctx: &mut SystemCtx, problem: Option<String>) {
    if problem.is_some() {
        ctx.resources.insert(MovementProblem(problem));
    }
}

/// The input of a thing as the movement gets it. A thing that the input names is none in it: the server and the
/// player's own client number things differently, and a movement does the same on both.
fn pressed(player: &PlayerInput<CsInput>, layout: &Layout, to: &mut [u8]) {
    player.0.value(layout, to);
    layout.map_entities(to, |_| 0);
}

fn run_with_state<const I: usize>(ctx: &mut SystemCtx, number: u32, input: &Layout, size: usize, moved: &Layout) {
    let Some((host, dt)) = host(ctx) else { return };
    let mut problem = None;
    let mut bytes = [0; MAX_INPUT_BYTES];
    for (transform, player, state) in ctx
        .world
        .query_mut::<(&mut Transform, &PlayerInput<CsInput>, &mut StateSlot<I>)>()
        .with::<&Simulated>()
    {
        pressed(player, input, &mut bytes[..size]);
        let mut pose = Pose::from(*transform);
        let mut data = state.bytes().to_vec();
        if let Err(error) = host.run(number, &bytes[..size], &mut pose, &mut data, dt) {
            problem = Some(error);
            break;
        }
        // As a struct that the room sets: a huge input must not leave a number there that is not finite.
        moved.sanitize(&mut data);
        if data != state.bytes() {
            state.replace(data);
        }
        if pose != Pose::from(*transform) {
            pose.apply(transform);
        }
    }
    report(ctx, problem);
}

fn run(ctx: &mut SystemCtx, number: u32, input: &Layout, size: usize) {
    let Some((host, dt)) = host(ctx) else { return };
    let mut problem = None;
    let mut bytes = [0; MAX_INPUT_BYTES];
    for (transform, player) in ctx
        .world
        .query_mut::<(&mut Transform, &PlayerInput<CsInput>)>()
        .with::<&Simulated>()
    {
        pressed(player, input, &mut bytes[..size]);
        let mut pose = Pose::from(*transform);
        if let Err(error) = host.run(number, &bytes[..size], &mut pose, &mut [], dt) {
            problem = Some(error);
            break;
        }
        if pose != Pose::from(*transform) {
            pose.apply(transform);
        }
    }
    report(ctx, problem);
}
