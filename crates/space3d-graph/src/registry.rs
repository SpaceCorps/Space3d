//! Node definitions ([`NodeDef`]), the [`NodeRegistry`] and the contexts node code runs with.

use crate::value::{PinType, Value};
use space3d_core::{Entity, Resources, World};
use std::collections::BTreeMap;
use std::sync::Arc;

/// A data pin of a node definition.
#[derive(Clone, Debug, PartialEq)]
pub struct PinDef {
    /// Name, unique within the node (links refer to it).
    pub name: String,
    /// Type.
    pub ty: PinType,
    /// Value of an unconnected input without a literal.
    pub default: Value,
}

/// What a node does when control reaches it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    /// Stop this chain.
    Stop,
    /// Continue from exec output `n`.
    Then(usize),
    /// Continue from every exec output in order (each chain runs to its end before the next).
    All,
    /// Continue from exec output `out` after `ticks` fixed ticks (at least 1).
    Wait {
        /// Ticks to wait.
        ticks: u64,
        /// Exec output to continue from.
        out: usize,
    },
}

/// Which runtime trigger starts an event node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventSource {
    /// The first tick the script runs.
    Start,
    /// Every fixed tick.
    Tick,
    /// A [`crate::GraphActions`] action named by the node's `action` input was pressed.
    Action,
    /// A collision/trigger of the script's entity ([`crate::GraphCollision`]).
    Collision {
        /// Trigger (sensor) overlaps instead of solid contacts.
        sensor: bool,
        /// Started (enter) instead of stopped (exit).
        started: bool,
    },
    /// A custom event whose name is the node's `name` input.
    Custom,
    /// A custom event with a fixed name (registered with [`NodeRegistry::register_event`]).
    Named(String),
}

/// Code of a pure node (no exec pins): computes outputs from inputs, read-only world access.
pub type PureFn = Arc<dyn Fn(&mut PureCtx) -> Result<(), String> + Send + Sync>;
/// Code of an exec node: may change the world; returns where control goes next.
pub type ExecFn = Arc<dyn Fn(&mut ExecCtx) -> Result<Flow, String> + Send + Sync>;

/// Behavior of a node kind.
#[derive(Clone)]
pub enum NodeImpl {
    /// Started by the runtime; its outputs are set by the trigger.
    Event(EventSource),
    /// Evaluated when one of its outputs is read.
    Pure(PureFn),
    /// Run when control reaches one of its exec inputs.
    Exec(ExecFn),
}

impl std::fmt::Debug for NodeImpl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NodeImpl::Event(s) => write!(f, "Event({s:?})"),
            NodeImpl::Pure(_) => f.write_str("Pure"),
            NodeImpl::Exec(_) => f.write_str("Exec"),
        }
    }
}

/// A node kind: pins, docs and behavior. Build with [`NodeDef::exec`], [`NodeDef::pure`] or
/// [`NodeDef::event`], then [`NodeRegistry::register`].
#[derive(Clone, Debug)]
pub struct NodeDef {
    /// Registry key, e.g. `"flow.branch"` (saved in graphs).
    pub kind: String,
    /// Title shown on the node.
    pub title: String,
    /// Category in the add-node menu ("Flow", "Math", ...).
    pub category: String,
    /// One-line help.
    pub doc: String,
    /// Exec inputs.
    pub exec_in: Vec<String>,
    /// Exec outputs.
    pub exec_out: Vec<String>,
    /// Data inputs.
    pub inputs: Vec<PinDef>,
    /// Data outputs.
    pub outputs: Vec<PinDef>,
    /// Behavior.
    pub imp: NodeImpl,
}

impl NodeDef {
    fn base(kind: &str, title: &str, category: &str, imp: NodeImpl) -> Self {
        Self {
            kind: kind.to_owned(),
            title: title.to_owned(),
            category: category.to_owned(),
            doc: String::new(),
            exec_in: Vec::new(),
            exec_out: Vec::new(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            imp,
        }
    }

    /// Exec node with one exec input `in` and one exec output `then` (change with
    /// [`Self::exec_outs`]).
    pub fn exec(
        kind: &str,
        title: &str,
        category: &str,
        run: impl Fn(&mut ExecCtx) -> Result<Flow, String> + Send + Sync + 'static,
    ) -> Self {
        let mut d = Self::base(kind, title, category, NodeImpl::Exec(Arc::new(run)));
        d.exec_in = vec!["in".into()];
        d.exec_out = vec!["then".into()];
        d
    }

    /// Pure node (no exec pins).
    pub fn pure(
        kind: &str,
        title: &str,
        category: &str,
        eval: impl Fn(&mut PureCtx) -> Result<(), String> + Send + Sync + 'static,
    ) -> Self {
        Self::base(kind, title, category, NodeImpl::Pure(Arc::new(eval)))
    }

    /// Event node with one exec output `then`.
    pub fn event(kind: &str, title: &str, source: EventSource) -> Self {
        let mut d = Self::base(kind, title, "Events", NodeImpl::Event(source));
        d.exec_out = vec!["then".into()];
        d
    }

    /// Add a data input with the type's default.
    pub fn input(mut self, name: &str, ty: PinType) -> Self {
        self.inputs.push(PinDef {
            name: name.into(),
            ty,
            default: ty.default_value(),
        });
        self
    }

    /// Add a data input with an explicit default.
    pub fn input_default(mut self, name: &str, ty: PinType, default: Value) -> Self {
        self.inputs.push(PinDef {
            name: name.into(),
            ty,
            default,
        });
        self
    }

    /// Add a data output.
    pub fn output(mut self, name: &str, ty: PinType) -> Self {
        self.outputs.push(PinDef {
            name: name.into(),
            ty,
            default: ty.default_value(),
        });
        self
    }

    /// Replace the exec outputs.
    pub fn exec_outs(mut self, names: &[&str]) -> Self {
        self.exec_out = names.iter().map(|s| (*s).to_owned()).collect();
        self
    }

    /// Set the help line.
    pub fn doc(mut self, doc: &str) -> Self {
        self.doc = doc.into();
        self
    }

    /// Pure node?
    pub fn is_pure(&self) -> bool {
        matches!(self.imp, NodeImpl::Pure(_))
    }

    /// Event node?
    pub fn is_event(&self) -> bool {
        matches!(self.imp, NodeImpl::Event(_))
    }

    /// Type and direction (`true` = input) of pin `name`.
    pub fn pin(&self, name: &str) -> Option<(PinType, bool)> {
        if self.exec_in.iter().any(|p| p == name) {
            return Some((PinType::Exec, true));
        }
        if self.exec_out.iter().any(|p| p == name) {
            return Some((PinType::Exec, false));
        }
        if let Some(p) = self.inputs.iter().find(|p| p.name == name) {
            return Some((p.ty, true));
        }
        self.outputs.iter().find(|p| p.name == name).map(|p| (p.ty, false))
    }
}

/// Read-only context of a pure node.
pub struct PureCtx<'a> {
    /// The world.
    pub world: &'a World,
    /// Resources.
    pub resources: &'a Resources,
    /// Entity the script runs on.
    pub me: Entity,
    /// Current fixed tick.
    pub tick: u64,
    /// Graph variables.
    pub vars: &'a BTreeMap<String, Value>,
    /// Data inputs, in [`NodeDef::inputs`] order.
    pub inputs: &'a [Value],
    /// Data outputs to fill, in [`NodeDef::outputs`] order.
    pub outputs: &'a mut [Value],
}

impl PureCtx<'_> {
    /// Input `i`.
    pub fn input(&self, i: usize) -> &Value {
        self.inputs.get(i).unwrap_or(&Value::None)
    }
    /// Input `i` as an entity (`SelfEntity` resolved).
    pub fn entity(&self, i: usize) -> Option<Entity> {
        self.input(i).as_entity(self.me)
    }
    /// Set output `i`.
    pub fn set(&mut self, i: usize, v: Value) {
        if let Some(o) = self.outputs.get_mut(i) {
            *o = v;
        }
    }
}

/// Context of an exec node: full world access, its own persistent state and the graph
/// variables.
pub struct ExecCtx<'a> {
    /// The world.
    pub world: &'a mut World,
    /// Resources.
    pub resources: &'a mut Resources,
    /// Entity the script runs on.
    pub me: Entity,
    /// Current fixed tick.
    pub tick: u64,
    /// Graph variables of this script instance.
    pub vars: &'a mut BTreeMap<String, Value>,
    /// Per-node state of this script instance (kept between runs; `None` at first).
    pub state: &'a mut Value,
    /// Index of the exec input control arrived on.
    pub exec_in: usize,
    /// Data inputs, in [`NodeDef::inputs`] order.
    pub inputs: &'a [Value],
    /// Data outputs to fill, in [`NodeDef::outputs`] order (kept until the node runs again).
    pub outputs: &'a mut [Value],
}

impl ExecCtx<'_> {
    /// Input `i`.
    pub fn input(&self, i: usize) -> &Value {
        self.inputs.get(i).unwrap_or(&Value::None)
    }
    /// Input `i` as an entity (`SelfEntity` resolved).
    pub fn entity(&self, i: usize) -> Option<Entity> {
        self.input(i).as_entity(self.me)
    }
    /// Set output `i`.
    pub fn set(&mut self, i: usize, v: Value) {
        if let Some(o) = self.outputs.get_mut(i) {
            *o = v;
        }
    }
}

/// All node kinds the interpreter and the editor know (resource, inserted by
/// [`crate::GraphPlugin`] with the built-in library).
#[derive(Clone, Debug, Default)]
pub struct NodeRegistry {
    defs: BTreeMap<String, Arc<NodeDef>>,
}

impl NodeRegistry {
    /// Registry with the built-in node library.
    pub fn with_builtins() -> Self {
        let mut r = Self::default();
        crate::nodes::register_builtins(&mut r);
        r
    }

    /// Add (or replace) a node kind.
    pub fn register(&mut self, def: NodeDef) -> &mut Self {
        self.defs.insert(def.kind.clone(), Arc::new(def));
        self
    }

    /// Node kind by key.
    pub fn get(&self, kind: &str) -> Option<&Arc<NodeDef>> {
        self.defs.get(kind)
    }

    /// All kinds, sorted by key.
    pub fn iter(&self) -> impl Iterator<Item = &Arc<NodeDef>> {
        self.defs.values()
    }

    /// Number of kinds.
    pub fn len(&self) -> usize {
        self.defs.len()
    }

    /// No kinds?
    pub fn is_empty(&self) -> bool {
        self.defs.is_empty()
    }

    /// Expose a custom event of the game: adds `On <name>` (event `event.<name>`, output
    /// `payload`) and `Send <name>` (`send.<name>`, inputs `payload` and `target`, broadcast
    /// when unconnected) to the add-node menu. Rust code sends it with
    /// [`crate::GraphEvents::send`] and reads graph-sent ones from
    /// `Events<`[`crate::GraphEvent`]`>`.
    pub fn register_event(&mut self, name: &str, payload: PinType) -> &mut Self {
        let on = NodeDef::event(
            &format!("event.{name}"),
            &format!("On {name}"),
            EventSource::Named(name.into()),
        )
        .output("payload", payload)
        .output("sender", PinType::Entity)
        .doc("Runs when this custom event arrives (the tick after it was sent).");
        let owned = name.to_owned();
        let send = NodeDef::exec(&format!("send.{name}"), &format!("Send {name}"), "Events", move |ctx| {
            let target = match ctx.input(1) {
                Value::None => None,
                v => v.as_entity(ctx.me),
            };
            let payload = ctx.input(0).clone();
            ctx.resources
                .init::<crate::GraphEvents>()
                .send_from(&owned, payload, target, Some(ctx.me));
            Ok(Flow::Then(0))
        })
        .input("payload", payload)
        .input_default("target", PinType::Entity, Value::None)
        .doc("Send this custom event (to `target`, or to every script when unconnected).");
        self.register(on);
        self.register(send)
    }
}

/// Expose a Rust function as a graph node.
///
/// ```
/// use space3d_graph::{NodeRegistry, graph_node};
///
/// #[derive(Default)]
/// struct Score(i64);
///
/// let mut reg = NodeRegistry::default();
/// // Exec node (exec in/out), may change the world and resources:
/// graph_node!(reg, exec "game.add_score", "Add Score", "Game", |ctx, amount: i64| {
///     ctx.resources.init::<Score>().0 += amount;
/// });
/// // Pure node with a `result` output:
/// graph_node!(reg, pure "game.double", "Double", "Game", |_ctx, x: f64| -> f64 { x * 2.0 });
/// assert!(reg.get("game.add_score").is_some());
/// assert_eq!(reg.get("game.double").unwrap().outputs[0].name, "result");
/// ```
///
/// Argument types are [`crate::GraphType`]s (`bool`, `i64`, `i32`, `f64`, `f32`, `Vec3`,
/// `String`, `Option<Entity>`, [`crate::Value`]); the pin names are the argument names.
/// An exec function may return a value too (`-> T`, output `result`).
#[macro_export]
macro_rules! graph_node {
    ($reg:expr, pure $kind:literal, $title:literal, $cat:literal,
     |$ctx:ident $(, $arg:ident : $ty:ty)* $(,)?| -> $ret:ty $body:block) => {{
        let def = $crate::NodeDef::pure($kind, $title, $cat, |$ctx: &mut $crate::PureCtx| {
            let __me = $ctx.me;
            let mut __it = $ctx.inputs.iter();
            $( let $arg: $ty = <$ty as $crate::GraphType>::from_value(__it.next().unwrap_or(&$crate::Value::None), __me); )*
            let __r: $ret = $body;
            $ctx.set(0, <$ret as $crate::GraphType>::into_value(__r));
            Ok(())
        })
        $( .input(stringify!($arg), <$ty as $crate::GraphType>::PIN) )*
        .output("result", <$ret as $crate::GraphType>::PIN);
        $reg.register(def);
    }};
    ($reg:expr, exec $kind:literal, $title:literal, $cat:literal,
     |$ctx:ident $(, $arg:ident : $ty:ty)* $(,)?| -> $ret:ty $body:block) => {{
        let def = $crate::NodeDef::exec($kind, $title, $cat, |$ctx: &mut $crate::ExecCtx| {
            let __me = $ctx.me;
            let __inputs = $ctx.inputs;
            let mut __it = __inputs.iter();
            $( let $arg: $ty = <$ty as $crate::GraphType>::from_value(__it.next().unwrap_or(&$crate::Value::None), __me); )*
            let __r: $ret = $body;
            $ctx.set(0, <$ret as $crate::GraphType>::into_value(__r));
            Ok($crate::Flow::Then(0))
        })
        $( .input(stringify!($arg), <$ty as $crate::GraphType>::PIN) )*
        .output("result", <$ret as $crate::GraphType>::PIN);
        $reg.register(def);
    }};
    ($reg:expr, exec $kind:literal, $title:literal, $cat:literal,
     |$ctx:ident $(, $arg:ident : $ty:ty)* $(,)?| $body:block) => {{
        let def = $crate::NodeDef::exec($kind, $title, $cat, |$ctx: &mut $crate::ExecCtx| {
            let __me = $ctx.me;
            let __inputs = $ctx.inputs;
            let mut __it = __inputs.iter();
            $( let $arg: $ty = <$ty as $crate::GraphType>::from_value(__it.next().unwrap_or(&$crate::Value::None), __me); )*
            #[allow(clippy::unused_unit)]
            let () = $body;
            Ok($crate::Flow::Then(0))
        })
        $( .input(stringify!($arg), <$ty as $crate::GraphType>::PIN) )*;
        $reg.register(def);
    }};
}
