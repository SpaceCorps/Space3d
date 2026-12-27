//! Interpreter semantics, determinism, RON round trip and the step budget.

use space3d_core::prelude::*;
use space3d_graph::*;
use space3d_scene::{ComponentRegistry, Scene, save_world};

fn s(v: &str) -> Value {
    Value::String(v.into())
}

fn app() -> App {
    let mut app = App::new();
    app.add_plugin(GraphPlugin::default());
    app
}

fn log(app: &App) -> Vec<String> {
    app.resources
        .expect::<GraphLog>()
        .lines
        .iter()
        .map(|(t, _, m)| format!("{t}:{m}"))
        .collect()
}

fn var(app: &App, e: Entity, name: &str) -> Value {
    app.world
        .get::<&ScriptState>(e)
        .unwrap()
        .vars
        .get(name)
        .cloned()
        .unwrap_or_default()
}

#[test]
fn start_runs_once_and_tick_every_tick() {
    let mut g = Graph::new("t");
    let start = g.add_node("event.start", [0.0, 0.0]);
    let log_start = g.node("util.log", [0.0, 0.0], &[("message", s("start"))]);
    g.link(start, "then", log_start, "in");
    let tick = g.add_node("event.tick", [0.0, 0.0]);
    let log_tick = g.add_node("util.log", [0.0, 0.0]);
    g.link(tick, "then", log_tick, "in");
    g.link(tick, "tick", log_tick, "message");

    let mut app = app();
    app.world.spawn((Script::new(g),));
    app.step_ticks(3);
    // Time::tick counts ticks already run: the first tick is 0.
    assert_eq!(log(&app), ["0:start", "0:0", "1:1", "2:2"]);
}

#[test]
fn branch_math_and_sequence_order() {
    // On Start → Sequence: [then 0] Branch(3 > 2) → log "yes" / "no"; [then 1] log 2+0.5.
    let mut g = Graph::new("t");
    let start = g.add_node("event.start", [0.0, 0.0]);
    let seq = g.add_node("flow.sequence", [0.0, 0.0]);
    let gt = g.node(
        "logic.greater",
        [0.0, 0.0],
        &[("a", Value::Float(3.0)), ("b", Value::Int(2))],
    );
    let br = g.add_node("flow.branch", [0.0, 0.0]);
    let yes = g.node("util.log", [0.0, 0.0], &[("message", s("yes"))]);
    let no = g.node("util.log", [0.0, 0.0], &[("message", s("no"))]);
    let yes2 = g.node("util.log", [0.0, 0.0], &[("message", s("after yes"))]);
    let add = g.node(
        "math.add",
        [0.0, 0.0],
        &[("a", Value::Int(2)), ("b", Value::Float(0.5))],
    );
    let sum = g.add_node("util.log", [0.0, 0.0]);
    g.link(start, "then", seq, "in");
    g.link(seq, "then 0", br, "in");
    g.link(gt, "result", br, "condition");
    g.link(br, "true", yes, "in");
    g.link(br, "false", no, "in");
    g.link(yes, "then", yes2, "in");
    g.link(seq, "then 1", sum, "in");
    g.link(add, "result", sum, "message");

    let mut app = app();
    app.world.spawn((Script::new(g),));
    app.step_ticks(1);
    // The whole `then 0` chain runs before `then 1`.
    assert_eq!(log(&app), ["0:yes", "0:after yes", "0:2.500"]);
}

#[test]
fn delay_counts_ticks_and_ignores_retrigger() {
    let mut g = Graph::new("t");
    let tick = g.add_node("event.tick", [0.0, 0.0]);
    let delay = g.node("flow.delay", [0.0, 0.0], &[("ticks", Value::Int(10))]);
    let l = g.node("util.log", [0.0, 0.0], &[("message", s("fired"))]);
    g.link(tick, "then", delay, "in");
    g.link(delay, "then", l, "in");

    let mut app = app();
    app.world.spawn((Script::new(g),));
    app.step_ticks(25);
    // Armed on tick 0, fires on 10 and re-arms on the same tick (Tick runs after timers),
    // fires again on 20.
    assert_eq!(log(&app), ["10:fired", "20:fired"]);
}

#[test]
fn variables_graph_and_entity() {
    let mut g = Graph::new("t");
    g.set_variable("score", Value::Int(100));
    let tick = g.add_node("event.tick", [0.0, 0.0]);
    let add = g.node("var.add", [0.0, 0.0], &[("amount", Value::Int(5))]);
    let set_e = g.node("var.set_entity", [0.0, 0.0], &[("name", s("copy"))]);
    g.link(tick, "then", add, "in");
    g.link(add, "then", set_e, "in");
    g.link(add, "value", set_e, "value");

    let mut app = app();
    let e = app.world.spawn((Script::new(g),));
    app.step_ticks(4);
    assert_eq!(var(&app, e, "score"), Value::Int(120));
    assert_eq!(app.world.get::<&EntityVars>(e).unwrap().0["copy"], Value::Int(120));
}

#[test]
fn transform_nodes_move_entities() {
    let mut g = Graph::new("mover");
    let tick = g.add_node("event.tick", [0.0, 0.0]);
    let mv = g.node(
        "transform.move_towards",
        [0.0, 0.0],
        &[("target", Value::Vec3([0.0, 3.0, 0.0])), ("step", Value::Float(1.0))],
    );
    g.link(tick, "then", mv, "in");
    let mut app = app();
    let e = app.world.spawn((Transform::IDENTITY, Script::new(g)));
    app.step_ticks(2);
    assert_eq!(
        app.world.get::<&Transform>(e).unwrap().translation,
        Vec3::new(0.0, 2.0, 0.0)
    );
    app.step_ticks(5);
    assert_eq!(
        app.world.get::<&Transform>(e).unwrap().translation,
        Vec3::new(0.0, 3.0, 0.0)
    );
}

#[test]
fn trigger_and_custom_events() {
    // Door: On Trigger Enter → Send "opened"(other) ; Listener: On Event "opened" → log payload name.
    let mut door = Graph::new("door");
    let enter = door.add_node("event.trigger_enter", [0.0, 0.0]);
    let send = door.node("event.send", [0.0, 0.0], &[("name", s("opened"))]);
    door.link(enter, "then", send, "in");
    door.link(enter, "other", send, "payload");

    let mut ui = Graph::new("ui");
    let on = ui.node("event.custom", [0.0, 0.0], &[("name", s("opened"))]);
    let name = ui.add_node("entity.name", [0.0, 0.0]);
    let l = ui.add_node("util.log", [0.0, 0.0]);
    ui.link(on, "then", l, "in");
    ui.link(on, "payload", name, "entity");
    ui.link(name, "name", l, "message");

    let mut app = app();
    let d = app.world.spawn((Name("Door".into()), Script::new(door)));
    app.world.spawn((Script::new(ui),));
    let player = app.world.spawn((Name("Player".into()),));
    app.step_ticks(2);
    app.resources
        .expect_mut::<Events<GraphCollision>>()
        .send(GraphCollision {
            a: player,
            b: d,
            sensor: true,
            started: true,
        });
    app.step_ticks(1); // door sees the trigger, sends
    assert!(log(&app).is_empty());
    app.step_ticks(1); // listener receives next tick
    assert_eq!(log(&app), ["3:Player"]);
    // A solid collision does not fire the trigger node.
    app.resources
        .expect_mut::<Events<GraphCollision>>()
        .send(GraphCollision {
            a: player,
            b: d,
            sensor: false,
            started: true,
        });
    app.step_ticks(3);
    assert_eq!(log(&app).len(), 1);
}

fn spawn_jump_counter(app: &mut App) -> Entity {
    let mut g = Graph::new("counter");
    let on = g.node("event.action", [0.0, 0.0], &[("action", s("jump"))]);
    let add = g.node("var.add", [0.0, 0.0], &[("name", s("jumps"))]);
    g.link(on, "then", add, "in");
    app.world.spawn((Script::new(g),))
}

#[test]
fn actions_fire_once_per_press() {
    let mut app = app();
    let e = spawn_jump_counter(&mut app);
    app.resources.expect_mut::<GraphActions>().press("jump");
    app.resources.expect_mut::<GraphActions>().press("other");
    app.step_ticks(3);
    assert_eq!(var(&app, e, "jumps"), Value::Int(1));
}

#[cfg(feature = "platform")]
#[test]
fn a_bound_action_survives_frames_without_a_fixed_tick() {
    use space3d_input::{ActionMap, Binding, Input, InputPlugin, KeyCode};
    use std::time::Duration;

    let mut app = App::new();
    app.add_plugin(InputPlugin);
    app.add_plugin(GraphPlugin::default());
    app.resources
        .expect_mut::<ActionMap>()
        .bind("jump", Binding::Key(KeyCode::Space));

    let e = spawn_jump_counter(&mut app);

    // The press and release arrive in separate frames before the first script tick.
    app.resources.expect_mut::<Input>().inject_key_down(KeyCode::Space);
    app.update(Duration::ZERO);
    assert!(app.resources.expect::<GraphActions>().is_held("jump"));
    app.resources.expect_mut::<Input>().inject_key_up(KeyCode::Space);
    app.update(Duration::ZERO);
    assert!(!app.resources.expect::<GraphActions>().is_held("jump"));
    app.step_ticks(2);
    assert_eq!(var(&app, e, "jumps"), Value::Int(1));
}

#[test]
fn registered_rust_nodes_and_events() {
    #[derive(Default)]
    struct Score(i64);

    let mut app = App::new();
    let mut reg = NodeRegistry::with_builtins();
    graph_node!(reg, exec "game.add_score", "Add Score", "Game", |ctx, amount: i64| {
        ctx.resources.init::<Score>().0 += amount;
    });
    graph_node!(reg, pure "game.double", "Double", "Game", |_ctx, x: i64| -> i64 { x * 2 });
    reg.register_event("coin", PinType::Int);
    app.insert_resource(reg);
    app.add_plugin(GraphPlugin::default());

    let mut g = Graph::new("t");
    let on = g.add_node("event.coin", [0.0, 0.0]);
    let dbl = g.add_node("game.double", [0.0, 0.0]);
    let add = g.add_node("game.add_score", [0.0, 0.0]);
    let send = g.node("send.coin_echo", [0.0, 0.0], &[]);
    let _ = send; // unknown kind: reported, the rest runs
    g.link(on, "then", add, "in");
    g.link(on, "payload", dbl, "x");
    g.link(dbl, "result", add, "amount");
    let e = app.world.spawn((Script::new(g),));

    app.resources.expect_mut::<GraphEvents>().send("coin", Value::Int(21));
    app.step_ticks(1);
    assert_eq!(app.resources.expect::<Score>().0, 42);
    let st = app.world.get::<&ScriptState>(e).unwrap();
    assert!(st.debug.errors[&send].contains("unknown node kind"));
    assert_eq!(st.debug.pin_values[&(add, "amount".to_string())], Value::Int(42));
}

#[test]
fn step_budget_stops_an_infinite_loop() {
    // On Tick → Add To Variable → back into itself: an endless exec loop.
    let mut g = Graph::new("loop");
    let tick = g.add_node("event.tick", [0.0, 0.0]);
    let add = g.node("var.add", [0.0, 0.0], &[("name", s("n"))]);
    g.link(tick, "then", add, "in");
    g.link(add, "then", add, "in");
    let mut app = App::new();
    app.add_plugin(GraphPlugin { step_budget: Some(500) });
    let e = app.world.spawn((Script::new(g),));
    app.step_ticks(2);
    let st = app.world.get::<&ScriptState>(e).unwrap();
    // 1 step for the event node, then one per Add: 499 adds per tick.
    assert_eq!(st.vars["n"], Value::Int(998));
    assert_eq!(st.debug.steps_last_tick, 500);
    assert!(st.debug.errors[&add].contains("step budget exceeded"));
}

#[test]
fn data_cycles_are_reported_not_overflowed() {
    let mut g = Graph::new("cycle");
    let tick = g.add_node("event.tick", [0.0, 0.0]);
    let a = g.add_node("math.add", [0.0, 0.0]);
    let b = g.add_node("math.add", [0.0, 0.0]);
    let l = g.add_node("util.log", [0.0, 0.0]);
    g.link(a, "result", b, "a");
    g.link(b, "result", a, "a");
    g.link(tick, "then", l, "in");
    g.link(a, "result", l, "message");
    let mut app = app();
    let e = app.world.spawn((Script::new(g),));
    app.step_ticks(1);
    let st = app.world.get::<&ScriptState>(e).unwrap();
    assert!(
        st.debug.errors.values().any(|m| m.contains("data cycle")),
        "{:?}",
        st.debug.errors
    );
    assert!(log(&app).is_empty());
}

#[test]
fn type_mismatch_is_a_compile_error() {
    let reg = NodeRegistry::with_builtins();
    let mut g = Graph::new("bad");
    let find = g.add_node("entity.find", [0.0, 0.0]);
    let br = g.add_node("flow.branch", [0.0, 0.0]);
    let add = g.add_node("math.add", [0.0, 0.0]);
    g.link(find, "entity", add, "a"); // entity → float
    g.link(find, "found", br, "condition"); // fine
    let errs = validate(&g, &reg);
    assert_eq!(errs.len(), 1);
    assert!(errs[&add].contains("takes float, got entity"), "{errs:?}");
}

fn demo_graph() -> Graph {
    let mut g = Graph::new("demo");
    g.set_variable("score", Value::Int(0));
    let tick = g.add_node("event.tick", [0.0, 0.0]);
    let seq = g.add_node("flow.sequence", [0.0, 0.0]);
    let add = g.node("var.add", [0.0, 0.0], &[("amount", Value::Int(3))]);
    let delay = g.node("flow.delay", [0.0, 0.0], &[("ticks", Value::Int(7))]);
    let mv = g.node(
        "transform.move_towards",
        [0.0, 0.0],
        &[("target", Value::Vec3([5.0, 1.0, -2.0])), ("step", Value::Float(0.13))],
    );
    let send = g.node("event.send", [0.0, 0.0], &[("name", s("ping"))]);
    g.link(tick, "then", seq, "in");
    g.link(seq, "then 0", add, "in");
    g.link(seq, "then 1", mv, "in");
    g.link(seq, "then 2", delay, "in");
    g.link(delay, "then", send, "in");
    g.link(add, "value", send, "payload");
    let on = g.node("event.custom", [0.0, 0.0], &[("name", s("ping"))]);
    let l = g.add_node("util.log", [0.0, 0.0]);
    g.link(on, "then", l, "in");
    g.link(on, "payload", l, "message");
    g.comments.push(Comment {
        text: "score".into(),
        pos: [0.0, 0.0],
        size: [100.0, 100.0],
        color: [1, 2, 3],
    });
    g
}

fn run_demo(ticks: u64) -> (Vec<String>, Vec3, Value) {
    let mut app = app();
    let e = app.world.spawn((Transform::IDENTITY, Script::new(demo_graph())));
    app.world.spawn((Transform::IDENTITY, Script::new(demo_graph())));
    app.step_ticks(ticks);
    let pos = app.world.get::<&Transform>(e).unwrap().translation;
    (log(&app), pos, var(&app, e, "score"))
}

#[test]
fn same_ticks_same_result() {
    let a = run_demo(90);
    let b = run_demo(90);
    assert_eq!(a, b);
    assert_eq!(a.2, Value::Int(270));
    assert!(!a.0.is_empty());
    // Running 45 + 45 gives the same as 90.
    let mut app = app();
    let e = app.world.spawn((Transform::IDENTITY, Script::new(demo_graph())));
    app.world.spawn((Transform::IDENTITY, Script::new(demo_graph())));
    app.step_ticks(45);
    app.step_ticks(45);
    assert_eq!(
        (log(&app), app.world.get::<&Transform>(e).unwrap().translation),
        (a.0, a.1)
    );
}

#[test]
fn ron_round_trip_and_scene_save_load() {
    let g = demo_graph();
    let text = g.to_ron().unwrap();
    assert!(text.contains("\"transform.move_towards\""), "{text}");
    assert_eq!(Graph::from_ron(&text).unwrap(), g);

    // Through a scene file: the Script component is registered by the plugin.
    let app = {
        let mut app = app();
        app.world.spawn((Name("Level".into()), Script::new(g.clone())));
        app
    };
    let registry = app.resources.expect::<ComponentRegistry>();
    let scene_ron = save_world(&app.world, registry).unwrap().to_ron().unwrap();
    let mut world = World::new();
    let spawned = Scene::from_ron(&scene_ron)
        .unwrap()
        .spawn_into(&mut world, registry)
        .unwrap();
    assert_eq!(world.get::<&Script>(spawned[0]).unwrap().graph, g);
}

#[test]
fn editing_a_running_graph_keeps_variables() {
    let mut g = Graph::new("t");
    let tick = g.add_node("event.tick", [0.0, 0.0]);
    let add = g.node("var.add", [0.0, 0.0], &[("name", s("n"))]);
    g.link(tick, "then", add, "in");
    let mut app = app();
    let e = app.world.spawn((Script::new(g),));
    app.step_ticks(3);
    // Live edit: add 10 per tick from now on.
    app.world.get::<&mut Script>(e).unwrap().graph.nodes[1]
        .inputs
        .insert("amount".into(), Value::Int(10));
    app.step_ticks(2);
    assert_eq!(var(&app, e, "n"), Value::Int(23));
}

#[test]
fn despawn_self_and_spawn_prefab() {
    use space3d_scene::Prefab;
    let mut g = Graph::new("spawner");
    let start = g.add_node("event.start", [0.0, 0.0]);
    let spawn = g.node(
        "entity.spawn_prefab",
        [0.0, 0.0],
        &[("prefab", s("coin")), ("position", Value::Vec3([1.0, 2.0, 3.0]))],
    );
    let de = g.add_node("entity.despawn", [0.0, 0.0]);
    g.link(start, "then", spawn, "in");
    g.link(spawn, "then", de, "in");

    let mut app = app();
    let prefab = {
        let mut w = World::new();
        let root = w.spawn((Name("Coin".into()), Transform::IDENTITY));
        Prefab::from_world(&w, app.resources.expect::<ComponentRegistry>(), root).unwrap()
    };
    app.resources
        .expect_mut::<GraphPrefabs>()
        .0
        .insert("coin".into(), prefab);
    let me = app.world.spawn((Script::new(g),));
    app.step_ticks(2);
    assert!(!app.world.contains(me));
    let coins: Vec<Vec3> = app
        .world
        .query::<(&Name, &Transform)>()
        .iter()
        .filter(|(n, _)| n.0 == "Coin")
        .map(|(_, t)| t.translation)
        .collect();
    assert_eq!(coins, [Vec3::new(1.0, 2.0, 3.0)]);
}
