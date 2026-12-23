//! {{title}} — a [Space3d](https://github.com/SpaceCorps/Space3d) game.
//!
//! The level (ground, player, props, light and camera) is `assets/scene.ron`; `space3d editor`
//! edits it. The code gives its entities behaviour by their `Tags` ([`add_behaviour`]).
//!
//! * [`build`] configures the whole app: engine plugins (window, renderer, input, audio, …)
//!   plus [`GamePlugin`]. `space3d::main!` in `src/main.rs` and `mobile/` call it.
//! * [`GamePlugin`] is only the gameplay, so tests and stories can run it headless.

use space3d::level::{self, Tags};
use space3d::prelude::*;

pub mod stories;

/// The level, compiled into the game.
const LEVEL: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/scene.ron"));

/// The cube the player moves (tag `player`).
pub struct Player;

/// A cube spinning at this many radians per second (tag `spin:<speed>`).
pub struct Spin(pub f32);

/// Marks what [`add_behaviour`] gave behaviour to, so that new tags take exactly that back.
struct Tagged;

/// Player speed in units per second.
pub const PLAYER_SPEED: f32 = 3.0;

/// The player stays within `±ARENA` on the x and z axes.
pub const ARENA: f32 = 4.0;

/// Names of the input actions (bound in [`bind_controls`]).
pub mod actions {
    /// Move towards −x.
    pub const LEFT: &str = "left";
    /// Move towards +x.
    pub const RIGHT: &str = "right";
    /// Move away from the camera (−z).
    pub const FORWARD: &str = "forward";
    /// Move towards the camera (+z).
    pub const BACK: &str = "back";
    /// Quit the game.
    pub const QUIT: &str = "quit";
}

/// Configure the complete game: engine plugins + [`GamePlugin`].
pub fn build(app: &mut App) {
    app.add_plugin(DefaultPlugins::new().window(WindowPlugin {
        title: "{{title}}".into(),
        // The web build renders into <canvas id="space3d"> (web/index.html).
        canvas_id: Some("space3d".into()),
        ..WindowPlugin::default()
    }));
    app.add_plugin(GamePlugin);
}

/// What `space3d editor` (`src/bin/editor.rs`) opens: the game's scene, paused, ready to edit.
pub fn editor_scene(app: &mut App) {
    app.add_plugin(GamePlugin);
}

/// The gameplay: controls, scene and systems.
pub struct GamePlugin;

impl Plugin for GamePlugin {
    fn build(&self, app: &mut App) {
        app.add_plugin(InputPlugin); // no-op when the engine plugins already added it
        bind_controls(app.resources.expect_mut::<ActionMap>());
        app.add_system(Stage::Startup, setup_scene);
        // The models and pictures the level names by path (`assets/...`).
        app.add_plugin(space3d::level_assets::LevelAssetsPlugin::default());
        // Before the tick, also for entities that appear later (the editor, your code).
        app.add_system(Stage::PreUpdate, add_behaviour);
        // Gameplay runs on the deterministic fixed tick (60 Hz by default), so nothing moves
        // while the editor edits the paused scene.
        app.add_system(Stage::FixedUpdate, move_player);
        app.add_system(Stage::FixedUpdate, spin);
        // A game does not close its browser tab.
        #[cfg(not(target_arch = "wasm32"))]
        app.add_system(Stage::Update, quit_on_escape);
    }
}

/// Keyboard + touch bindings. Touching the left/right/top/bottom edge of the screen acts as a
/// virtual d-pad on phones.
pub fn bind_controls(map: &mut ActionMap) {
    let edge = |min: (f32, f32), max: (f32, f32)| Binding::TouchRegion {
        min: Vec2::new(min.0, min.1),
        max: Vec2::new(max.0, max.1),
    };
    map.bind(actions::LEFT, Binding::Key(KeyCode::ArrowLeft))
        .bind(actions::LEFT, Binding::Key(KeyCode::KeyA))
        .bind(actions::LEFT, edge((0.0, 0.25), (0.25, 0.75)))
        .bind(actions::RIGHT, Binding::Key(KeyCode::ArrowRight))
        .bind(actions::RIGHT, Binding::Key(KeyCode::KeyD))
        .bind(actions::RIGHT, edge((0.75, 0.25), (1.0, 0.75)))
        .bind(actions::FORWARD, Binding::Key(KeyCode::ArrowUp))
        .bind(actions::FORWARD, Binding::Key(KeyCode::KeyW))
        .bind(actions::FORWARD, edge((0.25, 0.0), (0.75, 0.25)))
        .bind(actions::BACK, Binding::Key(KeyCode::ArrowDown))
        .bind(actions::BACK, Binding::Key(KeyCode::KeyS))
        .bind(actions::BACK, edge((0.25, 0.75), (0.75, 1.0)))
        .bind(actions::QUIT, Binding::Key(KeyCode::Escape));
}

/// Spawn the level and set the ambient light.
pub fn setup_scene(ctx: &mut SystemCtx) {
    if let Err(err) = level::load_level(ctx, LEVEL) {
        space3d::tracing::error!("assets/scene.ron: {err}");
    }
    ctx.resources.insert(AmbientLight {
        color: Vec3::new(0.7, 0.8, 1.0),
        intensity: 0.2,
    });
}

/// Give tagged entities their behaviour.
pub fn add_behaviour(ctx: &mut SystemCtx) {
    for (entity, tags) in level::changed_tags(ctx.world) {
        if ctx.world.remove_one::<Tagged>(entity).is_ok() {
            let _ = ctx.world.remove_one::<Player>(entity);
            let _ = ctx.world.remove_one::<Spin>(entity);
        }
        let player = tags.has("player");
        let spin = spin_speed(&tags);
        if player {
            let _ = ctx.world.insert_one(entity, Player);
        }
        if let Some(speed) = spin {
            let _ = ctx.world.insert_one(entity, Spin(speed));
        }
        if player || spin.is_some() {
            let _ = ctx.world.insert_one(entity, Tagged);
        }
    }
}

/// The speed of the tags `spin:<speed>` (radians per second) or plain `spin`.
fn spin_speed(tags: &Tags) -> Option<f32> {
    match tags.value("spin") {
        Some(speed) => speed.parse().ok(),
        None => tags.has("spin").then_some(1.0),
    }
}

/// Move the player from the input actions (fixed tick → deterministic).
pub fn move_player(ctx: &mut SystemCtx) {
    let dt = ctx.time().fixed_delta.as_secs_f32();
    let actions = ctx.resources.expect::<ActionState>();
    let dir = Vec3::new(
        actions.axis(actions::LEFT, actions::RIGHT),
        0.0,
        actions.axis(actions::FORWARD, actions::BACK),
    );
    if dir == Vec3::ZERO {
        return;
    }
    let step = dir.normalize() * PLAYER_SPEED * dt;
    for (transform, _) in ctx.world.query_mut::<(&mut Transform, &Player)>() {
        let p = transform.translation + step;
        transform.translation = Vec3::new(p.x.clamp(-ARENA, ARENA), p.y, p.z.clamp(-ARENA, ARENA));
    }
}

/// Rotate the props.
pub fn spin(ctx: &mut SystemCtx) {
    let dt = ctx.time().fixed_delta.as_secs_f32();
    for (transform, spin) in ctx.world.query_mut::<(&mut Transform, &Spin)>() {
        transform.rotation = (Quat::from_rotation_y(spin.0 * dt) * transform.rotation).normalize();
    }
}

/// Esc (or the Back button) quits.
pub fn quit_on_escape(ctx: &mut SystemCtx) {
    if ctx.resources.expect::<ActionState>().just_pressed(actions::QUIT) {
        ctx.send(AppExit);
    }
}
