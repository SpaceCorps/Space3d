//! The interpreter: [`Script`] components, compiled graphs, the fixed-tick system and the
//! runtime resources ([`GraphEvents`], [`GraphActions`], [`GraphLog`], ...).

use crate::graph::{Graph, NodeId};
use crate::registry::{EventSource, ExecCtx, Flow, NodeDef, NodeImpl, NodeRegistry, PureCtx};
use crate::value::{PinType, Value};
use serde::{Deserialize, Serialize};
use space3d_core::{Entity, EventReader, Events, Resources, SystemCtx, Time, World};
use space3d_scene::Prefab;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

/// A visual script attached to an entity (saved in scenes as `"Script"`).
///
/// A scene-level script is a `Script` on an entity of its own (e.g. a "Level" entity).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Script {
    /// The graph.
    pub graph: Graph,
    /// Run it (a disabled script keeps its state).
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

impl Script {
    /// Enabled script running `graph`.
    pub fn new(graph: Graph) -> Self {
        Self { graph, enabled: true }
    }
}

/// Per-entity variables, readable and writable from graphs (`Get/Set Entity Var`), saved in
/// scenes as `"EntityVars"`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EntityVars(pub BTreeMap<String, Value>);

/// Settings of the interpreter (resource).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GraphSettings {
    /// Most node evaluations one script may do per tick; past it, the script stops for this
    /// tick and the node it was on shows "step budget exceeded".
    pub step_budget: u32,
    /// Deepest chain of pure nodes one input may pull through (data cycles stop here).
    pub max_pure_depth: u32,
}

impl Default for GraphSettings {
    fn default() -> Self {
        Self {
            step_budget: 10_000,
            max_pure_depth: 64,
        }
    }
}

/// A custom event sent by a graph or by Rust code.
#[derive(Clone, Debug, PartialEq)]
pub struct GraphEvent {
    /// Event name.
    pub name: String,
    /// Payload.
    pub payload: Value,
    /// Receiving entity (`None`: every script).
    pub target: Option<Entity>,
    /// Sending entity (`None`: Rust code).
    pub sender: Option<Entity>,
}

/// Custom-event queue (resource). Events sent during a tick are delivered at the start of the
/// next one, in send order; every event sent by a graph is also sent as
/// `Events<GraphEvent>` for Rust systems.
#[derive(Debug, Default)]
pub struct GraphEvents {
    pending: Vec<GraphEvent>,
    outgoing: Vec<GraphEvent>,
}

impl GraphEvents {
    /// Send `name` to every script (from Rust code).
    pub fn send(&mut self, name: &str, payload: Value) {
        self.send_from(name, payload, None, None);
    }

    /// Send `name` to `target` (or every script) from `sender`.
    pub fn send_from(&mut self, name: &str, payload: Value, target: Option<Entity>, sender: Option<Entity>) {
        let ev = GraphEvent {
            name: name.to_owned(),
            payload,
            target,
            sender,
        };
        if sender.is_some() {
            self.outgoing.push(ev.clone());
        }
        self.pending.push(ev);
    }

    /// Events waiting for the next tick.
    pub fn pending(&self) -> &[GraphEvent] {
        &self.pending
    }
}

/// Named input actions for `On Action` / `Is Action Held` (resource). Feed it from your input
/// code (the `platform` feature does it from `space3d_platform::ActionState`). A press is kept
/// until the next fixed tick consumes it, so none is lost or seen twice whatever the frame rate.
#[derive(Debug, Default)]
pub struct GraphActions {
    pressed: Vec<String>,
    held: BTreeSet<String>,
}

impl GraphActions {
    /// `action` was pressed (fires `On Action` once, next tick).
    pub fn press(&mut self, action: &str) {
        self.pressed.push(action.to_owned());
        self.held.insert(action.to_owned());
    }
    /// `action` was released.
    pub fn release(&mut self, action: &str) {
        self.held.remove(action);
    }
    /// Is `action` held?
    pub fn is_held(&self, action: &str) -> bool {
        self.held.contains(action)
    }
}

/// A contact or trigger overlap involving two entities; send as `Events<GraphCollision>`
/// (the `physics` feature forwards `space3d_physics::CollisionEvent`s).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GraphCollision {
    /// First entity.
    pub a: Entity,
    /// Second entity.
    pub b: Entity,
    /// A sensor (trigger) is involved.
    pub sensor: bool,
    /// Started (enter) or stopped (exit).
    pub started: bool,
}

/// A `Play Sound` request (sent as `Events<GraphSound>`; the `audio` feature plays sounds
/// registered in `GraphSoundBank`).
#[derive(Clone, Debug, PartialEq)]
pub struct GraphSound {
    /// Sound name.
    pub name: String,
    /// Volume factor.
    pub volume: f64,
    /// Entity that played it.
    pub entity: Entity,
}

/// Prefabs `Spawn Prefab` can instantiate, by name (resource).
#[derive(Clone, Debug, Default)]
pub struct GraphPrefabs(pub BTreeMap<String, Prefab>);

/// Recent `Log` output (resource; also written to `tracing` at info level).
#[derive(Clone, Debug, Default)]
pub struct GraphLog {
    /// `(tick, entity, text)`, oldest first; at most [`GraphLog::CAPACITY`].
    pub lines: VecDeque<(u64, Entity, String)>,
}

impl GraphLog {
    /// Lines kept.
    pub const CAPACITY: usize = 256;

    /// Append a line.
    pub fn push(&mut self, tick: u64, entity: Entity, text: String) {
        tracing::info!(target: "space3d_graph", "[tick {tick}] {text}");
        if self.lines.len() == Self::CAPACITY {
            self.lines.pop_front();
        }
        self.lines.push_back((tick, entity, text));
    }

    /// Texts only.
    pub fn texts(&self) -> Vec<&str> {
        self.lines.iter().map(|(_, _, t)| t.as_str()).collect()
    }
}

/// What the editor shows of a running script: when each node last ran, the last value seen
/// on each pin and the errors.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GraphDebug {
    /// Tick each node last ran (exec) or was evaluated (pure).
    pub last_run: BTreeMap<NodeId, u64>,
    /// Last value seen on each data pin (inputs and outputs).
    pub pin_values: BTreeMap<(NodeId, String), Value>,
    /// Current errors (compile errors and runtime errors of the last run of a node).
    pub errors: BTreeMap<NodeId, String>,
    /// Node evaluations in the last tick.
    pub steps_last_tick: u32,
    /// Tick of the last run.
    pub tick: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Timer {
    at: u64,
    node: NodeId,
    out: usize,
}

/// Runtime state of a [`Script`] (component added by the interpreter; not saved).
#[derive(Default)]
pub struct ScriptState {
    compiled: Option<Arc<Compiled>>,
    source: Option<Graph>,
    /// Graph variables.
    pub vars: BTreeMap<String, Value>,
    node_state: BTreeMap<NodeId, Value>,
    outputs: BTreeMap<NodeId, Vec<Value>>,
    timers: Vec<Timer>,
    started: bool,
    /// Live debug info for the editor.
    pub debug: GraphDebug,
}

impl std::fmt::Debug for ScriptState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScriptState")
            .field("vars", &self.vars)
            .field("timers", &self.timers.len())
            .field("started", &self.started)
            .finish()
    }
}

impl ScriptState {
    /// Pending `Delay`s.
    pub fn pending_timers(&self) -> usize {
        self.timers.len()
    }
}

struct CNode {
    id: NodeId,
    def: Arc<NodeDef>,
    literals: Vec<Value>,
    /// Per data input: source (node index, output index).
    data_src: Vec<Option<(usize, usize)>>,
    /// Per exec output: targets (node index, exec input index), in link order.
    exec_next: Vec<Vec<(usize, usize)>>,
}

/// A graph resolved against a [`NodeRegistry`]: pins by index, links as adjacency.
struct Compiled {
    nodes: Vec<CNode>,
    by_id: BTreeMap<NodeId, usize>,
    errors: BTreeMap<NodeId, String>,
}

/// Check a graph against a registry: unknown kinds, unknown pins, type mismatches, a data
/// input with two sources. Returns the problems per node (empty: fine).
pub fn validate(graph: &Graph, registry: &NodeRegistry) -> BTreeMap<NodeId, String> {
    compile(graph, registry).errors
}

fn compile(graph: &Graph, registry: &NodeRegistry) -> Compiled {
    let mut errors = BTreeMap::new();
    let mut nodes = Vec::new();
    let mut by_id = BTreeMap::new();
    for n in &graph.nodes {
        let Some(def) = registry.get(&n.kind) else {
            errors.insert(n.id, format!("unknown node kind `{}`", n.kind));
            continue;
        };
        if by_id.contains_key(&n.id) {
            errors.insert(n.id, "duplicate node id".into());
            continue;
        }
        let literals = def
            .inputs
            .iter()
            .map(|p| {
                n.inputs
                    .get(&p.name)
                    .cloned()
                    .unwrap_or_else(|| p.default.clone())
                    .coerce(p.ty)
            })
            .collect();
        by_id.insert(n.id, nodes.len());
        nodes.push(CNode {
            id: n.id,
            def: def.clone(),
            literals,
            data_src: vec![None; def.inputs.len()],
            exec_next: vec![Vec::new(); def.exec_out.len()],
        });
    }
    for l in &graph.links {
        let (Some(&fi), Some(&ti)) = (by_id.get(&l.from.node), by_id.get(&l.to.node)) else {
            continue; // a link of a node that failed above
        };
        let (from, to) = (&nodes[fi].def, &nodes[ti].def);
        let (Some((fty, false)), Some((tty, true))) = (from.pin(&l.from.pin), to.pin(&l.to.pin)) else {
            errors.insert(
                l.to.node,
                format!("bad link {}.{} → {}", from.title, l.from.pin, l.to.pin),
            );
            continue;
        };
        if !tty.accepts(fty) {
            errors.insert(
                l.to.node,
                format!("`{}` takes {}, got {}", l.to.pin, tty.label(), fty.label()),
            );
            continue;
        }
        if fty == PinType::Exec {
            let o = from.exec_out.iter().position(|p| *p == l.from.pin).expect("checked");
            let i = to.exec_in.iter().position(|p| *p == l.to.pin).expect("checked");
            nodes[fi].exec_next[o].push((ti, i));
        } else {
            let o = from.outputs.iter().position(|p| p.name == l.from.pin).expect("checked");
            let i = to.inputs.iter().position(|p| p.name == l.to.pin).expect("checked");
            if nodes[ti].data_src[i].is_some() {
                errors.insert(l.to.node, format!("`{}` has two sources", l.to.pin));
            }
            nodes[ti].data_src[i] = Some((fi, o));
        }
    }
    Compiled { nodes, by_id, errors }
}

/// One trigger for one script in one tick.
enum Trigger<'a> {
    Start,
    Tick,
    Action(&'a str),
    Collision { other: Entity, sensor: bool, started: bool },
    Custom(&'a GraphEvent),
}

enum EvalError {
    Node(NodeId, String),
    Budget(NodeId),
}

struct Run<'a> {
    c: &'a Compiled,
    world: &'a mut World,
    resources: &'a mut Resources,
    me: Entity,
    tick: u64,
    settings: GraphSettings,
    steps: u32,
    aborted: bool,
    vars: &'a mut BTreeMap<String, Value>,
    node_state: &'a mut BTreeMap<NodeId, Value>,
    outputs: &'a mut BTreeMap<NodeId, Vec<Value>>,
    timers: &'a mut Vec<Timer>,
    debug: &'a mut GraphDebug,
}

impl Run<'_> {
    fn step(&mut self, node: usize) -> Result<(), EvalError> {
        if self.steps >= self.settings.step_budget {
            return Err(EvalError::Budget(self.c.nodes[node].id));
        }
        self.steps += 1;
        Ok(())
    }

    fn eval_inputs(&mut self, n: usize, depth: u32) -> Result<Vec<Value>, EvalError> {
        let c = self.c;
        let node = &c.nodes[n];
        let mut vals = Vec::with_capacity(node.literals.len());
        for (i, src) in node.data_src.iter().enumerate() {
            let ty = node.def.inputs[i].ty;
            let v = match *src {
                None => node.literals[i].clone(),
                Some((s, o)) if c.nodes[s].def.is_pure() => {
                    let outs = self.eval_pure(s, depth + 1)?;
                    outs.into_iter().nth(o).unwrap_or_default()
                }
                Some((s, o)) => self
                    .outputs
                    .get(&c.nodes[s].id)
                    .and_then(|v| v.get(o).cloned())
                    .unwrap_or_else(|| c.nodes[s].def.outputs[o].default.clone()),
            }
            .coerce(ty);
            self.debug
                .pin_values
                .insert((node.id, node.def.inputs[i].name.clone()), v.clone());
            vals.push(v);
        }
        Ok(vals)
    }

    fn eval_pure(&mut self, n: usize, depth: u32) -> Result<Vec<Value>, EvalError> {
        let c = self.c;
        let id = c.nodes[n].id;
        if depth > self.settings.max_pure_depth {
            return Err(EvalError::Node(id, "data cycle (pure nodes nested too deep)".into()));
        }
        self.step(n)?;
        let inputs = self.eval_inputs(n, depth)?;
        let node = &c.nodes[n];
        let NodeImpl::Pure(f) = &node.def.imp else {
            unreachable!("eval_pure on a non-pure node")
        };
        let mut outs: Vec<Value> = node.def.outputs.iter().map(|p| p.default.clone()).collect();
        let mut ctx = PureCtx {
            world: &*self.world,
            resources: &*self.resources,
            me: self.me,
            tick: self.tick,
            vars: &*self.vars,
            inputs: &inputs,
            outputs: &mut outs,
        };
        f(&mut ctx).map_err(|e| EvalError::Node(id, e))?;
        self.debug.last_run.insert(id, self.tick);
        self.debug.errors.remove(&id);
        for (p, v) in node.def.outputs.iter().zip(&outs) {
            self.debug.pin_values.insert((id, p.name.clone()), v.clone());
        }
        Ok(outs)
    }

    fn record(&mut self, e: EvalError) {
        match e {
            EvalError::Node(id, msg) => {
                self.debug.errors.insert(id, msg);
            }
            EvalError::Budget(id) => {
                self.debug.errors.insert(
                    id,
                    format!("step budget exceeded ({} steps in one tick)", self.settings.step_budget),
                );
                self.aborted = true;
                tracing::warn!(target: "space3d_graph", "script step budget exceeded at tick {}", self.tick);
            }
        }
    }

    fn push_targets(&self, stack: &mut Vec<(usize, usize)>, n: usize, out: usize) {
        if let Some(t) = self.c.nodes[n].exec_next.get(out) {
            stack.extend(t.iter().rev().copied());
        }
    }

    /// Run control flow starting at exec output `out` of node `n`.
    fn fire(&mut self, n: usize, out: usize) {
        let c = self.c;
        let mut stack = Vec::new();
        self.push_targets(&mut stack, n, out);
        while let Some((n, exec_in)) = stack.pop() {
            if self.aborted {
                return;
            }
            if let Err(e) = self.step(n) {
                self.record(e);
                return;
            }
            let id = c.nodes[n].id;
            let inputs = match self.eval_inputs(n, 0) {
                Ok(v) => v,
                Err(e) => {
                    self.record(e);
                    continue;
                }
            };
            let node = &c.nodes[n];
            let NodeImpl::Exec(f) = &node.def.imp else {
                continue; // an exec link into an event node: ignored
            };
            let mut outs = self
                .outputs
                .remove(&id)
                .unwrap_or_else(|| node.def.outputs.iter().map(|p| p.default.clone()).collect());
            let mut state = self.node_state.remove(&id).unwrap_or_default();
            let flow = {
                let mut ctx = ExecCtx {
                    world: &mut *self.world,
                    resources: &mut *self.resources,
                    me: self.me,
                    tick: self.tick,
                    vars: &mut *self.vars,
                    state: &mut state,
                    exec_in,
                    inputs: &inputs,
                    outputs: &mut outs,
                };
                f(&mut ctx)
            };
            self.debug.last_run.insert(id, self.tick);
            for (p, v) in node.def.outputs.iter().zip(&outs) {
                self.debug.pin_values.insert((id, p.name.clone()), v.clone());
            }
            self.outputs.insert(id, outs);
            if state != Value::None {
                self.node_state.insert(id, state);
            }
            match flow {
                Err(msg) => {
                    self.debug.errors.insert(id, msg);
                }
                Ok(flow) => {
                    self.debug.errors.remove(&id);
                    match flow {
                        Flow::Stop => {}
                        Flow::Then(o) => self.push_targets(&mut stack, n, o),
                        Flow::All => {
                            for o in (0..node.exec_next.len()).rev() {
                                self.push_targets(&mut stack, n, o);
                            }
                        }
                        Flow::Wait { ticks, out } => self.timers.push(Timer {
                            at: self.tick + ticks.max(1),
                            node: id,
                            out,
                        }),
                    }
                }
            }
        }
    }

    /// Start every event node matching `trigger`.
    fn trigger(&mut self, trigger: &Trigger) {
        let c = self.c;
        for n in 0..c.nodes.len() {
            if self.aborted {
                return;
            }
            let node = &c.nodes[n];
            let NodeImpl::Event(src) = &node.def.imp else {
                continue;
            };
            let lit = |name: &str| {
                node.def
                    .inputs
                    .iter()
                    .position(|p| p.name == name)
                    .map(|i| node.literals[i].as_string())
                    .unwrap_or_default()
            };
            let outs: Option<Vec<Value>> = match (src, trigger) {
                (EventSource::Start, Trigger::Start) => Some(vec![]),
                (EventSource::Tick, Trigger::Tick) => Some(vec![Value::Int(self.tick as i64)]),
                (EventSource::Action, Trigger::Action(a)) if lit("action") == *a => Some(vec![]),
                (
                    EventSource::Collision { sensor, started },
                    Trigger::Collision {
                        other,
                        sensor: s,
                        started: st,
                    },
                ) if sensor == s && started == st => Some(vec![Value::entity(*other)]),
                (EventSource::Custom, Trigger::Custom(ev)) if lit("name") == ev.name => Some(vec![
                    ev.payload.clone(),
                    ev.sender.map_or(Value::None, Value::entity),
                ]),
                (EventSource::Named(name), Trigger::Custom(ev)) if *name == ev.name => Some(vec![
                    ev.payload.clone(),
                    ev.sender.map_or(Value::None, Value::entity),
                ]),
                _ => None,
            };
            let Some(mut outs) = outs else { continue };
            outs.resize(node.def.outputs.len(), Value::None);
            if let Err(e) = self.step(n) {
                self.record(e);
                return;
            }
            let id = node.id;
            self.debug.last_run.insert(id, self.tick);
            for (p, v) in node.def.outputs.iter().zip(&outs) {
                self.debug.pin_values.insert((id, p.name.clone()), v.clone());
            }
            self.outputs.insert(id, outs);
            self.fire(n, 0);
        }
    }
}

/// Per-tick inputs shared by all scripts.
struct TickInputs {
    actions: Vec<String>,
    collisions: Vec<GraphCollision>,
    events: Vec<GraphEvent>,
}

fn run_script(
    me: Entity,
    st: &mut ScriptState,
    world: &mut World,
    resources: &mut Resources,
    tick: u64,
    settings: GraphSettings,
    inputs: &TickInputs,
) {
    let Some(c) = st.compiled.clone() else { return };
    let ScriptState {
        vars,
        node_state,
        outputs,
        timers,
        started,
        debug,
        ..
    } = st;
    debug.errors.retain(|id, _| c.errors.contains_key(id) || c.by_id.contains_key(id));
    for (id, e) in &c.errors {
        debug.errors.insert(*id, e.clone());
    }
    let mut run = Run {
        c: &c,
        world,
        resources,
        me,
        tick,
        settings,
        steps: 0,
        aborted: false,
        vars,
        node_state,
        outputs,
        timers,
        debug,
    };
    // Order within a tick: Start, due Delays, custom events, actions, collisions, Tick.
    if !*started {
        *started = true;
        run.trigger(&Trigger::Start);
    }
    let due: Vec<Timer> = {
        let (due, keep): (Vec<_>, Vec<_>) = run.timers.drain(..).partition(|t| t.at <= tick);
        *run.timers = keep;
        due
    };
    for t in due {
        if let Some(&n) = c.by_id.get(&t.node) {
            run.node_state.remove(&t.node); // Delay: no longer pending
            run.fire(n, t.out);
        }
    }
    for ev in &inputs.events {
        if ev.target.is_none_or(|t| t == me) {
            run.trigger(&Trigger::Custom(ev));
        }
    }
    for a in &inputs.actions {
        run.trigger(&Trigger::Action(a));
    }
    for col in &inputs.collisions {
        let other = if col.a == me {
            col.b
        } else if col.b == me {
            col.a
        } else {
            continue;
        };
        run.trigger(&Trigger::Collision {
            other,
            sensor: col.sensor,
            started: col.started,
        });
    }
    run.trigger(&Trigger::Tick);
    run.debug.steps_last_tick = run.steps;
    run.debug.tick = tick;
}

/// Reader state of the interpreter (resource).
#[derive(Default)]
pub(crate) struct GraphRuntime {
    collisions: EventReader,
}

/// `Stage::FixedUpdate`: run every enabled [`Script`] once, in entity order.
pub fn run_scripts(sys: &mut SystemCtx) {
    let tick = sys.resources.get::<Time>().map_or(0, |t| t.tick);
    let settings = *sys.resources.init::<GraphSettings>();
    let collisions: Vec<GraphCollision> = {
        let mut reader = sys.resources.init::<GraphRuntime>().collisions;
        let out = match sys.resources.get::<Events<GraphCollision>>() {
            Some(ev) => reader.read(ev).copied().collect(),
            None => Vec::new(),
        };
        sys.resources.init::<GraphRuntime>().collisions = reader;
        out
    };
    let (actions, events) = {
        let a = std::mem::take(&mut sys.resources.init::<GraphActions>().pressed);
        let e = std::mem::take(&mut sys.resources.init::<GraphEvents>().pending);
        (a, e)
    };
    let inputs = TickInputs {
        actions,
        collisions,
        events,
    };

    let mut scripts: Vec<Entity> = sys
        .world
        .query::<(Entity, &Script)>()
        .iter()
        .filter(|(_, s)| s.enabled)
        .map(|(e, _)| e)
        .collect();
    scripts.sort_by_key(|e| e.to_bits());

    for e in scripts {
        // Compile when new or edited.
        let needs = {
            let script = sys.world.get::<&Script>(e).expect("queried");
            match sys.world.get::<&ScriptState>(e) {
                Ok(st) => st.source.as_ref() != Some(&script.graph),
                Err(_) => true,
            }
        };
        if needs {
            let graph = sys.world.get::<&Script>(e).expect("queried").graph.clone();
            let compiled = {
                let registry = sys.resources.init::<NodeRegistry>();
                compile(&graph, registry)
            };
            if sys.world.get::<&ScriptState>(e).is_err() {
                let _ = sys.world.insert_one(e, ScriptState::default());
            }
            let mut st = sys.world.get::<&mut ScriptState>(e).expect("inserted");
            for v in &graph.variables {
                st.vars.entry(v.name.clone()).or_insert_with(|| v.value.clone());
            }
            let alive = |id: &NodeId| compiled.by_id.contains_key(id);
            st.node_state.retain(|id, _| alive(id));
            st.outputs.retain(|id, _| alive(id));
            st.timers.retain(|t| alive(&t.node));
            st.debug.errors.clear();
            st.compiled = Some(Arc::new(compiled));
            st.source = Some(graph);
        }
        let mut st = std::mem::take(&mut *sys.world.get::<&mut ScriptState>(e).expect("inserted"));
        run_script(e, &mut st, sys.world, sys.resources, tick, settings, &inputs);
        if let Ok(mut slot) = sys.world.get::<&mut ScriptState>(e) {
            *slot = st; // (a script that despawned its entity just drops its state)
        }
    }

    let outgoing = std::mem::take(&mut sys.resources.init::<GraphEvents>().outgoing);
    if !outgoing.is_empty() {
        let ev = sys.resources.init::<Events<GraphEvent>>();
        for e in outgoing {
            ev.send(e);
        }
    }
}
