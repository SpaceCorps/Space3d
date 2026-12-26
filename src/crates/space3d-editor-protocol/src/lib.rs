//! The messages between a framed editor and the page that hosts it (Studio), protocol
//! [`PROTOCOL`]: JSON objects with a `type`. The host sends [`Request`]s (`studio:…`), the
//! editor answers with [`Event`]s (`space3d:…`).
//!
//! ```
//! use space3d_editor_protocol::{Command, Event, PROTOCOL, Request};
//!
//! let request = Request::parse(r#"{"type":"studio:command","command":"toggle-space"}"#);
//! assert_eq!(request, Some(Ok(Request::Command(Command::ToggleSpace))));
//! let ready = Event::Ready { protocol: PROTOCOL, touch: true };
//! assert_eq!(ready.to_json(), r#"{"type":"space3d:ready","protocol":1,"touch":true}"#);
//! ```
#![warn(missing_docs)]

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;

/// The protocol version both sides speak.
pub const PROTOCOL: u32 = 1;

/// A message from the host to the editor.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "type")]
pub enum Request {
    /// Ask for [`Event::Ready`] and everything the editor told since, again.
    #[serde(rename = "studio:hello")]
    Hello,
    /// How the editor is to look.
    #[serde(rename = "studio:look")]
    Look {
        /// Draw the menu, the toolbar and the docks. `false`: only the 3D view.
        panels: bool,
    },
    /// Replace the scene with this file and clear the history and dirty flag.
    #[serde(rename = "studio:load")]
    Load {
        /// The file's path in the game, echoed by [`Event::Loaded`] and [`Event::Saved`].
        path: String,
        /// The whole file.
        text: String,
    },
    /// Do something the editor's menus, toolbar or keys do.
    #[serde(rename = "studio:command")]
    Command(Command),
}

/// What a `studio:command` asks for. Entities are named by their stable ids, as written in the scene
/// file.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "command", rename_all = "kebab-case")]
pub enum Command {
    /// Answer with [`Event::Saved`] (stops the game first).
    Save,
    /// Undo the last edit.
    Undo,
    /// Redo what was undone.
    Redo,
    /// Run the game on the scene, or let it go on after [`Self::Pause`].
    Play,
    /// Freeze the running game.
    Pause,
    /// Stop the game and put the scene back as it was.
    Stop,
    /// Run one fixed tick.
    Step,
    /// Use the move gizmo.
    Translate,
    /// Use the rotate gizmo.
    Rotate,
    /// Use the scale gizmo.
    Scale,
    /// Switch the gizmo between world and local axes.
    ToggleSpace,
    /// Switch snapping on or off.
    ToggleSnap,
    /// Show or hide the grid on the ground.
    ToggleGrid,
    /// Set the step that the gizmo in use snaps to.
    SnapStep {
        /// Units, degrees or a factor.
        step: f64,
    },
    /// Point the editor camera at the selection.
    Focus,
    /// Point the editor camera at everything.
    FrameAll,
    /// Look along an axis at what the editor camera looks at.
    View {
        /// From where.
        axis: Axis,
    },
    /// Delete the selection and everything under it.
    Delete,
    /// Duplicate the selection.
    Duplicate,
    /// Add an entity and select it.
    Add {
        /// What to add.
        kind: Kind,
        /// The file, for [`Kind::Model`].
        #[serde(default)]
        path: Option<String>,
        /// The entity to add it under.
        #[serde(default)]
        parent: Option<String>,
        /// The place in the view that it goes to, each from 0 to 1 from the top left. Without one it
        /// goes to where the camera looks.
        #[serde(default)]
        at: Option<[f64; 2]>,
    },
    /// Select these entities instead of those that are selected.
    Select {
        /// The first is the primary one; none selects nothing.
        ids: Vec<String>,
    },
    /// Give an entity another name.
    Rename {
        /// The entity.
        id: String,
        /// Its new name; an empty one takes the name away.
        name: String,
    },
    /// Put entities under another one, without moving them in the world.
    Parent {
        /// The entities.
        ids: Vec<String>,
        /// Their new parent; `None` (`null`) is the top level.
        #[serde(deserialize_with = "given")]
        parent: Option<String>,
    },
    /// Hide entities, or show them again.
    Hide {
        /// The entities.
        ids: Vec<String>,
        /// Hide them.
        hidden: bool,
    },
    /// Set a value of a component of each of the entities.
    Set {
        /// The entities.
        ids: Vec<String>,
        /// The component's name in the scene file.
        component: String,
        /// The way to the value inside the component's; empty: all of it.
        path: Vec<PathStep>,
        /// The new value.
        value: Value,
        /// `false` while it is still being changed: everything up to the last one is one step to
        /// undo.
        #[serde(rename = "final", default = "yes")]
        last: bool,
    },
    /// Set a value of a component of several entities, for each of them its own: as [`Self::Set`], one
    /// step to undo, and all of them or none.
    SetEach {
        /// The component's name in the scene file.
        component: String,
        /// The way to the value inside the component's; empty: all of it.
        path: Vec<PathStep>,
        /// The new values.
        values: Vec<ValueOf>,
        /// As in [`Self::Set`].
        #[serde(rename = "final", default = "yes")]
        last: bool,
    },
    /// Give entities a component with the value it starts with.
    AddComponent {
        /// The entities.
        ids: Vec<String>,
        /// The component's name in the scene file.
        component: String,
    },
    /// Take a component away from entities.
    RemoveComponent {
        /// The entities.
        ids: Vec<String>,
        /// The component's name in the scene file.
        component: String,
    },
}

/// A value for one entity.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ValueOf {
    /// The entity.
    pub id: String,
    /// Its new value.
    pub value: Value,
}

/// `null` is something else than nothing said at all.
fn given<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    Option::deserialize(deserializer)
}

fn yes() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// A step of the way into a component's value.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(untagged, expecting = "a path has names and whole numbers only")]
pub enum PathStep {
    /// The place in a list, from 0.
    Place(u64),
    /// The name of a field.
    Name(String),
}

impl fmt::Display for PathStep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Place(place) => place.fmt(f),
            Self::Name(name) => name.fmt(f),
        }
    }
}

/// Where [`Command::View`] looks from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Axis {
    /// From +Z, along -Z.
    Front,
    /// From -Z.
    Back,
    /// From -X.
    Left,
    /// From +X.
    Right,
    /// From above, with -Z at the top.
    Top,
    /// From below.
    Bottom,
}

/// What `add` creates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// An entity with only a name and a transform.
    Empty,
    /// A cube.
    Cube,
    /// A sphere.
    Sphere,
    /// A ground plane.
    Plane,
    /// A directional light.
    DirectionalLight,
    /// A point light.
    PointLight,
    /// A camera.
    Camera,
    /// A model from a file.
    Model,
}

impl Request {
    /// Read a message. `None`: not for the editor (no `studio:` type, or one from a newer
    /// protocol), to be ignored. `Some(Err(_))`: a command or load it cannot act on.
    pub fn parse(json: &str) -> Option<Result<Self, String>> {
        let value: Value = serde_json::from_str(json).ok()?;
        let kind = value.get("type")?.as_str()?;
        if !matches!(kind, "studio:hello" | "studio:look" | "studio:load" | "studio:command") {
            return None;
        }
        let kind = kind.to_owned();
        // (A number would be taken for the place of a command in the list of them.)
        if value.get("command").is_some_and(|command| !command.is_string()) {
            return Some(Err(format!("bad {kind} message: command is not a name")));
        }
        Some(serde_json::from_value(value).map_err(|err| {
            let why = err.to_string();
            // Without the list of all that there is.
            let why = why.split(", expected one of").next().unwrap_or(&why);
            format!("bad {kind} message: {why}")
        }))
    }
}

/// A message from the editor to the host.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type")]
pub enum Event {
    /// Running and listening.
    #[serde(rename = "space3d:ready")]
    Ready {
        /// [`PROTOCOL`].
        protocol: u32,
        /// Fingers can turn, slide and zoom the view.
        touch: bool,
    },
    /// A scene was loaded.
    #[serde(rename = "space3d:loaded")]
    Loaded {
        /// The path of the [`Request::Load`].
        path: String,
        /// How many entities the scene has.
        entities: usize,
    },
    /// The scene to write to its file.
    #[serde(rename = "space3d:saved")]
    Saved {
        /// The path the scene was loaded from.
        path: String,
        /// The whole file.
        text: String,
        /// `false`: nobody asked for it. A key in the frame starts the game, and what was changed goes
        /// to the host first. (Only said then.)
        #[serde(skip_serializing_if = "is_true")]
        asked: bool,
    },
    /// Something in [`State`] changed.
    #[serde(rename = "space3d:state")]
    State(State),
    /// What is in the scene changed.
    #[serde(rename = "space3d:entities")]
    Entities {
        /// Everything in it, in the order of the file, new things last.
        entities: Vec<Entity>,
    },
    /// The selection changed.
    #[serde(rename = "space3d:selection")]
    Selection(Selection),
    /// What the selected entities are made of changed.
    #[serde(rename = "space3d:inspect")]
    Inspect(Inspect),
    /// Keys were pressed that are for the host.
    #[serde(rename = "space3d:shortcut")]
    Shortcut {
        /// `"k"`, `"b"`, `"1"` to `"4"` (with Ctrl or Cmd), `"?"`, or `"F2"` (without; for the name of
        /// what is selected).
        key: String,
    },
    /// Something went wrong.
    #[serde(rename = "space3d:error")]
    Error {
        /// What, for a person.
        message: String,
        /// `true`: the editor stopped, and answers nothing any more. (Only said then.)
        #[serde(skip_serializing_if = "is_false")]
        fatal: bool,
    },
}

impl Event {
    /// The JSON to post.
    pub fn to_json(&self) -> String {
        // JSON values and what becomes some only: nothing here can fail to serialize.
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// What the host shows in its toolbar.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    /// The game is running or paused on the scene (Stop will put the scene back).
    pub playing: bool,
    /// It is running but frozen.
    pub paused: bool,
    /// There are edits that are not saved.
    pub dirty: bool,
    /// Undo would do something.
    pub can_undo: bool,
    /// Redo would do something.
    pub can_redo: bool,
    /// What Undo would undo, such as `"Move crate 3"`; empty when it would do nothing.
    pub undo: String,
    /// What Redo would do again.
    pub redo: String,
    /// The gizmo in use.
    pub tool: Tool,
    /// The axes the gizmo uses.
    pub space: Space,
    /// The gizmo snaps to steps.
    pub snap: bool,
    /// The step of the gizmo in use: units, degrees or a factor.
    pub snap_step: f32,
    /// The grid on the ground is shown (while the game does not run).
    pub grid: bool,
}

/// A gizmo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Tool {
    /// Move.
    Translate,
    /// Rotate.
    Rotate,
    /// Scale.
    Scale,
}

/// The gizmo's axes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Space {
    /// The entity's own axes.
    Local,
    /// The world's axes.
    World,
}

/// One entity, for a hierarchy.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Entity {
    /// Its stable id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// The id of the entity it is under; `None` (`null`) at the top level.
    pub parent: Option<String>,
    /// What it is.
    pub kind: EntityKind,
    /// It is hidden itself (not only something above it).
    pub hidden: bool,
}

/// What an entity is, in one word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EntityKind {
    /// A camera.
    Camera,
    /// A light.
    Light,
    /// A simple shape, or a mesh that code made.
    Mesh,
    /// A model from a file.
    Model,
    /// Nothing that can be seen.
    Empty,
}

/// What the selected entities are made of, for an inspector.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Inspect {
    /// The primary one; `None` (`null`) when nothing is selected.
    pub id: Option<String>,
    /// How many are selected.
    pub count: usize,
    /// The components of the primary one that all the others have too.
    pub components: Vec<Component>,
    /// The components that can be added.
    pub addable: Vec<String>,
    /// The values that are not the same in all of them, as JSON pointers with the component's name
    /// first (`"/Transform/translation/0"`).
    pub mixed: Vec<String>,
    /// The value of each of the entities, in the order of [`Selection::ids`], for each of
    /// [`Self::mixed`]. Not said for a single one, not for more than 200, and not of long values such as
    /// the points of a mesh.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub values: Option<BTreeMap<String, Vec<Value>>>,
}

/// A component of an entity.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Component {
    /// Its name in the scene file.
    pub name: String,
    /// What the scene file holds under it.
    pub value: Value,
    /// It cannot be removed.
    pub fixed: bool,
}

/// The selected entities; every field is empty when nothing is selected.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Selection {
    /// Their stable ids, the primary one first.
    pub ids: Vec<String>,
    /// The name of the primary one.
    pub name: String,
    /// The position of the primary one, `[x, y, z]`.
    pub position: Vec<f32>,
}
