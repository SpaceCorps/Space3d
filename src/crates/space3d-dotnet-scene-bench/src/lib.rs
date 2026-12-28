//! The scene of `dotnet/samples/bench` as a game in Rust runs it: the same engine, plugins and scene files, and a
//! system that steers instead of the bridge. `dotnet/tools/Space3d.Measure` steps it beside the C# game.
//!
//! Every function takes the pointer that [`scene_new`] gave, on the thread that made it.
#![cfg(not(target_arch = "wasm32"))]
#![allow(clippy::missing_safety_doc, reason = "one rule for all of them, above")]

use space3d::DefaultPlugins;
use space3d::core::hecs::Entity;
use space3d::core::{App, Stage, Transform};
use space3d::glam::Vec3;
use space3d::render::RenderAssets;
use space3d_dotnet_files::GameFiles;
use space3d_dotnet_scenes::{Meshes, SceneFile, registry, spawn};
use space3d_dotnet_steer_bench::{Mover, home, steer, steer_each};
use std::hint::black_box;
use std::time::Instant;

/// What the system keeps.
struct Steering {
    each: bool,
    ticks: u32,
    /// What the rule took in the last tick, in milliseconds.
    took: f64,
    movers: Vec<Entity>,
}

/// The level, and `count` things made from `thing` on the grid of `Swarm`.
fn new(level: &str, thing: &str, count: u32, each: bool) -> Result<App, String> {
    // As `s3d_new` of space3d-dotnet-native.
    let mut plugins = DefaultPlugins::headless(1, 1);
    plugins.headless = None;
    plugins.ui = None;
    plugins.assets = None;
    let mut app = App::new();
    app.add_plugin(plugins);

    let registry = registry();
    let files = GameFiles::default();
    let level = SceneFile::read(level, &registry, &files)?;
    let thing = SceneFile::read(thing, &registry, &files)?;
    let mut meshes = Meshes::default();
    let mut movers = Vec::new();
    let App { world, resources, .. } = &mut app;
    let mut assets = resources.get_mut::<RenderAssets>();
    spawn(&level, Vec3::ZERO, world, &registry, assets.as_deref_mut(), &mut meshes)?;
    for i in 0..count {
        let home = home(i, count);
        let made = spawn(&thing, home, world, &registry, assets.as_deref_mut(), &mut meshes)?;
        let &[entity] = made.as_slice() else {
            return Err("a thing is one entity".into());
        };
        let mover = Mover {
            going: Vec3::ZERO,
            home,
        };
        world.insert_one(entity, mover).map_err(|err| err.to_string())?;
        movers.push(entity);
    }

    app.insert_resource(Steering {
        each,
        ticks: 0,
        took: 0.0,
        movers,
    });
    // After the physics step, as the rules of the bridge.
    app.add_system_named(Stage::FixedUpdate, "bench::steer", |ctx| {
        let step = ctx.time().fixed_delta_secs();
        let steering = ctx.resources.expect_mut::<Steering>();
        let now = steering.ticks as f32 * step;
        let start = Instant::now();
        black_box(if steering.each {
            steer_each(ctx.world, now, step)
        } else {
            steer(ctx.world, now, step)
        });
        steering.took = start.elapsed().as_secs_f64() * 1e3;
        steering.ticks += 1;
    });
    Ok(app)
}

/// A new game. The texts are scene files in UTF-8. `each`: the circle for every thing (1) or once a tick (0). Null,
/// and a line on stderr, when the files cannot be read.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scene_new(
    level: *const u8,
    level_length: u32,
    thing: *const u8,
    thing_length: u32,
    count: u32,
    each: u32,
) -> *mut App {
    // SAFETY: the caller gives two spans that live during the call.
    let (level, thing) = unsafe {
        (
            std::slice::from_raw_parts(level, level_length as usize),
            std::slice::from_raw_parts(thing, thing_length as usize),
        )
    };
    let text = |bytes| String::from_utf8_lossy(bytes).into_owned();
    match new(&text(level), &text(thing), count, each != 0) {
        Ok(app) => Box::into_raw(Box::new(app)),
        Err(err) => {
            eprintln!("{err}");
            std::ptr::null_mut()
        }
    }
}

/// Run `ticks` fixed ticks, a frame for each.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scene_step(app: *mut App, ticks: u32) {
    // SAFETY: see the top.
    unsafe { &mut *app }.step_ticks(ticks.into());
}

/// What the rule took in the last tick, in milliseconds.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scene_rule_ms(app: *mut App) -> f64 {
    // SAFETY: see the top.
    unsafe { &*app }.resources.expect::<Steering>().took
}

/// Write x, y and z of every mover, in the order they were made. `to` has room for `room` numbers. Gives how many
/// were written.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scene_places(app: *mut App, to: *mut f32, room: u32) -> u32 {
    // SAFETY: see the top; the caller has room for `room` numbers.
    let (app, to) = unsafe { (&*app, std::slice::from_raw_parts_mut(to, room as usize)) };
    let mut written = 0;
    let (triples, _) = to.as_chunks_mut::<3>();
    for (entity, to) in app.resources.expect::<Steering>().movers.iter().zip(triples) {
        if let Ok(transform) = app.world.get::<&Transform>(*entity) {
            *to = transform.translation.to_array();
            written += 3;
        }
    }
    written
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn scene_free(app: *mut App) {
    // SAFETY: made by `scene_new`, and given back once.
    drop(unsafe { Box::from_raw(app) });
}
