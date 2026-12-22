//! Host mode: the editor framed by a page (Studio) that hands it the scene and takes the saves,
//! with the messages of `space3d-editor-protocol`.

use crate::camera::{EditorCamera, selection_bounds};
use crate::components::{EditorInternal, display_name, ensure_stable_id, find_by_id};
use crate::editor::{EditorState, Tools, with_registry, with_tools};
use crate::scene_ops::{self, AddKind};
use crate::sim::SimControl;
use crate::viewport::{GizmoMode, GizmoSpace};
use space3d_core::hecs::World;
use space3d_core::{App, AppExit, Events, Stage, SystemCtx, Transform};
use space3d_editor_protocol::{Command, Event, Kind, PROTOCOL, Request, Selection, Space, State, Tool};
use space3d_render::{Camera3d, RenderAssets, RenderTarget};
use space3d_scene::{Scene, SceneFormat, StableId};
use std::collections::{HashMap, VecDeque};

/// Where the host's messages come from and the editor's go: in a framed web page,
/// [`space3d_host_bridge::Parent`].
pub trait HostTransport: Send + 'static {
    /// The messages received since the last call, as JSON, oldest first.
    fn receive(&mut self) -> Vec<String>;
    /// Send a message, as JSON.
    fn send(&mut self, message: &str);
}

impl HostTransport for space3d_host_bridge::Parent {
    fn receive(&mut self) -> Vec<String> {
        space3d_host_bridge::Parent::receive(self)
    }

    fn send(&mut self, message: &str) {
        self.post(message);
    }
}

/// After the editor UI and the game's `Update` systems.
const HOST_ORDER: i32 = 1_000;

/// Put an editor app (with its `EditorPlugin` added and the game content set up) in host mode:
/// the scene comes from and goes back to `transport` instead of files, the editor camera is on
/// and the game is paused until Play. [`crate::editor_app`] does this in a framed web page.
pub fn connect_host(app: &mut App, transport: impl HostTransport) {
    if let Some(state) = app.resources.get_mut::<EditorState>() {
        state.set_hosted();
    }
    if let Some(camera) = app.resources.get_mut::<EditorCamera>() {
        camera.enabled = true;
    }
    if let Some(sim) = app.resources.get_mut::<SimControl>() {
        sim.pause();
    }
    let mut host = Host::new(transport);
    app.add_system_ordered(Stage::Update, HOST_ORDER, "editor::host", move |sys| host.run(sys));
    app.add_system_ordered(Stage::Last, i32::MAX, "editor::host::stay", stay);
}

/// A game that quits (older ones do on Escape) must not take the editor along: the frame would
/// be left dead. It stops playing instead.
fn stay(sys: &mut SystemCtx) {
    let quit = sys
        .resources
        .get_mut::<Events<AppExit>>()
        .is_some_and(|events| events.drain().count() > 0);
    if quit {
        with_tools(sys, |sys, t| t.stop(sys));
    }
}

/// Make the page's canvas fill the frame and follow its size.
#[cfg(target_arch = "wasm32")]
pub(crate) fn fill_frame() {
    const CSS: &str = "html,body{margin:0;padding:0;width:100%;height:100%;overflow:hidden}\
        canvas{position:fixed!important;left:0!important;top:0!important;width:100%!important;\
        height:100%!important;touch-action:none!important;outline:none!important}";
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let Ok(style) = document.create_element("style") else {
        return;
    };
    style.set_text_content(Some(CSS));
    if let Some(root) = document.document_element() {
        let _ = root.append_child(&style);
    }
    pass_focus_to_the_canvas();
}

/// Keys go to the canvas: hand it the focus when the page around focuses the frame.
#[cfg(target_arch = "wasm32")]
fn pass_focus_to_the_canvas() {
    use wasm_bindgen::{JsCast, closure::Closure};
    let Some(window) = web_sys::window() else {
        return;
    };
    let focus = Closure::<dyn FnMut()>::new(|| {
        let canvas = web_sys::window()
            .and_then(|window| window.document())
            .and_then(|document| document.query_selector("canvas").ok().flatten())
            .and_then(|canvas| canvas.dyn_into::<web_sys::HtmlElement>().ok());
        if let Some(canvas) = canvas {
            let _ = canvas.focus();
        }
    });
    let _ = window.add_event_listener_with_callback("focus", focus.as_ref().unchecked_ref());
    focus.forget();
}

struct Host<T> {
    transport: T,
    /// Received and not yet acted on.
    queue: VecDeque<String>,
    /// `space3d:ready` was sent.
    ready: bool,
    /// The file the scene came from, as the host names it.
    path: Option<String>,
    /// The order of that file's entities, which saves keep.
    order: HashMap<StableId, usize>,
    /// Why saving is refused: what is on screen is not the host's file.
    refuse_save: Option<String>,
    /// [`crate::EditorHistory::revision`] of what the host has.
    saved: (u64, u64),
    /// What the host was last told.
    state: Option<State>,
    selection: Option<Selection>,
    /// A play session was running last frame.
    session: bool,
    /// Play switched the editor camera off; Stop switches it back on.
    restore_camera: bool,
}

impl<T: HostTransport> Host<T> {
    fn new(transport: T) -> Self {
        Self {
            transport,
            queue: VecDeque::new(),
            ready: false,
            path: None,
            order: HashMap::new(),
            refuse_save: None,
            saved: (0, 0),
            state: None,
            selection: None,
            session: false,
            restore_camera: false,
        }
    }

    fn send(&mut self, event: Event) {
        self.transport.send(&event.to_json());
    }

    fn error(&mut self, message: impl Into<String>) {
        self.send(Event::Error {
            message: message.into(),
        });
    }

    fn run(&mut self, sys: &mut SystemCtx) {
        self.queue.extend(self.transport.receive());
        with_tools(sys, |sys, t| {
            if !self.ready {
                self.ready = true;
                self.send(Event::Ready { protocol: PROTOCOL });
            }
            // Ctrl+S, the File menu or a toolbar button.
            if std::mem::take(&mut t.state.save_requested) {
                self.save(sys, t);
            }
            while let Some(message) = self.queue.pop_front() {
                if self.handle(sys, t, &message) {
                    break;
                }
            }
            self.follow_play(sys, t);
            self.report(sys, t);
        });
    }

    /// Act on one message. `true`: leave the rest for the next frame.
    fn handle(&mut self, sys: &mut SystemCtx, t: &mut Tools, message: &str) -> bool {
        match Request::parse(message) {
            None => {}
            Some(Err(message)) => self.error(message),
            Some(Ok(Request::Hello)) => {
                self.send(Event::Ready { protocol: PROTOCOL });
                // And tell the rest again.
                self.state = None;
                self.selection = None;
            }
            Some(Ok(Request::Load { path, text })) => {
                self.load(sys, t, path, &text);
                // The game's code takes the new entities in (`PreUpdate`) before anything else,
                // so that a following Play remembers them complete.
                return true;
            }
            Some(Ok(Request::Command(command))) => self.command(sys, t, command),
        }
        false
    }

    fn load(&mut self, sys: &mut SystemCtx, t: &mut Tools, path: String, text: &str) {
        t.stop(sys);
        let loaded = Scene::from_bytes(text.as_bytes(), SceneFormat::from_path(&path))
            .map_err(|err| err.to_string())
            .and_then(|scene| {
                let spawned = with_registry(sys, |world, registry, resources| {
                    scene_ops::load_scene(world, registry, resources.get_mut::<RenderAssets>(), &scene)
                })
                .ok_or("no component registry")?
                .map_err(|err| err.to_string())?;
                Ok((scene, spawned.len()))
            });
        match loaded {
            Ok((scene, entities)) => {
                t.history.clear();
                t.state.select(None);
                t.free_unused_textures(sys);
                t.state.scene_path = path.clone();
                t.state.set_status(format!("loaded {path} ({entities} entities)"));
                self.order = scene.entities.iter().enumerate().map(|(i, e)| (e.id, i)).collect();
                self.path = Some(path.clone());
                self.refuse_save = None;
                self.saved = t.history.revision();
                self.send(Event::Loaded { path, entities });
            }
            Err(err) => {
                let message = format!("{path}: {err}");
                t.state.set_status(format!("load failed: {message}"));
                self.refuse_save = Some(format!(
                    "not saved: {path} could not be loaded, and saving would replace it"
                ));
                self.error(message);
            }
        }
    }

    fn save(&mut self, sys: &mut SystemCtx, t: &mut Tools) {
        if let Some(why) = self.refuse_save.clone() {
            t.state.set_status(why.clone());
            self.error(why);
            return;
        }
        // A scene never holds where the running game left things.
        t.stop(sys);
        t.history.end_merge();
        let path = self.path.clone().unwrap_or_else(|| t.state.scene_path.clone());
        match self.serialize(sys, &path) {
            Ok((text, session_only)) => {
                self.saved = t.history.revision();
                t.state.set_status(format!("saved {path}"));
                self.send(Event::Saved { path, text });
                if session_only > 0 {
                    self.error(format!(
                        "{session_only} entities have a mesh or texture that is not in the file \
                         (they need a MeshSource or TextureSource)"
                    ));
                }
            }
            Err(err) => {
                t.state.set_status(format!("save failed: {err}"));
                self.error(format!("save failed: {err}"));
            }
        }
    }

    /// The scene as the file's text, and how many entities have render state it cannot hold.
    fn serialize(&mut self, sys: &mut SystemCtx, path: &str) -> Result<(String, usize), String> {
        let (mut scene, session_only) = with_registry(sys, |world, registry, _| {
            let session_only = scene_ops::session_only_render_state(world, registry);
            scene_ops::save_scene(world, registry).map(|scene| (scene, session_only))
        })
        .ok_or("no component registry")?
        .map_err(|err| err.to_string())?;
        // The file's order, new entities after it: ids of removed entities get reused, so the
        // world's own order would move entities around in the file.
        scene
            .entities
            .sort_by_key(|e| self.order.get(&e.id).copied().unwrap_or(usize::MAX));
        self.order = scene.entities.iter().enumerate().map(|(i, e)| (e.id, i)).collect();
        let bytes = scene
            .to_bytes(SceneFormat::from_path(path))
            .map_err(|err| err.to_string())?;
        let mut text = String::from_utf8(bytes).map_err(|err| err.to_string())?;
        if !text.ends_with('\n') {
            text.push('\n');
        }
        Ok((text, session_only))
    }

    fn command(&mut self, sys: &mut SystemCtx, t: &mut Tools, command: Command) {
        match command {
            Command::Save => self.save(sys, t),
            Command::Undo => {
                t.undo(sys);
            }
            Command::Redo => t.redo(sys),
            Command::Play => t.play(sys),
            Command::Pause => t.pause(sys),
            Command::Stop => t.stop(sys),
            Command::Step => t.step(sys, 1),
            Command::Translate => t.state.gizmo_settings.mode = GizmoMode::Translate,
            Command::Rotate => t.state.gizmo_settings.mode = GizmoMode::Rotate,
            Command::Scale => t.state.gizmo_settings.mode = GizmoMode::Scale,
            Command::ToggleSpace => t.state.gizmo_settings.space = t.state.gizmo_settings.space.toggled(),
            Command::Focus => focus(sys, t),
            Command::Delete => t.delete_selected(sys),
            Command::Duplicate => t.duplicate_selected(sys),
            Command::Add { kind } => t.add(sys, add_kind(kind), None),
            Command::Select { id } => {
                let found = serde_json::from_value::<StableId>(serde_json::Value::String(id.clone()))
                    .ok()
                    .and_then(|stable| find_by_id(sys.world, stable));
                match found {
                    Some(entity) => t.state.select(Some(entity)),
                    None => self.error(format!("no entity has the id {id}")),
                }
            }
        }
    }

    /// Play shows the game through its own camera; Stop gives the editor's view back.
    fn follow_play(&mut self, sys: &mut SystemCtx, t: &mut Tools) {
        let session = t.state.is_playing();
        if session == self.session {
            return;
        }
        self.session = session;
        let has_camera = sys
            .world
            .query::<&Camera3d>()
            .without::<&EditorInternal>()
            .iter()
            .any(|c| c.active && c.target == RenderTarget::Primary);
        let Some(camera) = sys.resources.get_mut::<EditorCamera>() else {
            return;
        };
        if session {
            if camera.enabled && has_camera {
                camera.enabled = false;
                self.restore_camera = true;
            }
        } else if std::mem::take(&mut self.restore_camera) {
            camera.enabled = true;
        }
    }

    /// Send the state and the selection when they changed.
    fn report(&mut self, sys: &mut SystemCtx, t: &mut Tools) {
        let playing = t.state.is_playing();
        let paused = playing && sys.resources.get::<SimControl>().is_none_or(|s| s.is_paused());
        let state = State {
            playing,
            paused,
            dirty: t.history.revision() != self.saved,
            can_undo: t.can_undo(),
            can_redo: t.history.can_redo(),
            tool: match t.state.gizmo_settings.mode {
                GizmoMode::Translate => Tool::Translate,
                GizmoMode::Rotate => Tool::Rotate,
                GizmoMode::Scale => Tool::Scale,
            },
            space: match t.state.gizmo_settings.space {
                GizmoSpace::Local => Space::Local,
                GizmoSpace::World => Space::World,
            },
        };
        if self.state != Some(state) {
            self.state = Some(state);
            self.send(Event::State(state));
        }
        let selection = selection_of(sys.world, t);
        // While the game runs only a new selection is news: what moves would be a message a frame.
        let changed = match &self.selection {
            None => true,
            Some(last) if playing && !paused => last.ids != selection.ids,
            Some(last) => *last != selection,
        };
        if changed {
            self.selection = Some(selection.clone());
            self.send(Event::Selection(selection));
        }
    }
}

fn focus(sys: &mut SystemCtx, t: &mut Tools) {
    let assets = sys.resources.get::<RenderAssets>();
    let Some((center, radius)) = selection_bounds(sys.world, assets, t.state.selection.as_slice()) else {
        return;
    };
    if let Some(camera) = sys.resources.get_mut::<EditorCamera>() {
        camera.enabled = true;
        camera.focus(center, radius);
    }
}

fn add_kind(kind: Kind) -> AddKind {
    match kind {
        Kind::Empty => AddKind::Empty,
        Kind::Cube => AddKind::Cube,
        Kind::Sphere => AddKind::Sphere,
        Kind::Plane => AddKind::Plane,
        Kind::DirectionalLight => AddKind::DirectionalLight,
        Kind::PointLight => AddKind::PointLight,
        Kind::Camera => AddKind::Camera,
    }
}

fn selection_of(world: &mut World, t: &Tools) -> Selection {
    let Some(primary) = t.state.selected else {
        return Selection::default();
    };
    let ids = t
        .state
        .selection
        .as_slice()
        .iter()
        .filter_map(|&e| ensure_stable_id(world, e))
        .map(|id| id.to_string())
        .collect();
    // Rounded: the host shows it, and a resting body should not count as moving.
    let round = |v: f32| (v * 1000.0).round() / 1000.0;
    let position = world
        .get::<&Transform>(primary)
        .map(|transform| transform.translation.to_array().map(round).to_vec())
        .unwrap_or_default();
    Selection {
        ids,
        name: display_name(world, primary),
        position,
    }
}
