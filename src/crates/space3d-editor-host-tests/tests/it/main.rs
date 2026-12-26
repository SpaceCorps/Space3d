//! A fake page drives a headless editor over the protocol (no GPU needed).

use serde_json::{Value, json};
use space3d_core::hecs::Entity;
use space3d_core::{App, Name, Parent, Stage, Transform};
use space3d_editor::{
    EditorCamera, EditorPlugin, EditorState, GizmoMode, GizmoSpace, HostTransport, SimControl, connect_host,
};
use space3d_level::{RuntimeOnly, Tags};
use space3d_platform::{Input, InputPlugin, KeyCode, KeyEvent, LogicalKey, ModifiersState, NamedKey};
use space3d_render::Camera3d;
use space3d_ui::{UiPlugin, UiTheme};
use std::sync::{Arc, Mutex};

mod add;
mod desktop;
mod entities;
mod fingers;
mod hostile;
mod inspect;
mod keys;
mod models;
mod pointer;
mod repeated_ids;
mod save;
mod view;

const COMMAND_KEY: KeyCode = if cfg!(any(target_os = "macos", target_os = "ios")) {
    KeyCode::SuperLeft
} else {
    KeyCode::ControlLeft
};

/// A player that runs while the game runs, a light and a camera.
const LEVEL: &str = r#"(entities: [
    (id: "00000000-0000-0000-0000-000000000001", components: {
        "Name": "player",
        "Tags": ["mover"],
        "Transform": {"translation": [0.0, 0.5, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]},
        "MeshSource": {"Cube": {"size": 1.0}},
    }),
    (id: "00000000-0000-0000-0000-000000000002", components: {
        "Name": "sun",
        "Transform": {"translation": [0.0, 0.0, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]},
        "DirectionalLight": {"color": [1.0, 1.0, 1.0], "intensity": 2.0},
    }),
    (id: "00000000-0000-0000-0000-000000000003", components: {
        "Name": "camera",
        "Transform": {"translation": [0.0, 4.0, 8.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]},
        "Camera3d": {"projection": {"Perspective": {"fov_y_degrees": 60.0, "near": 0.1, "far": 1000.0}},
                     "clear_color": (), "active": true},
    }),
])"#;

/// The id of the `n`th entity of [`LEVEL`].
fn id(n: u32) -> String {
    format!("00000000-0000-0000-0000-{n:012}")
}

/// The page: what it sends and what it got.
#[derive(Clone, Default)]
struct Page {
    inbox: Arc<Mutex<Vec<String>>>,
    outbox: Arc<Mutex<Vec<Value>>>,
}

impl HostTransport for Page {
    fn receive(&mut self) -> Vec<String> {
        std::mem::take(&mut *self.inbox.lock().unwrap())
    }

    fn send(&mut self, message: &str) {
        let message = serde_json::from_str(message).expect("the editor sends JSON");
        self.outbox.lock().unwrap().push(message);
    }
}

struct Editor {
    app: App,
    page: Page,
}

impl Editor {
    /// A headless editor framed by a fake page, after its first frame.
    fn new() -> Self {
        let mut app = App::new();
        app.add_plugin(InputPlugin);
        app.add_plugin(UiPlugin {
            install_tracing: false,
            fallback_size: (1280, 720),
            ..UiPlugin::deterministic()
        });
        app.insert_resource(UiTheme::compact());
        app.add_plugin(EditorPlugin::default());
        // The game: whatever is tagged "mover" runs along x.
        app.add_system(Stage::FixedUpdate, |ctx| {
            for (transform, tags) in ctx.world.query_mut::<(&mut Transform, &Tags)>() {
                if tags.has("mover") {
                    transform.translation.x += 0.1;
                }
            }
        });
        let page = Page::default();
        connect_host(&mut app, page.clone());
        let mut editor = Self { app, page };
        editor.post(json!({"type": "studio:look", "panels": false}));
        editor.frames(1);
        editor
    }

    /// An editor with this scene, and the messages so far forgotten.
    fn with(level: &str) -> Self {
        let mut editor = Self::new();
        editor.load(level);
        editor.quiet();
        editor
    }

    /// As [`Self::new`], with [`LEVEL`] loaded and the messages so far forgotten.
    fn loaded() -> Self {
        Self::with(LEVEL)
    }

    /// Let it tell all it has to tell, and forget that.
    fn quiet(&mut self) {
        self.frames(20);
        self.take();
    }

    /// Go on until `done`, which waits for a file.
    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let since = std::time::Instant::now();
        while !done(self) {
            assert!(since.elapsed().as_secs() < 30, "no {what} in 30 seconds");
            self.frames(1);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    fn frames(&mut self, n: u64) {
        self.app.step_ticks(n);
    }

    fn post(&mut self, message: Value) {
        self.page.inbox.lock().unwrap().push(message.to_string());
    }

    fn load(&mut self, text: &str) {
        self.post(json!({"type": "studio:load", "path": "assets/scene.ron", "text": text}));
        self.frames(2);
    }

    fn command(&mut self, command: &str) {
        self.post(json!({"type": "studio:command", "command": command}));
        self.frames(1);
    }

    fn send(&mut self, message: Value) {
        self.post(message);
        self.frames(1);
    }

    /// Send a command with its arguments, let everything it changed be told, and return that.
    fn ask(&mut self, command: Value) -> Vec<Value> {
        self.take();
        self.post_command(command);
        self.frames(20);
        self.take()
    }

    fn post_command(&mut self, mut command: Value) {
        command["type"] = json!("studio:command");
        self.post(command);
    }

    /// The error that a command is answered with.
    fn refused(&mut self, command: Value) -> String {
        let messages = self.ask(command);
        Self::last(&messages, "error")["message"].as_str().unwrap().to_owned()
    }

    /// The first error, which may take as long as reading a file does.
    fn error_in_time(&mut self) -> String {
        let since = std::time::Instant::now();
        while since.elapsed().as_secs() < 30 {
            self.frames(1);
            if let Some(error) = Self::all(&self.take(), "error").first() {
                return error["message"].as_str().unwrap().to_owned();
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("no error in 30 seconds");
    }

    /// As [`Self::ask`], for a command that nothing is wrong with.
    fn done(&mut self, command: Value) -> Vec<Value> {
        let messages = self.ask(command);
        let errors = Self::all(&messages, "error");
        assert!(errors.is_empty(), "{errors:#?}");
        messages
    }

    /// What it tells when it is asked for everything again.
    fn everything(&mut self) -> Vec<Value> {
        self.take();
        self.send(json!({"type": "studio:hello"}));
        self.take()
    }

    fn state(&mut self) -> Value {
        Self::last(&self.everything(), "state").clone()
    }

    /// The value of a component of what is selected.
    fn value(&mut self, component: &str) -> Value {
        let everything = self.everything();
        component_of(Self::last(&everything, "inspect"), component)["value"].clone()
    }

    /// The entities that the page knows, by name.
    fn listed(&mut self, name: &str) -> Value {
        let everything = self.everything();
        let entities = Self::last(&everything, "entities")["entities"]
            .as_array()
            .unwrap()
            .clone();
        let found = entities.iter().find(|e| e["name"] == name);
        found.unwrap_or_else(|| panic!("no {name} in {entities:#?}")).clone()
    }

    /// The messages since the last call.
    fn take(&mut self) -> Vec<Value> {
        std::mem::take(&mut *self.page.outbox.lock().unwrap())
    }

    /// The `space3d:<kind>` messages of `messages`.
    fn all<'a>(messages: &'a [Value], kind: &str) -> Vec<&'a Value> {
        let kind = format!("space3d:{kind}");
        messages.iter().filter(|m| m["type"] == kind.as_str()).collect()
    }

    /// The last `space3d:<kind>` message of `messages`.
    fn last<'a>(messages: &'a [Value], kind: &str) -> &'a Value {
        let kind = format!("space3d:{kind}");
        messages
            .iter()
            .rev()
            .find(|m| m["type"] == kind.as_str())
            .unwrap_or_else(|| panic!("no {kind} in {messages:#?}"))
    }

    /// Save and return the file's text.
    fn save(&mut self) -> String {
        self.command("save");
        let messages = self.take();
        let saved = Self::last(&messages, "saved");
        assert_eq!(saved["path"], "assets/scene.ron");
        saved["text"].as_str().unwrap().to_owned()
    }

    fn entity(&self, name: &str) -> Entity {
        self.app
            .world
            .query::<(Entity, &Name)>()
            .iter()
            .find(|(_, n)| n.0 == name)
            .map(|(e, _)| e)
            .unwrap_or_else(|| panic!("no entity {name}"))
    }

    fn x_of(&self, name: &str) -> f32 {
        self.app
            .world
            .get::<&Transform>(self.entity(name))
            .unwrap()
            .translation
            .x
    }

    fn tap(&mut self, modifiers: &[KeyCode], key: KeyCode) {
        let input = self.app.resources.expect_mut::<Input>();
        for &m in modifiers {
            input.inject_key_down(m);
        }
        input.inject_key_tap(key);
        self.frames(1);
        let input = self.app.resources.expect_mut::<Input>();
        for &m in modifiers {
            input.inject_key_up(m);
        }
        self.frames(1);
    }

    fn running(&self) -> bool {
        !self.app.resources.expect::<SimControl>().is_paused()
    }

    fn camera(&self) -> &EditorCamera {
        self.app.resources.expect::<EditorCamera>()
    }

    fn component<T: space3d_core::hecs::Component + Clone>(&self, name: &str) -> T {
        let world = &self.app.world;
        world.get::<&T>(self.entity(name)).map(|c| (*c).clone()).unwrap()
    }

    fn has<T: space3d_core::hecs::Component>(&self, name: &str) -> bool {
        self.app.world.satisfies::<&T>(self.entity(name))
    }
}

/// A component of a `space3d:inspect` message; `null` when it has none by that name.
fn component_of(inspect: &Value, name: &str) -> Value {
    let components = inspect["components"].as_array().unwrap();
    components
        .iter()
        .find(|c| c["name"] == name)
        .cloned()
        .unwrap_or_default()
}

/// The names of the types of messages, without `space3d:`.
fn kinds(messages: &[Value]) -> Vec<&str> {
    messages
        .iter()
        .map(|m| m["type"].as_str().unwrap().trim_start_matches("space3d:"))
        .collect()
}

#[test]
fn it_says_it_is_ready_and_starts_as_an_editor() {
    let mut editor = Editor::new();
    let messages = editor.take();
    assert_eq!(
        messages[0],
        json!({"type": "space3d:ready", "protocol": 1, "touch": true})
    );
    assert_eq!(
        *Editor::last(&messages, "state"),
        json!({"type": "space3d:state", "playing": false, "paused": false, "dirty": false,
               "canUndo": false, "canRedo": false, "undo": "", "redo": "", "tool": "translate", "space": "world",
               "snap": false, "snapStep": 0.5, "grid": true})
    );
    assert_eq!(
        *Editor::last(&messages, "selection"),
        json!({"type": "space3d:selection", "ids": [], "name": "", "position": []})
    );
    assert!(editor.app.resources.expect::<EditorCamera>().enabled);
    assert!(!editor.running());

    assert_eq!(
        *Editor::last(&messages, "inspect"),
        json!({"type": "space3d:inspect", "id": null, "count": 0, "components": [], "addable": [], "mixed": []})
    );

    // Quiet until something changes; hello asks for it all again.
    editor.frames(60);
    assert!(editor.take().is_empty());
    assert_eq!(
        kinds(&editor.everything()),
        ["ready", "state", "entities", "selection", "inspect"]
    );
    editor.load(LEVEL);
    assert_eq!(
        kinds(&editor.everything()),
        ["ready", "loaded", "state", "entities", "selection", "inspect"]
    );
}

#[test]
fn a_loaded_scene_saves_back_as_it_was_written() {
    let mut editor = Editor::new();
    editor.take();
    editor.load(LEVEL);
    let messages = editor.take();
    assert_eq!(
        *Editor::last(&messages, "loaded"),
        json!({"type": "space3d:loaded", "path": "assets/scene.ron", "entities": 3})
    );
    let first = editor.save();
    assert!(first.ends_with('\n'));
    editor.load(&first);
    assert_eq!(editor.save(), first, "saving is stable");
}

#[test]
fn loading_replaces_the_scene_and_forgets_the_history() {
    let mut editor = Editor::loaded();
    editor.send(json!({"type": "studio:command", "command": "add", "kind": "cube"}));
    editor.load(LEVEL);
    let state = Editor::last(&editor.take(), "state").clone();
    assert_eq!(state["dirty"], false);
    assert_eq!(state["canUndo"], false);
    assert!(editor.app.world.query::<&Name>().iter().all(|n| n.0 != "Cube"));
}

#[test]
fn a_bad_file_is_reported_and_nothing_overwrites_it() {
    let mut editor = Editor::loaded();
    for bad in [
        "(entities: [",
        r#"(entities: [(id: "00000000-0000-0000-0000-000000000009", components: {"Wobble": 1})])"#,
    ] {
        editor.load(bad);
        let messages = editor.take();
        let error = Editor::last(&messages, "error")["message"].as_str().unwrap().to_owned();
        assert!(error.contains("assets/scene.ron"), "{error}");
        assert!(messages.iter().all(|m| m["type"] != "space3d:loaded"));
        editor.entity("player"); // The open scene stays.
        editor.command("save");
        let messages = editor.take();
        assert!(messages.iter().all(|m| m["type"] != "space3d:saved"), "{messages:#?}");
        Editor::last(&messages, "error");
    }
    editor.load(LEVEL);
    editor.take();
    editor.save();
}

#[test]
fn edits_are_dirty_until_saved_or_undone() {
    let mut editor = Editor::loaded();
    editor.send(json!({"type": "studio:command", "command": "add", "kind": "sphere"}));
    let messages = editor.take();
    let state = Editor::last(&messages, "state");
    assert_eq!(
        (state["dirty"].clone(), state["canUndo"].clone()),
        (json!(true), json!(true))
    );
    let selection = Editor::last(&messages, "selection");
    assert_eq!(selection["name"], "Sphere");
    assert_eq!(selection["ids"].as_array().unwrap().len(), 1);
    assert_eq!(selection["position"].as_array().unwrap().len(), 3);

    editor.command("undo");
    let messages = editor.take();
    assert_eq!(Editor::last(&messages, "state")["dirty"], false);
    assert_eq!(Editor::last(&messages, "state")["canRedo"], true);
    assert_eq!(Editor::last(&messages, "selection")["ids"], json!([]));

    editor.command("redo");
    assert_eq!(Editor::last(&editor.take(), "state")["dirty"], true);
    editor.command("save");
    let messages = editor.take();
    let text = Editor::last(&messages, "saved")["text"].as_str().unwrap();
    assert!(text.contains("\"Sphere\""), "{text}");
    assert_eq!(Editor::last(&messages, "state")["dirty"], false);
    editor.command("undo");
    assert_eq!(
        Editor::last(&editor.take(), "state")["dirty"],
        true,
        "undoing a saved edit is a change"
    );
}

#[test]
fn new_entities_go_to_the_end_of_the_file() {
    let mut editor = Editor::loaded();
    let original = editor.save();
    // Removing the first entity frees its slot; what is added next must not take its place.
    editor.send(json!({"type": "studio:command", "command": "select", "ids": [id(1)]}));
    editor.command("delete");
    editor.send(json!({"type": "studio:command", "command": "add", "kind": "empty"}));
    let text = editor.save();
    let position = |needle: &str| text.find(needle).unwrap_or_else(|| panic!("{needle} in {text}"));
    assert!(!text.contains(&id(1)));
    assert!(position(&id(2)) < position(&id(3)));
    assert!(position(&id(3)) < position("\"Empty\""));
    editor.load(&original);
    assert_eq!(editor.save(), original);
}

#[test]
fn play_runs_the_game_and_stop_puts_the_scene_back() {
    let mut editor = Editor::loaded();
    editor.frames(5);
    assert_eq!(editor.x_of("player"), 0.0, "editing moves nothing");
    editor.command("play");
    editor.frames(10);
    assert!(editor.x_of("player") > 0.5);
    assert!(
        !editor.app.resources.expect::<EditorCamera>().enabled,
        "the game's camera"
    );
    let messages = editor.take();
    assert_eq!(Editor::last(&messages, "state")["playing"], true);
    assert_eq!(Editor::last(&messages, "state")["paused"], false);

    editor.command("pause");
    assert_eq!(Editor::last(&editor.take(), "state")["paused"], true);
    let at = editor.x_of("player");
    editor.command("step");
    editor.frames(1);
    assert!((editor.x_of("player") - at - 0.1).abs() < 1e-4, "one tick");

    editor.command("stop");
    assert_eq!(editor.x_of("player"), 0.0);
    assert!(editor.app.resources.expect::<EditorCamera>().enabled);
    let messages = editor.take();
    assert_eq!(Editor::last(&messages, "state")["playing"], false);
    assert_eq!(Editor::last(&messages, "state")["dirty"], false);
}

#[test]
fn saving_while_playing_stops_first() {
    let mut editor = Editor::loaded();
    let original = editor.save();
    editor.command("play");
    editor.frames(10);
    assert!(editor.x_of("player") > 0.5);
    assert_eq!(editor.save(), original);
    assert!(!editor.app.resources.expect::<EditorState>().is_playing());
}

#[test]
fn while_playing_the_keyboard_is_the_games() {
    let mut editor = Editor::loaded();
    editor
        .send(json!({"type": "studio:command", "command": "select", "ids": ["00000000-0000-0000-0000-000000000001"]}));
    // Editing: Space plays.
    editor.tap(&[], KeyCode::Space);
    assert!(editor.running());
    let player = editor.entity("player");
    // Space, Escape, Delete, W/E/R and Shift+Space are the game's.
    for key in [KeyCode::Space, KeyCode::Escape, KeyCode::Delete, KeyCode::KeyE] {
        editor.tap(&[], key);
    }
    editor.tap(&[KeyCode::ShiftLeft], KeyCode::Space);
    let state = editor.app.resources.expect::<EditorState>();
    assert!(editor.running() && state.is_playing());
    assert_eq!(state.selected, Some(player));
    assert_eq!(state.gizmo_settings.mode, GizmoMode::Translate);
    // Paused, the keys are the editor's again.
    editor.command("pause");
    editor.tap(&[], KeyCode::Escape);
    assert_eq!(editor.app.resources.expect::<EditorState>().selected, None);
}

#[test]
fn ctrl_s_saves_to_the_page() {
    let mut editor = Editor::loaded();
    editor.tap(&[COMMAND_KEY], KeyCode::KeyS);
    let messages = editor.take();
    let saved = Editor::last(&messages, "saved");
    assert_eq!(saved["path"], "assets/scene.ron");
}

/// A page that draws slowly gets the whole shortcut between two frames.
#[test]
fn ctrl_s_within_one_frame_saves() {
    let mut editor = Editor::loaded();
    let input = editor.app.resources.expect_mut::<Input>();
    let ctrl = LogicalKey::Named(NamedKey::Control);
    input.inject_key_event(KeyEvent::press(COMMAND_KEY, ctrl.clone()));
    input.inject_key_tap_logical(KeyCode::KeyS, LogicalKey::Character("s".into()));
    input.inject_key_event(KeyEvent::release(COMMAND_KEY, ctrl));
    editor.frames(1);
    Editor::last(&editor.take(), "saved");
}

/// Ctrl went down while the page around the frame had the keyboard: the browser only says so
/// along with the S.
#[test]
fn ctrl_held_since_before_the_frame_had_the_keyboard_saves() {
    let mut editor = Editor::loaded();
    let held = if cfg!(any(target_os = "macos", target_os = "ios")) {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    };
    let input = editor.app.resources.expect_mut::<Input>();
    input.inject_key_down_logical(KeyCode::KeyS, LogicalKey::Character("s".into()));
    input.inject_modifiers(held);
    editor.frames(1);
    Editor::last(&editor.take(), "saved");
}

#[test]
fn tools_focus_select_duplicate_and_delete() {
    let mut editor = Editor::loaded();
    for (command, mode) in [("rotate", GizmoMode::Rotate), ("scale", GizmoMode::Scale)] {
        editor.command(command);
        assert_eq!(editor.app.resources.expect::<EditorState>().gizmo_settings.mode, mode);
        assert_eq!(Editor::last(&editor.take(), "state")["tool"], command);
    }
    editor.command("toggle-space");
    assert_eq!(
        editor.app.resources.expect::<EditorState>().gizmo_settings.space,
        GizmoSpace::Local
    );
    assert_eq!(Editor::last(&editor.take(), "state")["space"], "local");

    editor
        .send(json!({"type": "studio:command", "command": "select", "ids": ["00000000-0000-0000-0000-000000000001"]}));
    let messages = editor.take();
    assert_eq!(Editor::last(&messages, "selection")["name"], "player");
    assert_eq!(Editor::last(&messages, "selection")["position"], json!([0.0, 0.5, 0.0]));
    let before = editor.app.resources.expect::<EditorCamera>().target;
    editor.command("focus");
    assert_ne!(editor.app.resources.expect::<EditorCamera>().target, before);

    editor.command("duplicate");
    editor.entity("player copy");
    editor.command("delete");
    assert!(editor.app.world.query::<&Name>().iter().all(|n| n.0 != "player copy"));

    editor.take();
    editor.send(json!({"type": "studio:command", "command": "select", "ids": ["nothing"]}));
    Editor::last(&editor.take(), "error");
    editor.send(json!({"type": "studio:command", "command": "fly"}));
    Editor::last(&editor.take(), "error");
    editor.send(json!({"type": "somebody-elses-message"}));
    assert!(editor.take().is_empty());
}

#[test]
fn every_kind_can_be_added() {
    let mut editor = Editor::loaded();
    for kind in [
        "empty",
        "cube",
        "sphere",
        "plane",
        "directional-light",
        "point-light",
        "camera",
    ] {
        editor.send(json!({"type": "studio:command", "command": "add", "kind": kind}));
        let messages = editor.take();
        assert_eq!(
            Editor::last(&messages, "selection")["ids"].as_array().unwrap().len(),
            1,
            "{kind}"
        );
    }
    let text = editor.save();
    editor.load(&text);
    assert_eq!(Editor::last(&editor.take(), "loaded")["entities"], 10);
}

#[test]
fn what_code_spawns_as_runtime_only_stays_out_of_the_file() {
    let mut editor = Editor::loaded();
    let original = editor.save();
    let root = editor
        .app
        .world
        .spawn((RuntimeOnly, Name("effect".into()), Transform::IDENTITY));
    editor
        .app
        .world
        .spawn((Parent(root), Name("spark".into()), Transform::IDENTITY));
    editor.frames(1);
    assert_eq!(editor.save(), original);
    editor.load(&original);
    editor.entity("effect");
    editor.entity("spark");
}

#[test]
fn the_editor_camera_stays_when_the_scene_has_none() {
    let mut editor = Editor::loaded();
    editor
        .send(json!({"type": "studio:command", "command": "select", "ids": ["00000000-0000-0000-0000-000000000003"]}));
    editor.command("delete");
    assert!(editor.app.world.query::<&Camera3d>().iter().count() <= 1);
    editor.command("play");
    editor.frames(1);
    assert!(editor.app.resources.expect::<EditorCamera>().enabled);
}

/// The hierarchy and physics go by entity id: loading again must not turn the file around.
#[test]
fn a_loaded_file_keeps_its_order_in_the_world() {
    let mut editor = Editor::loaded();
    editor.load(LEVEL);
    let ids: Vec<u32> = ["player", "sun", "camera"]
        .iter()
        .map(|name| editor.entity(name).id())
        .collect();
    assert!(ids.is_sorted(), "{ids:?}");
}

/// Older games quit on Escape, and that reaches the game while it plays.
#[test]
fn a_game_that_quits_only_stops_playing() {
    let mut editor = Editor::loaded();
    editor.command("play");
    editor.take();
    editor.app.exit();
    editor.frames(2);
    assert!(!editor.app.should_exit(), "the editor would close");
    assert_eq!(Editor::last(&editor.take(), "state")["playing"], false);
}

/// The templates' levels are written the way the editor writes them, so the first save of a new
/// game changes only what the person changed.
#[test]
fn the_templates_levels_save_back_unchanged() {
    for level in [
        include_str!("../../../space3d-cli/templates/basic/assets/scene.ron"),
        include_str!("../../../space3d-cli/templates/3d/assets/scene.ron"),
    ] {
        let mut editor = Editor::new();
        editor.load(level);
        assert_eq!(Editor::last(&editor.take(), "loaded")["path"], "assets/scene.ron");
        assert_eq!(editor.save(), level);
    }
}
