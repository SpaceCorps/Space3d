# Visual scripting

Space3d scripts game logic with node graphs: event nodes start control flow, exec nodes do
things, pure nodes compute values. Graphs are saved as RON, attached to entities with the
`Script` component, run deterministically on the fixed tick, and edited in the editor's graph
panel while the game runs.

* Crate: `space3d-graph` (`GraphPlugin`), wasm-clean.
* Editor panel: `space3d_editor::GraphEditor` (a dock tab: Window → Script graph, **F6**).
* Example: `cargo run -p graph_demo` (a door that opens on a trigger, coins and a score counter).

## Quick start

```rust
use space3d_core::prelude::*;
use space3d_graph::*;

let mut g = Graph::new("counter");
g.set_variable("n", Value::Int(0));
let tick = g.add_node("event.tick", [0.0, 0.0]);
let add = g.node("var.add", [240.0, 0.0], &[("name", Value::String("n".into()))]);
g.link(tick, "then", add, "in");

let mut app = App::new();
app.add_plugin(GraphPlugin::default());
let e = app.world.spawn((Script::new(g),));
app.step_ticks(5);
assert_eq!(app.world.get::<&ScriptState>(e).unwrap().vars["n"], Value::Int(5));
```

## Data model

| type | what |
|---|---|
| `Graph` | `name`, `nodes`, `links`, `variables` (name + start value), `comments` (editor boxes) |
| `Node` | `id` (stable `NodeId`), `kind` (registry key, e.g. `"flow.branch"`), canvas `pos`, `inputs`: literal values of unconnected data inputs |
| `Link` | `from` output pin → `to` input pin (`PinRef { node, pin }`, pins by name) |
| `PinType` | `Exec` (control flow) or a data type: `Bool`, `Int`, `Float`, `Vec3`, `String`, `Entity`, `Any` |
| `Value` | `None`, `Bool`, `Int(i64)`, `Float(f64)`, `Vec3([f32; 3])`, `String`, `SelfEntity`, `Entity(bits)` |

Typing: a wire is allowed when the input type `accepts` the output type — the same type, `Any`
on either side, or `Int` into `Float`. `Exec` only connects to `Exec`. A data input has at most
one source; an exec output drives one chain (the editor replaces the old wire), an exec input
takes any number.

A graph in RON (`Graph::to_ron`, `Graph::from_ron`):

```ron
Graph(
    name: "counter",
    nodes: [
        Node(id: 1, kind: "event.tick", pos: (0.0, 0.0)),
        Node(id: 2, kind: "var.add", pos: (240.0, 0.0), inputs: {"name": String("n")}),
    ],
    links: [
        Link(from: PinRef(node: 1, pin: "then"), to: PinRef(node: 2, pin: "in")),
    ],
    variables: [VarDecl(name: "n", value: Int(0))],
)
```

### Entities and scenes

`Script { graph, enabled }` is a component, registered in the scene `ComponentRegistry` as
`"Script"` by `GraphPlugin`, so `save_world` / `Scene::spawn_into` and prefabs carry the graphs
along. A **scene-level script** is a `Script` on an entity of its own (the demo's "Game
manager"). `EntityVars` (`"EntityVars"`) holds per-entity variables that graphs read and write.

The interpreter adds a `ScriptState` component next to each `Script`: graph variables, node
state (pending delays), cached outputs and the live `GraphDebug` the editor shows. It is not
saved.

## Execution

`run_scripts` runs in `Stage::FixedUpdate` at `GraphPlugin::TICK_ORDER` (1: after gameplay and
physics systems at order 0). Every enabled script runs once per tick, in entity order.

Within one tick a script fires, in this order: **On Start** (first tick only), due **Delay**s,
custom events (in send order), actions, collisions/triggers, **On Tick**. Each trigger starts
every matching event node (in node order). Control flow is depth-first: a node finishes its
chain before the next queued branch, so `Sequence` runs `then 0` to its end before `then 1`.
Pure nodes are evaluated when an input reads them (each read re-evaluates); outputs of exec and
event nodes keep their last values.

Deterministic by construction: no wall clock (`Delay` counts ticks, `Fixed Delta` is the fixed
step), `BTreeMap`s everywhere, scripts in entity order. The same ticks give the same result —
`tests/interpreter.rs` runs the same graphs twice, and split into 45 + 45 ticks, and compares.

**Step budget.** Every node run or pure evaluation is one step. A script that uses up
`GraphSettings::step_budget` (default 10 000; `GraphPlugin { step_budget: Some(n) }`) in one tick
stops for that tick and the node it was on shows `step budget exceeded`, so an exec loop wired
back into itself costs at most one budget per tick and never hangs the frame. Pure chains deeper
than `max_pure_depth` (64) report a data cycle instead of overflowing the stack.

**Errors** never panic: unknown node kinds, bad links and type mismatches are compile errors of
the node (the rest of the graph runs); runtime errors (no Transform, division by zero, missing
prefab) are recorded on the node and stop that chain. `validate(&graph, &registry)` returns
the compile errors.

**Live edits.** Changing `Script::graph` (the editor does) recompiles the script on the next
tick; variables, pending delays and cached outputs of nodes that still exist are kept, and On
Start does not fire again.

## Node library

| category | kinds |
|---|---|
| Events | `event.start` On Start · `event.tick` On Tick (`tick`) · `event.action` On Action (`action`) · `event.trigger_enter` / `event.trigger_exit` On Trigger Enter / Exit (`other`) · `event.collision_enter` / `event.collision_exit` · `event.custom` On Event (`name` → `payload`, `sender`) · `event.send` Send Event (`name`, `payload`, `target`: broadcast when unconnected) |
| Flow | `flow.branch` Branch · `flow.sequence` Sequence (3 outputs) · `flow.delay` Delay (`ticks`; ignored while waiting) · `flow.do_once` Do Once (`reset`) |
| Math | Add, Subtract, Multiply, Divide, Min, Max, Lerp (float) · Add Int, Subtract Int · Vec3 Add / Subtract / Scale, Make Vec3, Break Vec3, Distance |
| Logic | Greater, Less, Greater or Equal, Equal (any; numbers by value), And, Or, Not, Select |
| Variables | Get / Set Variable, Add To Variable (graph) · Get / Set Entity Var (`EntityVars`) |
| Transform | Get Transform (position, Euler degrees, scale) · Set Position / Rotation / Scale · Translate · Move Towards (`arrived`) |
| Entity | Self · Find By Name · Get Name · Spawn Prefab (from `GraphPrefabs`) · Despawn |
| Input | Is Action Held |
| Audio | Play Sound (sends `Events<GraphSound>`) |
| Utility / Time | Log (`GraphLog` + `tracing`) · Concat · Tick Count · Fixed Delta |

An unconnected `Entity` input means the script's own entity (`SelfEntity`).

### Talking to the game

| from → to | how |
|---|---|
| input → graphs | `GraphActions::press("jump")` / `release`; consumed by the next tick, so a press is never lost or seen twice whatever the frame rate. With the `platform` feature, register `InputPlugin` before `GraphPlugin` to feed actions from `space3d_input::ActionMap` and `ActionState`. Windowed games can use the same types through `space3d_platform`. |
| physics → graphs | `Events<GraphCollision>`; feature `physics` forwards `space3d_physics::CollisionEvent`s (sensors are triggers). |
| Rust → graphs | `GraphEvents::send(name, payload)` (delivered next tick) |
| graphs → Rust | `Events<GraphEvent>` (every event a graph sent), `GraphLog`, `Events<GraphSound>`, `ScriptState::vars`, `EntityVars` |
| sounds | feature `audio`: `GraphSoundBank { sounds }` plays `GraphSound`s through `space3d_audio::Audio` |
| prefabs | `GraphPrefabs` (name → `space3d_scene::Prefab`) for Spawn Prefab |

## Exposing game code as nodes

`graph_node!` turns a closure into a node; the pins are its typed arguments, a return value
becomes the `result` output:

```rust
use space3d_graph::{NodeRegistry, graph_node};

#[derive(Default)]
struct Score(i64);

let mut reg = NodeRegistry::with_builtins();
graph_node!(reg, exec "game.add_score", "Add Score", "Game", |ctx, amount: i64| {
    ctx.resources.init::<Score>().0 += amount;
});
graph_node!(reg, pure "game.double", "Double", "Game", |_ctx, x: f64| -> f64 { x * 2.0 });
reg.register_event("coin", space3d_graph::PinType::Int); // On coin / Send coin nodes
// Insert before (or instead of) GraphPlugin's default registry:
// app.insert_resource(reg); app.add_plugin(GraphPlugin::default());
```

Argument types: `bool`, `i64`, `i32`, `f64`, `f32`, `Vec3`, `String`, `Option<Entity>`, `Value`
(`GraphType`). An exec closure gets `&mut ExecCtx` (world, resources, its entity `me`, the
graph variables, its own persistent `state`), a pure one `&mut PureCtx` (read-only). For full
control (several outputs, several exec outputs, `Flow::Wait`), build a `NodeDef` with
`NodeDef::exec` / `pure` / `event` and `register` it.

## Graph editor

`EditorPlugin` adds `GraphEditorPlugin`: a tab in the editor's bottom dock (**Window → Script
graph** or **F6**; drag the tab to another dock area or out to float it). It edits the script of
the selected entity (or pick one in its entity list). While the pointer is over the canvas, its
keys (Delete, Space, Ctrl+Z) go to the graph, not to the editor.

| action | how |
|---|---|
| pan / zoom | drag the background (or middle mouse) / scroll wheel |
| add a node | right-click or Space on the canvas, or **Add node**; type to search (title, category or key), Enter takes the first |
| wire | drag from a pin to a pin; incompatible pins dim, a mismatch is refused with a message; drop on empty canvas to add a node that fits, already connected |
| disconnect | right-click (or Alt+click) a pin |
| select / move | click / Shift+click nodes, drag to move (all selected) |
| delete | Delete / Backspace |
| undo / redo | Ctrl+Z / Ctrl+Shift+Z or Ctrl+Y (while the pointer is over the canvas), toolbar buttons |
| comments | **Comment** boxes the selected nodes; dragging its header moves the nodes inside; resize from the corner; edit the text in the details strip |
| literals | the details strip edits the selected node's unconnected inputs |

While the game runs (editor **Play**), nodes that ran glow (fading over 20 ticks), wires into
them light up, every pin shows the last value seen on it (cyan; literals are grey), the details
strip lists the live variables, and errors are shown in red under their node (and listed in the
strip; click one to select its node).

The panel is also a plain function: `GraphEditor::ui(ui, world, resources, selected)` draws it
in any egui `Ui` (the stories do).

## Storybook and tests

* Stories `Editor/Graph/Door` (the running door script, mid-open) and
  `Editor/Graph/Score with errors` (live variables, the details strip, a type-mismatch wire and
  an unknown node): `space3d_editor::graph_stories()`, golden screenshots in
  `src/crates/space3d-editor/tests/__screenshots__/Editor/Graph/` (re-bless with
  `SPACE3D_UPDATE_SNAPSHOTS=1 cargo test -p space3d-editor --test graph_editor`).
* `src/crates/space3d-graph/tests/interpreter.rs`: semantics (Start/Tick, Branch, Sequence order,
  Delay, variables, transforms, triggers, custom events, actions, Rust nodes), determinism with
  `App::step_ticks`, RON and scene round trips, the step budget and data cycles.
* `src/examples/graph_demo`: `cargo test -p graph_demo` plays the whole demo headless.

## Not yet

Loops (For / While nodes), struct/array values, sub-graphs (functions/macros), a debugger with
breakpoints and stepping, copy/paste and box selection in the editor, graph files as assets
(hot reload), and a seeded random node.
