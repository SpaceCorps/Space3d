//! {{title}} — a 3D physics game built with [Space3d](https://github.com/SpaceCorps/Space3d).
//!
//! Roll the ball with the arrow keys / WASD (Space jumps) and knock the crates off the arena.
//! Physics (rapier) runs on the deterministic fixed tick, so the same inputs always give the
//! same result — see `tests/input.rs`.
//!
//! The level (arena, ball, crates, lights and camera) is `assets/scene.ron`; `space3d editor`
//! edits it. The code gives its entities behaviour by their `Tags` ([`add_behaviour`]): `ball`,
//! `crate`, `solid` (it does not move) and `follow` (a camera following the ball).
//!
//! * [`build`] — engine plugins + [`GamePlugin`] (used by `src/main.rs` and `mobile/`).
//! * [`GamePlugin`] — only the gameplay, so tests and stories can run it headless.

use space3d::level::{self, MeshSource};
use space3d::prelude::*;
use space3d::scene::ComponentRegistry;

pub mod stories;

/// The level, compiled into the game.
const LEVEL: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/scene.ron"));

/// The ball the player rolls (tag `ball`).
#[derive(Clone, Copy, Debug, Default)]
pub struct Ball {
    /// Where it started, noted on the first tick; it comes back there after falling off.
    pub start: Option<Vec3>,
}

/// A crate that scores a point when it falls off the arena (tag `crate`).
pub struct Crate;

/// A camera that follows the ball (tag `follow`).
#[derive(Clone, Copy, Debug, Default)]
pub struct FollowCamera {
    /// Offset from the ball: where the level puts the camera, noted on the first tick.
    pub offset: Option<Vec3>,
}

/// Game state.
#[derive(Default, Debug)]
pub struct Score {
    /// Crates knocked off the arena.
    pub crates: u32,
    /// Times the ball fell off.
    pub falls: u32,
}

/// Marks what [`add_behaviour`] gave behaviour to, so that new tags take exactly that back.
struct Tagged;

/// Jump requested this frame (set in `Update`, consumed on the next fixed tick).
#[derive(Default)]
struct JumpRequest(bool);

/// Top speed on the ground (m/s).
pub const MAX_SPEED: f32 = 6.0;
/// How quickly the ball reaches `MAX_SPEED` (1/s).
pub const ACCELERATION: f32 = 8.0;
/// Upward speed of a jump (m/s).
pub const JUMP_SPEED: f32 = 5.5;

/// Names of the input actions (bound in [`bind_controls`]).
pub mod actions {
    /// Roll towards −x.
    pub const LEFT: &str = "left";
    /// Roll towards +x.
    pub const RIGHT: &str = "right";
    /// Roll away from the camera.
    pub const FORWARD: &str = "forward";
    /// Roll towards the camera.
    pub const BACK: &str = "back";
    /// Jump.
    pub const JUMP: &str = "jump";
    /// Quit.
    pub const QUIT: &str = "quit";
}

/// Configure the complete game: engine plugins + [`GamePlugin`].
pub fn build(app: &mut App) {
    app.add_plugin(DefaultPlugins::new().window(WindowPlugin {
        title: "{{title}}".into(),
        canvas_id: Some("space3d".into()),
        ..WindowPlugin::default()
    }));
    app.add_plugin(GamePlugin);
}

/// What `space3d editor` (`src/bin/editor.rs`) opens: the game's scene, paused, ready to edit.
pub fn editor_scene(app: &mut App) {
    app.add_plugin(GamePlugin);
}

/// The gameplay.
pub struct GamePlugin;

impl Plugin for GamePlugin {
    fn build(&self, app: &mut App) {
        app.add_plugin(InputPlugin);
        app.add_plugin(PhysicsPlugin::default());
        bind_controls(app.resources.expect_mut::<ActionMap>());
        app.init_resource::<Score>();
        app.init_resource::<JumpRequest>();
        remember_for_stop(app.resources.init::<ComponentRegistry>());
        app.add_system(Stage::Startup, setup_scene);
        // The models and pictures the level names by path (`assets/...`).
        app.add_plugin(space3d::level_assets::LevelAssetsPlugin::default());
        // Before the tick, also for entities that appear later (the editor, your code).
        app.add_system(Stage::PreUpdate, add_behaviour);
        app.add_system(Stage::Update, read_jump);
        // Gameplay runs on the deterministic fixed tick, so nothing moves while the editor
        // edits the paused scene.
        app.add_system(Stage::FixedUpdate, roll_ball);
        app.add_system(Stage::FixedUpdate, fall_off);
        app.add_system(Stage::FixedUpdate, follow_camera);
        // A game does not close its browser tab.
        #[cfg(not(target_arch = "wasm32"))]
        app.add_system(Stage::Update, quit_on_escape);
    }
}

/// What playing changes besides the scene's own components: the editor's Stop puts these back.
fn remember_for_stop(registry: &mut ComponentRegistry) {
    registry.register_snapshot_only::<Ball>("Ball");
    registry.register_snapshot_only::<FollowCamera>("FollowCamera");
    if !registry.is_registered::<Velocity>() {
        registry.register_snapshot_only::<Velocity>("Velocity");
    }
}

/// Keyboard + touch bindings (screen edges act as a d-pad, the centre jumps).
pub fn bind_controls(map: &mut ActionMap) {
    let region = |min: (f32, f32), max: (f32, f32)| Binding::TouchRegion {
        min: Vec2::new(min.0, min.1),
        max: Vec2::new(max.0, max.1),
    };
    map.bind(actions::LEFT, Binding::Key(KeyCode::ArrowLeft))
        .bind(actions::LEFT, Binding::Key(KeyCode::KeyA))
        .bind(actions::LEFT, region((0.0, 0.25), (0.25, 0.75)))
        .bind(actions::RIGHT, Binding::Key(KeyCode::ArrowRight))
        .bind(actions::RIGHT, Binding::Key(KeyCode::KeyD))
        .bind(actions::RIGHT, region((0.75, 0.25), (1.0, 0.75)))
        .bind(actions::FORWARD, Binding::Key(KeyCode::ArrowUp))
        .bind(actions::FORWARD, Binding::Key(KeyCode::KeyW))
        .bind(actions::FORWARD, region((0.25, 0.0), (0.75, 0.25)))
        .bind(actions::BACK, Binding::Key(KeyCode::ArrowDown))
        .bind(actions::BACK, Binding::Key(KeyCode::KeyS))
        .bind(actions::BACK, region((0.25, 0.75), (0.75, 1.0)))
        .bind(actions::JUMP, Binding::Key(KeyCode::Space))
        .bind(actions::JUMP, region((0.25, 0.25), (0.75, 0.75)))
        .bind(actions::QUIT, Binding::Key(KeyCode::Escape));
}

/// A transform at `p`.
fn at(p: Vec3) -> Transform {
    Transform::from_xyz(p.x, p.y, p.z)
}

/// Spawn the level and set the ambient light.
pub fn setup_scene(ctx: &mut SystemCtx) {
    if let Err(err) = level::load_level(ctx, LEVEL) {
        space3d::tracing::error!("assets/scene.ron: {err}");
    }
    ctx.resources.insert(AmbientLight {
        color: Vec3::new(0.65, 0.75, 1.0),
        intensity: 0.2,
    });
}

/// Give tagged entities their behaviour.
pub fn add_behaviour(ctx: &mut SystemCtx) {
    for (entity, tags) in level::changed_tags(ctx.world) {
        let world = &mut *ctx.world;
        if world.remove_one::<Tagged>(entity).is_ok() {
            let _ = world.remove_one::<Ball>(entity);
            let _ = world.remove_one::<Crate>(entity);
            let _ = world.remove_one::<FollowCamera>(entity);
            let _ = world.remove_one::<RigidBody>(entity);
            let _ = world.remove_one::<Collider>(entity);
            let _ = world.remove_one::<Velocity>(entity);
            let _ = world.remove_one::<Friction>(entity);
        }
        if ["ball", "crate", "solid", "follow"].iter().any(|t| tags.has(t)) {
            let _ = world.insert_one(entity, Tagged);
        }
        let collider = collider_of(world.get::<&MeshSource>(entity).ok().as_deref());
        if tags.has("ball") {
            let _ = world.insert(
                entity,
                (Ball::default(), RigidBody::Dynamic, collider, Velocity::default(), Friction(1.0)),
            );
        } else if tags.has("crate") {
            let _ = world.insert(entity, (Crate, RigidBody::Dynamic, collider, Velocity::default()));
        } else if tags.has("solid") {
            let _ = world.insert(entity, (RigidBody::Fixed, collider));
        }
        if tags.has("follow") {
            let _ = world.insert_one(entity, FollowCamera::default());
        }
    }
}

/// A collider the shape of the entity's mesh; the transform's scale applies to it too.
fn collider_of(mesh: Option<&MeshSource>) -> Collider {
    match mesh {
        Some(&MeshSource::Sphere { radius, .. }) => Collider::ball(radius),
        Some(&MeshSource::Cube { size }) => Collider::cuboid(Vec3::splat(size)),
        Some(&MeshSource::Plane { size }) => Collider::cuboid(Vec3::new(size, 0.01, size)),
        _ => Collider::cuboid(Vec3::ONE),
    }
}

fn read_jump(ctx: &mut SystemCtx) {
    if ctx.resources.expect::<ActionState>().just_pressed(actions::JUMP) {
        ctx.resources.expect_mut::<JumpRequest>().0 = true;
    }
}

/// Steer the ball by changing its velocity; physics does the rest.
pub fn roll_ball(ctx: &mut SystemCtx) {
    let dt = ctx.time().fixed_delta.as_secs_f32();
    let (x, z) = {
        let a = ctx.resources.expect::<ActionState>();
        (
            a.axis(actions::LEFT, actions::RIGHT),
            a.axis(actions::FORWARD, actions::BACK),
        )
    };
    let jump = std::mem::take(&mut ctx.resources.expect_mut::<JumpRequest>().0);
    let target = Vec3::new(x, 0.0, z).normalize_or_zero() * MAX_SPEED;
    let mut ball = None;
    for (entity, transform, velocity, _) in ctx.world.query_mut::<(Entity, &Transform, &mut Velocity, &Ball)>() {
        let horizontal = Vec3::new(velocity.linear.x, 0.0, velocity.linear.z);
        let blend = (ACCELERATION * dt).min(1.0);
        let new = horizontal.lerp(target, blend);
        velocity.linear.x = new.x;
        velocity.linear.z = new.z;
        ball = Some((entity, transform.translation));
    }
    if jump && let Some((entity, position)) = ball {
        let physics = ctx.resources.expect::<Physics>();
        let filter = RayFilter {
            exclude: Some(entity),
            ..Default::default()
        };
        let grounded = physics.raycast_with(position, Vec3::NEG_Y, 0.6, filter).is_some();
        if grounded && let Ok(mut velocity) = ctx.world.get::<&mut Velocity>(entity) {
            velocity.linear.y = JUMP_SPEED;
        }
    }
}

/// Count crates that fell off; put the ball back when it falls.
pub fn fall_off(ctx: &mut SystemCtx) {
    let fallen: Vec<Entity> = ctx
        .world
        .query::<(Entity, &Transform, &Crate)>()
        .iter()
        .filter(|(_, t, _)| t.translation.y < -5.0)
        .map(|(e, _, _)| e)
        .collect();
    for e in &fallen {
        let _ = ctx.world.despawn(*e);
    }
    let mut ball_fell = false;
    for (transform, velocity, ball) in ctx.world.query_mut::<(&mut Transform, &mut Velocity, &mut Ball)>() {
        let start = *ball.start.get_or_insert(transform.translation);
        if transform.translation.y < -10.0 {
            *transform = at(start);
            *velocity = Velocity::default();
            ball_fell = true;
        }
    }
    let score = ctx.resources.expect_mut::<Score>();
    score.crates += fallen.len() as u32;
    score.falls += u32::from(ball_fell);
}

/// Smoothly follow the ball.
pub fn follow_camera(ctx: &mut SystemCtx) {
    let dt = ctx.time().fixed_delta.as_secs_f32();
    let Some(ball) = ctx
        .world
        .query::<(&Transform, &Ball)>()
        .iter()
        .next()
        .map(|(t, _)| t.translation)
    else {
        return;
    };
    for (transform, follow) in ctx.world.query_mut::<(&mut Transform, &mut FollowCamera)>() {
        let offset = *follow.offset.get_or_insert(transform.translation - ball);
        let eye = transform.translation.lerp(ball + offset, (4.0 * dt).min(1.0));
        *transform = at(eye).looking_at(ball, Vec3::Y);
    }
}

/// Esc quits.
pub fn quit_on_escape(ctx: &mut SystemCtx) {
    if ctx.resources.expect::<ActionState>().just_pressed(actions::QUIT) {
        ctx.send(AppExit);
    }
}
