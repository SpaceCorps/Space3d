#![warn(missing_docs)]
//! Space3d visual scripting: node graphs with typed pins, saved as RON, run by a
//! deterministic interpreter in `Stage::FixedUpdate`.
//!
//! * Data model: a [`Graph`] holds [`Node`]s (a registered kind, a canvas position and the
//!   literal values of unconnected inputs), [`Link`]s from output pins to input pins,
//!   variables and comment boxes. Pins are typed ([`PinType`]): `Exec` pins carry control
//!   flow, the others carry [`Value`]s. [`Graph::to_ron`] / [`Graph::from_ron`].
//! * Attach a graph to an entity with the [`Script`] component (registered in the scene
//!   `ComponentRegistry` as `"Script"`, so scenes save and load it). A scene-level script is
//!   a `Script` on an entity of its own.
//! * Interpreter ([`run_scripts`]): every enabled script runs once per fixed tick, in entity
//!   order. Event nodes start control flow; exec nodes run in depth-first order (a `Sequence`
//!   runs each output chain to its end before the next); pure nodes are evaluated when an
//!   input reads them. No wall clock: `Delay` counts ticks, so the same ticks give the same
//!   results. A per-tick [step budget](GraphSettings::step_budget) stops a runaway loop
//!   (the node shows the error), so a script cannot hang a frame.
//! * Node library ([`NodeRegistry::with_builtins`]): On Start / Tick / Action / Trigger /
//!   Collision / Event, Branch, Sequence, Delay, Do Once, math, comparisons, graph and entity
//!   variables, get/set Transform, Move Towards, Find By Name, Spawn Prefab, Despawn, Play
//!   Sound, Log, Send Event.
//! * Game code adds nodes with [`graph_node!`] (a Rust closure becomes a node; pins are its
//!   arguments) or [`NodeDef`] directly, and custom events with
//!   [`NodeRegistry::register_event`].
//! * Bridges (cargo features): `physics` forwards `space3d_physics::CollisionEvent`s to
//!   [`GraphCollision`]; `platform` feeds [`GraphActions`] from `space3d_platform::ActionState`;
//!   `audio` plays [`GraphSound`]s from a [`GraphSoundBank`](audio::GraphSoundBank).
//!
//! ```
//! use space3d_core::prelude::*;
//! use space3d_graph::*;
//!
//! let mut g = Graph::new("counter");
//! let tick = g.add_node("event.tick", [0.0, 0.0]);
//! let add = g.node("var.add", [200.0, 0.0], &[("name", Value::String("n".into()))]);
//! g.link(tick, "then", add, "in");
//!
//! let mut app = App::new();
//! app.add_plugin(GraphPlugin::default());
//! let e = app.world.spawn((Script::new(g),));
//! app.step_ticks(5);
//! assert_eq!(app.world.get::<&ScriptState>(e).unwrap().vars["n"], Value::Int(5));
//! ```

pub mod demo;
mod graph;
mod nodes;
mod registry;
mod runtime;
mod value;

#[cfg(feature = "audio")]
pub mod audio;

pub use graph::{Comment, Graph, Link, Node, NodeId, PinRef, VarDecl};
pub use registry::{EventSource, ExecCtx, ExecFn, Flow, NodeDef, NodeImpl, NodeRegistry, PinDef, PureCtx, PureFn};
pub use runtime::{
    EntityVars, GraphActions, GraphCollision, GraphDebug, GraphEvent, GraphEvents, GraphLog, GraphPrefabs,
    GraphSettings, GraphSound, Script, ScriptState, run_scripts, validate,
};
pub use value::{GraphType, PinType, Value};

use space3d_core::{App, Plugin, Stage};
use space3d_scene::ComponentRegistry;

/// Adds the interpreter: [`NodeRegistry`] (built-ins, unless one exists), the runtime
/// resources and events, the `FixedUpdate` system, and the `Script` / `EntityVars` scene
/// registrations. Enabled bridges are added too.
#[derive(Clone, Copy, Debug, Default)]
pub struct GraphPlugin {
    /// Step budget per script per tick (`None`: [`GraphSettings::default`]).
    pub step_budget: Option<u32>,
}

impl GraphPlugin {
    /// Order of the interpreter within `FixedUpdate`: after the gameplay and physics systems
    /// at order 0, so collisions of a tick reach scripts in the same tick.
    pub const TICK_ORDER: i32 = 1;
}

impl Plugin for GraphPlugin {
    fn build(&self, app: &mut App) {
        if !app.resources.contains::<NodeRegistry>() {
            app.insert_resource(NodeRegistry::with_builtins());
        }
        let mut settings = GraphSettings::default();
        if let Some(b) = self.step_budget {
            settings.step_budget = b;
        }
        app.insert_resource(settings);
        app.init_resource::<GraphEvents>();
        app.init_resource::<GraphActions>();
        app.init_resource::<GraphLog>();
        app.init_resource::<GraphPrefabs>();
        app.add_event::<GraphEvent>();
        app.add_event::<GraphCollision>();
        app.add_event::<GraphSound>();
        let registry = app.resources.init::<ComponentRegistry>();
        registry.register::<Script>("Script");
        registry.register::<EntityVars>("EntityVars");
        app.add_system_ordered(Stage::FixedUpdate, Self::TICK_ORDER, "graph::run_scripts", run_scripts);

        #[cfg(feature = "physics")]
        app.add_system_ordered(
            Stage::FixedUpdate,
            Self::TICK_ORDER - 1,
            "graph::physics_bridge",
            bridges::physics_bridge,
        );
        #[cfg(feature = "platform")]
        app.add_system_named(Stage::PreUpdate, "graph::action_bridge", bridges::action_bridge);
        #[cfg(feature = "audio")]
        {
            app.init_resource::<audio::GraphSoundBank>();
            app.add_system_named(Stage::Update, "graph::play_sounds", audio::play_sounds);
        }
    }
}

#[cfg(any(feature = "physics", feature = "platform"))]
mod bridges {
    use space3d_core::SystemCtx;

    #[cfg(feature = "physics")]
    #[derive(Default)]
    struct PhysicsReader(space3d_core::EventReader);

    /// `FixedUpdate`, just before the interpreter: physics collisions → `GraphCollision`.
    #[cfg(feature = "physics")]
    pub fn physics_bridge(sys: &mut SystemCtx) {
        use space3d_physics::CollisionEvent;
        let mut reader = sys.resources.init::<PhysicsReader>().0;
        let cols: Vec<crate::GraphCollision> = match sys.resources.get::<space3d_core::Events<CollisionEvent>>() {
            Some(ev) => reader
                .read(ev)
                .map(|c| match *c {
                    CollisionEvent::Started { a, b, sensor } => crate::GraphCollision {
                        a,
                        b,
                        sensor,
                        started: true,
                    },
                    CollisionEvent::Stopped { a, b, sensor, .. } => crate::GraphCollision {
                        a,
                        b,
                        sensor,
                        started: false,
                    },
                })
                .collect(),
            None => Vec::new(),
        };
        sys.resources.init::<PhysicsReader>().0 = reader;
        let out = sys.resources.init::<space3d_core::Events<crate::GraphCollision>>();
        for c in cols {
            out.send(c);
        }
    }

    /// `PreUpdate`: `space3d_platform::ActionState` → `GraphActions` (presses are kept until the
    /// next fixed tick).
    #[cfg(feature = "platform")]
    pub fn action_bridge(sys: &mut SystemCtx) {
        let (Some(map), Some(state)) = (
            sys.resources.get::<space3d_platform::ActionMap>(),
            sys.resources.get::<space3d_platform::ActionState>(),
        ) else {
            return;
        };
        let mut names: Vec<String> = map.actions().map(str::to_owned).collect();
        names.sort();
        let changes: Vec<(String, bool, bool)> = names
            .into_iter()
            .map(|a| (state.just_pressed(&a), state.just_released(&a), a))
            .filter(|(p, r, _)| *p || *r)
            .map(|(p, r, a)| (a, p, r))
            .collect();
        let actions = sys.resources.init::<crate::GraphActions>();
        for (a, pressed, released) in changes {
            if pressed {
                actions.press(&a);
            }
            if released {
                actions.release(&a);
            }
        }
    }
}
