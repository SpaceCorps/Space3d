//! The messages between a framed editor and the page that hosts it (Studio), protocol
//! [`PROTOCOL`]: JSON objects with a `type`. The host sends [`Request`]s (`studio:…`), the
//! editor answers with [`Event`]s (`space3d:…`).
//!
//! ```
//! use space3d_editor_protocol::{Command, Event, PROTOCOL, Request};
//!
//! let request = Request::parse(r#"{"type":"studio:command","command":"toggle-space"}"#);
//! assert_eq!(request, Some(Ok(Request::Command(Command::ToggleSpace))));
//! let ready = Event::Ready { protocol: PROTOCOL };
//! assert_eq!(ready.to_json(), r#"{"type":"space3d:ready","protocol":1}"#);
//! ```
#![warn(missing_docs)]

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The protocol version both sides speak.
pub const PROTOCOL: u32 = 1;

/// A message from the host to the editor.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "type")]
pub enum Request {
    /// Ask for [`Event::Ready`] again.
    #[serde(rename = "studio:hello")]
    Hello,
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

/// What a `studio:command` asks for.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "command", rename_all = "kebab-case")]
pub enum Command {
    /// Answer with [`Event::Saved`] (stops the game first).
    Save,
    /// Undo the last edit.
    Undo,
    /// Redo what was undone.
    Redo,
    /// Run the game on the scene.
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
    /// Point the editor camera at the selection.
    Focus,
    /// Delete the selection.
    Delete,
    /// Duplicate the selection.
    Duplicate,
    /// Add an entity and select it.
    Add {
        /// What to add.
        kind: Kind,
    },
    /// Select one entity.
    Select {
        /// Its stable id, as written in the scene file.
        id: String,
    },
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
}

impl Request {
    /// Read a message. `None`: not for the editor (no `studio:` type, or one from a newer
    /// protocol), to be ignored. `Some(Err(_))`: a command or load it cannot act on.
    pub fn parse(json: &str) -> Option<Result<Self, String>> {
        let value: Value = serde_json::from_str(json).ok()?;
        let kind = value.get("type")?.as_str()?;
        if !matches!(kind, "studio:hello" | "studio:load" | "studio:command") {
            return None;
        }
        let kind = kind.to_owned();
        Some(serde_json::from_value(value).map_err(|err| format!("bad {kind} message: {err}")))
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
    },
    /// A scene was loaded.
    #[serde(rename = "space3d:loaded")]
    Loaded {
        /// The path of the [`Request::Load`].
        path: String,
        /// How many entities the scene has.
        entities: usize,
    },
    /// The person saved.
    #[serde(rename = "space3d:saved")]
    Saved {
        /// The path the scene was loaded from.
        path: String,
        /// The whole file.
        text: String,
    },
    /// Something in [`State`] changed.
    #[serde(rename = "space3d:state")]
    State(State),
    /// The selection changed.
    #[serde(rename = "space3d:selection")]
    Selection(Selection),
    /// Something went wrong.
    #[serde(rename = "space3d:error")]
    Error {
        /// What, for a person.
        message: String,
    },
}

impl Event {
    /// The JSON to post.
    pub fn to_json(&self) -> String {
        // Strings, numbers and booleans only: nothing here can fail to serialize.
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// What the host shows in its toolbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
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
    /// The gizmo in use.
    pub tool: Tool,
    /// The axes the gizmo uses.
    pub space: Space,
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

/// The selected entities; every field is empty when nothing is selected.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Selection {
    /// Their stable ids.
    pub ids: Vec<String>,
    /// The name of the primary one.
    pub name: String,
    /// The position of the primary one, `[x, y, z]`.
    pub position: Vec<f32>,
}
