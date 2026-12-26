//! Gameplay tests driven by simulated input. Every step is exactly one fixed tick (1/60 s),
//! so physics results are reproducible; no window or GPU needed.

use {{crate_name}}::{Ball, Crate, GamePlugin, Score};
use space3d::level::{MeshSource, Tags};
use space3d::prelude::*;
use space3d::test::prelude::*;

fn game() -> TestApp {
    let mut app = TestApp::no_render();
    app.add_plugin(GamePlugin);
    app.step_ticks(30); // start-up + let the crates settle
    app
}

fn ball(app: &TestApp) -> Vec3 {
    app.translation(app.entities_with::<Ball>()[0])
}

#[test]
fn the_level_gives_tagged_entities_their_behaviour() {
    let mut app = game();
    assert_eq!(app.entities_with::<Crate>().len(), 18);
    assert_eq!(app.entities_with::<Ball>().len(), 1);
    // Also an entity that appears later: added in the editor, or by your code.
    let extra = app.world.spawn((
        Tags::new(["crate"]),
        Transform::from_xyz(3.0, 4.0, 0.0),
        MeshSource::Cube { size: 1.0 },
    ));
    app.step_ticks(60);
    assert_eq!(app.entities_with::<Crate>().len(), 19);
    let y = app.translation(extra).y;
    assert!((y - 0.5).abs() < 0.1, "the new crate did not fall onto the arena: y = {y}");
}

#[test]
fn forward_rolls_the_ball_away_from_the_camera() {
    let mut app = game();
    let start = ball(&app);
    app.hold_key(KeyCode::ArrowUp, 60);
    let end = ball(&app);
    assert!(end.z < start.z - 2.0, "{start} -> {end}");
}

#[test]
fn space_jumps_only_from_the_ground() {
    let mut app = game();
    let rest = ball(&app);
    app.tap_key(KeyCode::Space);
    app.step_ticks(8);
    let air = ball(&app);
    assert!(air.y > rest.y + 0.5, "no jump: {rest} -> {air}");
    // A second press mid-air does nothing.
    app.tap_key(KeyCode::Space);
    app.step_ticks(20);
    let later = ball(&app);
    assert!(later.y < air.y + 1.0, "double jump: {air} -> {later}");
}

#[test]
fn falling_off_respawns_the_ball() {
    let mut app = game();
    let start = ball(&app);
    app.press_key(KeyCode::ArrowRight); // roll off the right edge…
    app.run_until(|app| app.resource::<Score>().falls >= 1, 600)
        .expect("the ball never fell off");
    app.release_key(KeyCode::ArrowRight);
    app.step_ticks(30);
    let p = ball(&app);
    assert!(p.distance(start) < 1.5, "not respawned at the start: {p}");
}

#[test]
fn physics_is_deterministic() {
    let script = InputScript::new()
        .hold_key(0, KeyCode::ArrowUp, 50)
        .hold_key(20, KeyCode::ArrowLeft, 25)
        .hold_key(40, KeyCode::Space, 1);
    let run = || {
        let mut app = game();
        app.play(&script);
        app.step_ticks(60);
        let crates: Vec<Vec3> = app
            .entities_with::<Crate>()
            .into_iter()
            .map(|e| app.translation(e))
            .collect();
        (ball(&app), crates)
    };
    assert_eq!(run(), run());
}
