//! The serialized graph: [`Graph`], [`Node`], [`Link`], variables and comments.

use crate::value::Value;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Stable id of a node inside one graph (survives save/load and editing).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NodeId(pub u32);

/// One end of a link: a node and the name of one of its pins.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PinRef {
    /// Node.
    pub node: NodeId,
    /// Pin name (as in the node's [`crate::NodeDef`]).
    pub pin: String,
}

impl PinRef {
    /// Pin `pin` of `node`.
    pub fn new(node: NodeId, pin: impl Into<String>) -> Self {
        Self { node, pin: pin.into() }
    }
}

/// A wire from an output pin to an input pin. Exec links run `from` → `to`; data links carry
/// `from`'s value into `to`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Link {
    /// Output pin.
    pub from: PinRef,
    /// Input pin.
    pub to: PinRef,
}

/// A node: an instance of a registered node kind, placed on the canvas.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Node {
    /// Id, unique in the graph.
    pub id: NodeId,
    /// Registered kind, e.g. `"flow.branch"` (see [`crate::NodeRegistry`]).
    pub kind: String,
    /// Canvas position (editor only).
    #[serde(default)]
    pub pos: [f32; 2],
    /// Literal values of unconnected data inputs (the def's default otherwise).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub inputs: BTreeMap<String, Value>,
}

/// A graph variable: name and initial value (its type is the value's type).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VarDecl {
    /// Name.
    pub name: String,
    /// Value at start.
    pub value: Value,
}

/// A comment box on the canvas. Nodes inside it move with it (a group).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Comment {
    /// Text.
    pub text: String,
    /// Top-left corner.
    pub pos: [f32; 2],
    /// Size.
    pub size: [f32; 2],
    /// RGB color.
    #[serde(default = "Comment::default_color")]
    pub color: [u8; 3],
}

impl Comment {
    fn default_color() -> [u8; 3] {
        [70, 90, 120]
    }
}

/// A visual script: nodes, links, variables and comments. Serialized as RON
/// ([`Graph::to_ron`] / [`Graph::from_ron`]), attached to entities with [`crate::Script`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Graph {
    /// Display name.
    #[serde(default)]
    pub name: String,
    /// Nodes.
    #[serde(default)]
    pub nodes: Vec<Node>,
    /// Links.
    #[serde(default)]
    pub links: Vec<Link>,
    /// Graph variables (per running instance).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variables: Vec<VarDecl>,
    /// Comment boxes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub comments: Vec<Comment>,
}

impl Graph {
    /// Empty graph named `name`.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Default::default()
        }
    }

    /// Next free node id.
    pub fn next_id(&self) -> NodeId {
        NodeId(self.nodes.iter().map(|n| n.id.0 + 1).max().unwrap_or(1))
    }

    /// Add a node of `kind` at `pos`; returns its id.
    pub fn add_node(&mut self, kind: impl Into<String>, pos: [f32; 2]) -> NodeId {
        let id = self.next_id();
        self.nodes.push(Node {
            id,
            kind: kind.into(),
            pos,
            inputs: BTreeMap::new(),
        });
        id
    }

    /// Builder form of [`Self::add_node`] with literal inputs.
    pub fn node(&mut self, kind: &str, pos: [f32; 2], inputs: &[(&str, Value)]) -> NodeId {
        let id = self.add_node(kind, pos);
        let n = self.node_mut(id).expect("just added");
        for (k, v) in inputs {
            n.inputs.insert((*k).to_owned(), v.clone());
        }
        id
    }

    /// Link `from.from_pin` → `to.to_pin`. Replaces an existing link into a data input
    /// (an input has at most one source); exec inputs take many.
    pub fn link(&mut self, from: NodeId, from_pin: &str, to: NodeId, to_pin: &str) {
        self.links.push(Link {
            from: PinRef::new(from, from_pin),
            to: PinRef::new(to, to_pin),
        });
    }

    /// Node by id.
    pub fn node_ref(&self, id: NodeId) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    /// Node by id, mutably.
    pub fn node_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        self.nodes.iter_mut().find(|n| n.id == id)
    }

    /// Remove a node and every link touching it.
    pub fn remove_node(&mut self, id: NodeId) {
        self.nodes.retain(|n| n.id != id);
        self.links.retain(|l| l.from.node != id && l.to.node != id);
    }

    /// Declare (or reset) a graph variable.
    pub fn set_variable(&mut self, name: &str, value: Value) {
        match self.variables.iter_mut().find(|v| v.name == name) {
            Some(v) => v.value = value,
            None => self.variables.push(VarDecl {
                name: name.to_owned(),
                value,
            }),
        }
    }

    /// Pretty RON.
    pub fn to_ron(&self) -> Result<String, ron::Error> {
        ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default().struct_names(true))
    }

    /// Parse RON.
    pub fn from_ron(text: &str) -> Result<Self, ron::error::SpannedError> {
        ron::from_str(text)
    }
}
