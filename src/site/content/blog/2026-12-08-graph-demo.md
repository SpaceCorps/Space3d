---
title: Visual Scripting in Rust: Node Graphs in a Game Engine
description: Space3d's visual scripting runs node graphs on the deterministic fixed tick. See graph_demo: a door, coins and a score, edited live in the editor's Script graph panel.
date: 2026-12-08
slug: visual-scripting-rust-game-engine-node-graphs
tags: [daily, visual-scripting, editor, examples]
image: /img/blog/2026-12-08-graph-demo.webp
image_width: 1600
image_height: 900
alt: The Space3d editor running the graph_demo example: a blue ball beside a wall with a raised orange door, the hierarchy list on the left, Score 30 in the viewport and the Script graph panel with On Start and Set Variable nodes at the bottom
---

Visual scripting in a Rust game engine sounds like a contradiction, but it is mostly a data problem: a graph of typed nodes, a deterministic interpreter and an editor that can show what ran. Space3d's `space3d-graph` crate does that. Event nodes start control flow, exec nodes do things, pure nodes compute values, and graphs are saved as RON, attached to entities with a `Script` component and run on the fixed tick. The picture above is the `graph_demo` example in the engine's own editor, captured headless: a blue ball has walked past four coins and the doorway trigger, the door is raised and the score reads 30.

This post covers what the demo's three graphs do, how the interpreter keeps runs identical, how Rust code becomes a node, and how to reproduce the capture.

## What does graph_demo show?

Three scripts and no game code that knows about doors or coins. A player ball walks a fixed path on the fixed tick; physics sensors report overlaps; the scripts decide what they mean.

- Door trigger (`door_graph`): when the player enters the trigger in front of the door, the door slides up and a `door_opened` event is sent. 90 ticks after the player leaves, it closes again.
- Coins (`coin_graph`): on trigger enter, send `coin` with their value and despawn. Each of the four coins is worth 5.
- Game manager (`score_graph`): adds up `coin` and `door_opened` events and logs the score.

The headless log of the capture run shows the result: `Score: 15` at tick 112, `Score: 20` at tick 135 after the fourth coin, and `Door bonus! Score: 30` at tick 190 when the door opens for 10 points. The scene is built in [`src/examples/graph_demo/src/main.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/graph_demo/src/main.rs), for example the trigger that owns the door script:

```rust
w.spawn((
    Name("Door trigger".into()),
    Transform::from_xyz(3.5, 0.5, 0.0),
    Collider::cuboid(Vec3::new(2.0, 1.0, 1.6)),
    Sensor,
    Script::new(demo::door_graph("Door", 2.2, 90)),
));
```

The physics side is the same [Rapier](https://rapier.rs) integration as in the [physics post](/blog/physics-engine-rust-rapier-playground/); the `physics` feature of `space3d-graph` forwards `CollisionEvent`s to the scripts, with sensors as triggers.

## How is a graph built?

In code, or in the editor, with the same data model. A `Graph` has nodes, links and variables, and a `Node` has a stable id, a registry key such as `"flow.branch"`, a canvas position and literal values for unconnected data inputs. A link goes from an output pin to an input pin, by name. This is the start of the door graph from [`src/crates/space3d-graph/src/demo.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-graph/src/demo.rs):

```rust
let mut g = Graph::new("Door");
g.set_variable("open", Value::Bool(false));
g.set_variable("closed_at", Value::Vec3([0.0; 3]));

// Open on enter.
let enter = g.add_node("event.trigger_enter", [20.0, 260.0]);
let set_open = g.node(
    "var.set",
    [260.0, 260.0],
    &[("name", s("open")), ("value", Value::Bool(true))],
);
let sound = g.node("audio.play", [500.0, 260.0], &[("sound", s("door"))]);
let send = g.node("event.send", [740.0, 260.0], &[("name", s("door_opened"))]);
g.link(enter, "then", set_open, "in");
g.link(set_open, "then", sound, "in");
g.link(sound, "then", send, "in");
```

Typing is checked on the wire: an input accepts the same type, `Any` on either side, or `Int` into `Float`, and `Exec` connects only to `Exec`. Pin types are `Exec`, `Bool`, `Int`, `Float`, `Vec3`, `String`, `Entity` and `Any`. The [visual scripting guide](/docs/visual-scripting/) has the full data model and the RON form, which looks like `Node(id: 2, kind: "var.add", pos: (240.0, 0.0), inputs: {"name": String("n")})`.

## What does the graph editor show?

What ran. The Script graph tab is a dock panel in the editor (Window, Script graph, or `F6`). While the game plays, nodes that ran glow and fade over 20 ticks, wires into them light up, every pin shows the last value seen on it, the details strip lists live variables, and errors appear in red under their node. This is the door script from the engine's `Editor/Graph/Door` story, mid-open, with the two comment boxes the graph defines:

![The Space3d Script graph panel showing the door script: On Trigger Enter, Set Variable, Play Sound and Send Event inside a red comment box, and On Tick, Select and Move Towards inside a blue one, with live pin values](/img/blog/2026-12-08-graph-demo-2.webp)

That picture comes from the golden screenshots the engine's tests compare against, produced by the same `GraphEditor::ui` function the editor uses; it is also a plain function you can draw in any egui `Ui`. The second story, `Editor/Graph/Score with errors`, shows what a broken graph looks like: an unknown node kind and a type mismatch are marked on the node and listed in the strip, and the rest of the graph keeps running.

![The Space3d Script graph panel for the score script: On Event coin and door_opened nodes feeding Add To Variable and Log, with a red unknown node game.missing_node and a Greater node that reports a type mismatch](/img/blog/2026-12-08-graph-demo-3.webp)

The editor around it, with the hierarchy, inspector and docking, is in the [editor guide](/docs/editor/), and the browser build is in the [editor post](/blog/the-space3d-editor-in-your-browser/).

## How does the interpreter stay deterministic?

By having no clock. `run_scripts` runs in `Stage::FixedUpdate` after gameplay and physics (order 1), once per enabled script, in entity order. `Delay` counts ticks, `Fixed Delta` is the fixed step, and maps are `BTreeMap`s. Within one tick a script fires On Start (first tick only), due delays, custom events in send order, actions, collisions and triggers, then On Tick. Control flow is depth first, so `Sequence` finishes `then 0` before `then 1`.

The guide's promise is testable and tested: `tests/interpreter.rs` runs the same graphs twice, and split into 45 plus 45 ticks, and compares. The demo has a test too: `cargo test -p graph_demo` plays the whole demo headless, checks that the door rises above 3.0, that the log contains `Score: 20` and `Door bonus! Score: 30`, and that a second run gives the same log. The [deterministic simulation post](/blog/deterministic-simulation-and-golden-screenshot-tests/) explains the machinery underneath.

Errors never panic. Unknown node kinds, bad links and type mismatches are compile errors of that node, and runtime errors such as division by zero stop only that chain. A script that exceeds `GraphSettings::step_budget` (default 10,000 node runs or pure evaluations in a tick) stops for that tick, so a loop wired back into itself costs one budget and never hangs the frame. Pure chains deeper than 64 report a data cycle.

## How does Rust code become a node?

With `graph_node!`, which turns a closure into a node whose pins are its typed arguments:

```rust
let mut reg = NodeRegistry::with_builtins();
graph_node!(reg, exec "game.add_score", "Add Score", "Game", |ctx, amount: i64| {
    ctx.resources.init::<Score>().0 += amount;
});
graph_node!(reg, pure "game.double", "Double", "Game", |_ctx, x: f64| -> f64 { x * 2.0 });
reg.register_event("coin", space3d_graph::PinType::Int);
```

Input reaches graphs through `GraphActions::press("jump")`, which the next tick consumes so a press is never lost or seen twice at any frame rate, and with the `platform` feature from `ActionMap`. Graphs talk back through `Events<GraphEvent>`, `GraphLog` and `Events<GraphSound>`. Live edits recompile on the next tick and keep variables and pending delays of nodes that still exist.

## What is not there yet?

The guide lists it: loops (For and While nodes), struct and array values, sub-graphs, a debugger with breakpoints, copy and paste and box selection in the editor, graph files as hot-reloaded assets, and a seeded random node. It is a good fit for triggers, doors, pickups and score rules, and not yet a replacement for code in anything loop-heavy.

## Run it, and capture it headless

```text
cargo run -p graph_demo
cargo run -p graph_demo -- --headless --frames 400
SPACE3D_HEADLESS=1600x900 cargo run -p graph_demo --release -- --frames 400 --screenshot graph.png
```

The first command opens the editor with the demo playing, and Space pauses with the pointer outside the graph. The second prints the script log without a window. The third writes the picture at the top.

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine at work. For the idea itself, [visual programming languages on Wikipedia](https://en.wikipedia.org/wiki/Visual_programming_language) gives the history, and the [SpaceCorps blog](https://play.spacecorps.tech/blog/) follows the game built on this engine.

## Questions developers ask

### Are graphs fast enough for gameplay?

They run once per fixed tick per enabled script with a step budget, so cost is bounded. The guide does not give benchmark numbers, so profile your own graphs.

### Can graphs be saved with a scene?

Yes. `Script` is registered in the scene `ComponentRegistry`, so `save_world`, `Scene::spawn_into` and prefabs carry the graphs along. Per-entity variables live in `EntityVars`.

### Do I have to use the editor?

No. The quick start in the guide builds a counter graph in Rust and checks it with `app.step_ticks(5)`; the editor is a convenience for seeing and editing what runs.

## Try it

Space3d is open source. Read [`graph_demo`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/graph_demo/src/main.rs), the [visual scripting guide](/docs/visual-scripting/), the [editor guide](/docs/editor/) and the [testing guide](/docs/testing/), see [egui](https://github.com/emilk/egui) for the UI toolkit the panel is drawn with, and open an issue on [GitHub](https://github.com/SpaceCorps/Space3d) for the node you miss.
