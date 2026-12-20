//! Visual scripting demo: the game logic is three graphs, edited live in the graph editor.
//!
//! ```sh
//! cargo run -p graph_demo                                 # editor window, playing
//! cargo run -p graph_demo -- --frames 600 --screenshot graph_demo.png
//! cargo run -p graph_demo -- --headless --frames 400      # headless smoke run (prints the log)
//! ```
//!
//! * **Door trigger** (`space3d_graph::demo::door_graph`): when the player enters the trigger
//!   in front of the door, the door slides up (and a `door_opened` event is sent); 90 ticks after
//!   the player left it, it closes again.
//! * **Coins** (`coin_graph`): on trigger enter, send `coin` with their value and despawn.
//! * **Game manager** (`score_graph`): adds up `coin` and `door_opened` events and logs the score.
//!
//! The player walks a fixed path (Rust code, on the fixed tick); physics sensors report the
//! overlaps, which the `physics` bridge of `space3d-graph` hands to the scripts. The Script
//! graph tab (bottom dock; Window menu or F6) shows the nodes run: select an entity to see its
//! script, and edit it while the game runs (Space pauses, with the pointer outside the graph).

use space3d_core::prelude::*;
use space3d_editor::{DockArea, EditorConfig, EditorState, GraphEditor, MeshSource, run_editor};
use space3d_graph::{GraphLog, GraphPlugin, Script, ScriptState, Value, demo};
use space3d_physics::{Collider, PhysicsPlugin, RigidBody, Sensor};
use space3d_render::{Camera3d, DirectionalLight, Material};

/// Path of the player: (point, ticks to wait there).
const PATH: [(Vec3, u32); 6] = [
    (Vec3::new(-6.0, 0.5, 4.0), 20),
    (Vec3::new(-1.0, 0.5, 4.0), 0),
    (Vec3::new(3.5, 0.5, 2.5), 0),
    (Vec3::new(3.5, 0.5, 0.2), 70),
    (Vec3::new(3.5, 0.5, -5.0), 40),
    (Vec3::new(-6.0, 0.5, -5.0), 0),
];
const SPEED: f32 = 4.0;

/// The walking player.
struct Walker {
    next: usize,
    wait: u32,
}

fn setup(app: &mut App) {
    app.add_plugin(PhysicsPlugin::default());
    app.add_plugin(GraphPlugin::default());
    // Show the script graph tab (bottom dock) from the start.
    if let Some(state) = app.resources.get_mut::<EditorState>() {
        state.layout.open(GraphEditor::PANEL_ID, DockArea::Bottom);
    }
    let w = &mut app.world;
    w.spawn((
        Name("Camera".into()),
        Transform::from_xyz(-2.0, 9.0, 11.0).looking_at(Vec3::new(0.5, 0.0, -0.5), Vec3::Y),
        Camera3d::default().with_clear_color(Vec4::new(0.05, 0.06, 0.09, 1.0)),
    ));
    w.spawn((
        Name("Sun".into()),
        Transform::from_xyz(0.0, 6.0, 0.0).looking_at(Vec3::new(-0.4, -1.0, -0.6), Vec3::Y),
        DirectionalLight {
            color: Vec3::new(1.0, 0.95, 0.9),
            intensity: 2.2,
        },
    ));
    w.spawn((
        Name("Ground".into()),
        Transform::IDENTITY,
        MeshSource::Plane { size: 18.0 },
        Material::srgb(0.32, 0.35, 0.38),
    ));
    // A wall with a doorway at x = 3.5, z = -2.
    for (x, len) in [(-2.25, 9.5), (6.75, 4.5)] {
        w.spawn((
            Name("Wall".into()),
            Transform::from_xyz(x, 1.0, -2.0).with_scale(Vec3::new(len, 2.0, 0.4)),
            MeshSource::Cube { size: 1.0 },
            Material::srgb(0.55, 0.5, 0.45),
        ));
    }
    w.spawn((
        Name("Door".into()),
        Transform::from_xyz(3.5, 1.0, -2.0).with_scale(Vec3::new(2.0, 2.0, 0.3)),
        MeshSource::Cube { size: 1.0 },
        Material::srgb(0.75, 0.35, 0.2).with_metallic_roughness(0.3, 0.5),
    ));
    w.spawn((
        Name("Door trigger".into()),
        Transform::from_xyz(3.5, 0.5, 0.0),
        Collider::cuboid(Vec3::new(2.0, 1.0, 1.6)),
        Sensor,
        Script::new(demo::door_graph("Door", 2.2, 90)),
    ));
    // On the player's path.
    for (i, (x, z)) in [(-4.0, 4.0), (-2.0, 4.0), (0.5, 3.5), (2.0, 3.0)]
        .into_iter()
        .enumerate()
    {
        w.spawn((
            Name(format!("Coin {}", i + 1)),
            Transform::from_xyz(x, 0.5, z),
            MeshSource::Sphere {
                radius: 0.3,
                sectors: 20,
                stacks: 10,
            },
            Material::srgb(1.0, 0.8, 0.2).with_metallic_roughness(0.9, 0.3),
            Collider::ball(0.3),
            Sensor,
            Script::new(demo::coin_graph(5)),
        ));
    }
    w.spawn((
        Name("Player".into()),
        Transform {
            translation: PATH[0].0,
            ..Transform::IDENTITY
        },
        MeshSource::Sphere {
            radius: 0.4,
            sectors: 24,
            stacks: 12,
        },
        Material::srgb(0.3, 0.6, 1.0),
        RigidBody::KinematicPosition,
        Collider::ball(0.4),
        Walker {
            next: 1,
            wait: PATH[0].1,
        },
    ));
    w.spawn((Name("Game manager".into()), Script::new(demo::score_graph())));

    app.add_system(Stage::FixedUpdate, walk);
    app.add_system(Stage::Last, print_log);
    space3d_ui::UiAppExt::add_ui_system(app, hud);
}

/// `FixedUpdate`: walk the path (loops).
fn walk(sys: &mut SystemCtx) {
    let step = SPEED * sys.time().fixed_delta_secs();
    for (t, w) in sys.world.query_mut::<(&mut Transform, &mut Walker)>() {
        if w.wait > 0 {
            w.wait -= 1;
            continue;
        }
        let (target, wait) = PATH[w.next];
        let d = target - t.translation;
        if d.length() <= step {
            t.translation = target;
            w.wait = wait;
            w.next = (w.next + 1) % PATH.len();
        } else {
            t.translation += d.normalize() * step;
        }
    }
}

/// Echo new script log lines to stdout (handy in headless runs).
fn print_log(sys: &mut SystemCtx) {
    let seen = sys.resources.init::<LogSeen>().0;
    let Some(log) = sys.resources.get::<GraphLog>() else {
        return;
    };
    let total = log.lines.len();
    for (tick, _, text) in log.lines.iter().skip(seen.min(total)) {
        println!("[tick {tick}] {text}");
    }
    sys.resources.init::<LogSeen>().0 = total;
}

#[derive(Default)]
struct LogSeen(usize);

/// Score in the corner of the viewport, read from the game manager's script variables.
fn hud(ctx: &space3d_ui::egui::Context, sys: &mut SystemCtx) {
    let score = sys
        .world
        .query::<(&Name, &ScriptState)>()
        .iter()
        .find(|(n, _)| n.0 == "Game manager")
        .and_then(|(_, s)| s.vars.get("score").cloned())
        .unwrap_or(Value::Int(0));
    let area = sys
        .resources
        .get::<space3d_ui::ToolDockArea>()
        .map_or(ctx.content_rect(), |a| a.0);
    space3d_ui::egui::Area::new(space3d_ui::egui::Id::unique("graph_demo_hud"))
        .fixed_pos(area.right_top() + space3d_ui::egui::vec2(-150.0, 10.0))
        .show(ctx, |ui| {
            ui.heading(format!("Score: {score}"));
        });
}

/// `--screenshot` support: capture at frame `at`, write the PNG, then quit.
fn screenshot_system(app: &mut App, path: String, at: u64) {
    let mut task: Option<space3d_tasks::Task<Result<ImageData, space3d_render::RenderError>>> = None;
    let mut requested = false;
    app.add_system(Stage::Last, move |sys| {
        let frame = sys.time().frame;
        if !requested && frame >= at {
            requested = true;
            task = sys.resources.get_mut::<space3d_render::Renderer>().map(|r| r.capture());
            if task.is_none() {
                eprintln!("screenshot failed: no renderer");
                sys.send(AppExit);
                return;
            }
        }
        if let Some(t) = &mut task {
            if let Some(r) = sys.resources.get::<space3d_render::Renderer>() {
                r.poll();
            }
            match t.poll() {
                Some(Ok(img)) => {
                    task = None;
                    let written = space3d_assets::edit::texture::encode_png(&img)
                        .map_err(|e| e.to_string())
                        .and_then(|png| std::fs::write(&path, png).map_err(|e| e.to_string()));
                    match written {
                        Ok(()) => println!("screenshot saved to {path} ({}x{})", img.width, img.height),
                        Err(e) => eprintln!("screenshot failed: {path}: {e}"),
                    }
                    sys.send(AppExit);
                }
                Some(Err(e)) => {
                    task = None;
                    eprintln!("screenshot failed: {e}");
                    sys.send(AppExit);
                }
                None if frame >= at + 600 => {
                    eprintln!("screenshot failed: capture did not finish");
                    sys.send(AppExit);
                }
                None => {}
            }
        }
    });
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let frames: Option<u64> = arg("--frames").and_then(|n| n.parse().ok());
    let screenshot = arg("--screenshot");
    let at = frames.unwrap_or(600).max(1);
    let exit_after = if screenshot.is_some() { None } else { frames };
    let mut config = EditorConfig::new("Space3d — graph demo").with_setup(move |app: &mut App| {
        setup(app);
        if let Some(path) = screenshot.clone() {
            screenshot_system(app, path, at);
        }
    });
    config.start_paused = false;
    config.exit_after_frames = exit_after;
    if args.iter().any(|a| a == "--headless") {
        config.headless = Some((1600, 900));
    }
    run_editor(config.with_env());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The whole demo, headless and without rendering: coins are collected, the door opens and
    /// the score adds up, the same way every run.
    #[test]
    fn door_opens_and_score_counts() {
        let run = || {
            let mut app = App::new();
            setup(&mut app);
            let door = app
                .world
                .query::<(Entity, &Name)>()
                .iter()
                .find(|(_, n)| n.0 == "Door")
                .map(|(e, _)| e)
                .unwrap();
            let mut max_y: f32 = 0.0;
            for _ in 0..400 {
                app.step_ticks(1);
                max_y = max_y.max(app.world.get::<&Transform>(door).unwrap().translation.y);
            }
            let log: Vec<String> = app
                .resources
                .expect::<GraphLog>()
                .texts()
                .iter()
                .map(|s| s.to_string())
                .collect();
            (max_y, log)
        };
        let (max_y, log) = run();
        assert!(max_y > 3.0, "door opened (max y {max_y})");
        assert!(log.iter().any(|l| l == "Score: 20"), "{log:?}");
        assert!(log.iter().any(|l| l == "Door bonus! Score: 30"), "{log:?}");
        assert_eq!(run().1, log, "deterministic");
    }
}
