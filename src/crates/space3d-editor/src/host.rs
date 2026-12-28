//! Host mode: the editor framed by a page (Studio) that hands it the scene and takes the saves, with
//! the messages of `space3d-editor-protocol`.
//!
//! [`Host`] acts on the messages, once a frame after the editor's own systems, and tells the page
//! what changed. Its parts: `file` loads and saves, `edit` changes the scene, `add` puts new things
//! into it, `view` is the camera and the grid, `keys` the keyboard, `told` what the page is told,
//! `line` how, `ids` finds the entities that the page means, `words` names undo steps, `frame` is the web
//! page that the editor is in, and `crash` tells the page around it when the editor stops for good.

mod add;
#[cfg(target_arch = "wasm32")]
mod crash;
mod edit;
mod file;
#[cfg(target_arch = "wasm32")]
mod frame;
mod ids;
mod keys;
mod line;
mod told;
mod view;
mod words;

#[cfg(target_arch = "wasm32")]
pub(crate) use crash::tell_the_page_of_a_crash;
#[cfg(target_arch = "wasm32")]
pub(crate) use frame::fill_frame;
pub(crate) use keys::{Pressed, read_keys};

use crate::camera::EditorCamera;
use crate::components::EditorInternal;
use crate::editor::{EditorState, Tools, with_registry, with_tools};
use crate::scene_ops;
use crate::sim::SimControl;
use crate::viewport::GizmoMode;
use edit::{New, Setting, Unfinished};
use file::Broken;
use line::Line;
use space3d_core::hecs::{Entity, World};
use space3d_core::{App, AppExit, Events, Stage, SystemCtx, Time};
use space3d_editor_protocol::{Command, Event, PROTOCOL, Request};
use space3d_render::{Camera3d, RenderTarget};
use space3d_scene::StableId;
use space3d_scene_outline::FileOrder;
use space3d_ui::{Console, DebugOverlay, Profiler};
use std::collections::VecDeque;
use told::{Hosts, Teller};
use view::View;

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
/// So many messages are acted on in one frame; the others wait for the next.
const MESSAGES_A_FRAME: usize = 256;
const READY: Event = Event::Ready {
    protocol: PROTOCOL,
    touch: true,
};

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
    // After the keys that open them.
    app.add_system_ordered(Stage::PreUpdate, i32::MAX, "editor::host::bare", keep_bare);
    app.add_system_ordered(Stage::Update, HOST_ORDER, "editor::host", move |sys| host.run(sys));
    app.add_system_ordered(Stage::Last, i32::MAX, "editor::host::stay", stay);
}

/// Nothing is drawn over the view when the page wants only that.
fn keep_bare(sys: &mut SystemCtx) {
    if !sys.resources.get::<EditorState>().is_some_and(|state| state.bare) {
        return;
    }
    if let Some(overlay) = sys.resources.get_mut::<DebugOverlay>() {
        overlay.visible = false;
    }
    if let Some(profiler) = sys.resources.get_mut::<Profiler>() {
        profiler.visible = false;
    }
    if let Some(console) = sys.resources.get_mut::<Console>() {
        console.visible = false;
    }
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

struct Host {
    line: Line,
    /// Received and not yet acted on.
    queue: VecDeque<Result<Request, String>>,
    /// `space3d:ready` was sent.
    ready: bool,
    /// The page said how the editor is to look.
    looked: bool,
    /// The file the scene came from, as the host names it.
    path: Option<String>,
    /// The order of that file's entities, which saves keep.
    order: FileOrder,
    broken: Option<Broken>,
    /// Loads so far.
    loads: u64,
    /// [`crate::EditorHistory::revision`] of what the host has.
    saved: (u64, u64),
    /// The page or the person asked to save while something was being dragged.
    save_waits: bool,
    unfinished: Unfinished,
    view: View,
    teller: Teller,
    /// A play session was running last frame.
    session: bool,
    /// Play switched the editor camera off; Stop switches it back on.
    restore_camera: bool,
}

impl Host {
    fn new(transport: impl HostTransport) -> Self {
        Self {
            line: Line::new(transport),
            queue: VecDeque::new(),
            ready: false,
            looked: false,
            path: None,
            order: FileOrder::default(),
            broken: None,
            loads: 0,
            saved: (0, 0),
            save_waits: false,
            unfinished: Unfinished::default(),
            view: View::default(),
            teller: Teller::default(),
            session: false,
            restore_camera: false,
        }
    }

    fn run(&mut self, sys: &mut SystemCtx) {
        let received = self.line.receive();
        self.queue
            .extend(received.iter().filter_map(|message| Request::parse(message)));
        with_tools(sys, |sys, t| {
            if !self.ready {
                self.ready = true;
                self.line.send(READY);
            }
            self.act_on_keys(sys, t);
            self.act_on_messages(sys, t);
            self.save_after_a_drag(sys, t);
            self.follow_play(sys, t);
            self.view.update(sys, t.state.is_playing());
            for problem in std::mem::take(&mut t.state.problems) {
                self.line.error(problem);
            }
            let hosts = Hosts {
                dirty: t.history.revision() != self.saved || t.state.gizmo.has_moved(sys.world),
                grid: self.view.grid,
                loads: self.loads,
                setting: self.unfinished.since().is_some(),
            };
            for event in self.teller.news(sys, t, &mut self.order, &hosts) {
                self.line.send(event);
            }
            self.line.end_frame();
        });
    }

    fn act_on_keys(&mut self, sys: &mut SystemCtx, t: &mut Tools) {
        for pressed in std::mem::take(&mut t.state.pressed) {
            match pressed {
                Pressed::Command(command) => {
                    if command == Command::Play && !t.state.is_playing() {
                        self.save_before_play(sys, t);
                    }
                    self.command(sys, t, command);
                }
                Pressed::Hide => self.edit(sys, t, |_, sys, t| {
                    edit::toggle_hidden(sys, t);
                    Ok(())
                }),
                Pressed::Shortcut(key) => self.line.send(Event::Shortcut { key: key.into() }),
            }
        }
        // The File menu, when there is one.
        if std::mem::take(&mut t.state.save_requested) {
            self.ask_to_save(sys, t);
        }
    }

    fn act_on_messages(&mut self, sys: &mut SystemCtx, t: &mut Tools) {
        let mut acted = 0;
        while acted < MESSAGES_A_FRAME
            && let Some(request) = self.queue.pop_front()
        {
            if is_outdated(&request, self.queue.front()) {
                continue;
            }
            acted += 1;
            match request {
                Err(why) => self.line.error(why),
                Ok(Request::Hello) => self.hello(sys),
                Ok(Request::Look { panels }) => {
                    self.looked = true;
                    t.state.bare = !panels;
                }
                Ok(Request::Load { path, text }) => {
                    self.load(sys, t, path, &text);
                    // The game's code takes the new entities in (`PreUpdate`) before anything else,
                    // so that a following Play remembers them complete.
                    return;
                }
                Ok(Request::Command(command)) => self.command(sys, t, command),
            }
        }
    }

    /// Tell everything again.
    fn hello(&mut self, sys: &mut SystemCtx) {
        self.line.send(READY);
        if let Some(broken) = &self.broken {
            let error = broken.error.clone();
            self.line.surely(error);
        } else if let Some(path) = self.path.clone() {
            let entities = with_registry(sys, |world, registry, _| {
                scene_ops::scene_entities(world, registry).len()
            });
            let entities = entities.unwrap_or_default();
            self.line.send(Event::Loaded { path, entities });
        }
        self.teller.again();
    }

    /// End what is being dragged where it is now, as one undo step, and save if that was waited for.
    fn settle(&mut self, sys: &mut SystemCtx, t: &mut Tools) {
        t.state.gizmo.finish(sys.world, t.history);
        self.unfinished.end(t);
        if self.save_waits {
            self.save(sys, t);
        }
    }

    /// Change the scene, unless the game runs on it. What is being dragged ends first.
    fn edit(
        &mut self,
        sys: &mut SystemCtx,
        t: &mut Tools,
        change: impl FnOnce(&mut Self, &mut SystemCtx, &mut Tools) -> Result<(), String>,
    ) {
        if t.state.is_playing() {
            self.line
                .error("Stop the game first: Stop puts the scene back, and the change would be lost");
            return;
        }
        self.settle(sys, t);
        if let Err(why) = change(self, sys, t) {
            self.line.error(why);
        }
        t.state.drop_gone(sys.world);
    }

    /// [`Self::edit`] for a change that may belong to the last undo step.
    fn go_on(
        &mut self,
        sys: &mut SystemCtx,
        t: &mut Tools,
        change: impl FnOnce(&mut Unfinished, f64, &mut SystemCtx, &mut Tools) -> Result<(), String>,
    ) {
        let now = now(sys);
        if t.state.is_playing() || t.state.gizmo.is_dragging() {
            self.edit(sys, t, |host, sys, t| change(&mut host.unfinished, now, sys, t));
        } else if let Err(why) = change(&mut self.unfinished, now, sys, t) {
            self.line.error(why);
        }
    }

    fn command(&mut self, sys: &mut SystemCtx, t: &mut Tools, command: Command) {
        let gizmo = &mut t.state.gizmo_settings;
        match command {
            Command::Translate => gizmo.mode = GizmoMode::Translate,
            Command::Rotate => gizmo.mode = GizmoMode::Rotate,
            Command::Scale => gizmo.mode = GizmoMode::Scale,
            Command::ToggleSpace => gizmo.space = gizmo.space.toggled(),
            Command::ToggleSnap => gizmo.snap = !gizmo.snap,
            Command::ToggleGrid => self.view.grid = !self.view.grid,
            Command::SnapStep { step } => {
                if let Err(why) = told::set_step(gizmo, step) {
                    self.line.error(why);
                }
            }
            Command::Focus | Command::FrameAll | Command::View { .. } => self.look(sys, t, &command),
            Command::Select { ids } => self.select(sys.world, t, &ids),
            Command::Save => self.ask_to_save(sys, t),
            Command::Play => {
                self.settle(sys, t);
                t.play(sys);
            }
            Command::Pause => t.pause(sys),
            Command::Stop => t.stop(sys),
            Command::Step => {
                self.settle(sys, t);
                t.step(sys, 1);
            }
            Command::Set {
                ids,
                component,
                path,
                value,
                last,
            } => self.go_on(sys, t, |unfinished, now, sys, t| {
                let entities = ids::all_of(sys.world, &ids)?;
                let setting = Setting {
                    component: &component,
                    path: &path,
                    value: New::Same(value),
                    last,
                };
                edit::set(sys, t, unfinished, now, &entities, setting)
            }),
            Command::SetEach {
                component,
                path,
                values,
                last,
            } => self.go_on(sys, t, |unfinished, now, sys, t| {
                let (ids, values): (Vec<String>, Vec<_>) = values.into_iter().map(|one| (one.id, one.value)).unzip();
                let entities = ids::each_of(sys.world, &ids)?;
                let setting = Setting {
                    component: &component,
                    path: &path,
                    value: New::Each(values),
                    last,
                };
                edit::set(sys, t, unfinished, now, &entities, setting)
            }),
            Command::AddComponent { ids, component } => self.go_on(sys, t, |unfinished, now, sys, t| {
                let entities = ids::all_of(sys.world, &ids)?;
                edit::add_component(sys, t, unfinished, now, &entities, &component)
            }),
            Command::RemoveComponent { ids, component } => self.go_on(sys, t, |unfinished, now, sys, t| {
                let entities = ids::all_of(sys.world, &ids)?;
                edit::remove_component(sys, t, unfinished, now, &entities, &component)
            }),
            command => self.edit(sys, t, |host, sys, t| host.change(sys, t, command)),
        }
    }

    /// The commands that are an undo step each, or take one back.
    fn change(&mut self, sys: &mut SystemCtx, t: &mut Tools, command: Command) -> Result<(), String> {
        match command {
            Command::Undo => {
                t.undo(sys);
            }
            Command::Redo => t.redo(sys),
            Command::Delete => t.delete_selected(sys),
            Command::Duplicate => {
                t.duplicate_selected(sys);
                self.place_last(sys.world, t.state.selection.as_slice());
            }
            Command::Add { kind, path, parent, at } => {
                let parent = parent.map(|id| ids::one(sys.world, &id)).transpose()?;
                let dropped = at.is_some();
                let added = add::add(sys, t, add::Wanted::new(kind, path, parent, at)?)?;
                self.place_last(sys.world, &[added]);
                self.view.show(sys, added, dropped);
            }
            Command::Rename { id, name } => {
                let e = ids::one(sys.world, &id)?;
                edit::rename(sys, t, e, &name)?;
            }
            Command::Parent { ids, parent } => {
                let entities = ids::all_of(sys.world, &ids)?;
                let parent = parent.map(|id| ids::one(sys.world, &id)).transpose()?;
                edit::put_under(sys, t, &entities, parent)?;
            }
            Command::Hide { ids, hidden } => {
                let entities = ids::all_of(sys.world, &ids)?;
                edit::hide(sys, t, &entities, hidden);
            }
            other => return Err(format!("{other:?} is not possible")),
        }
        Ok(())
    }

    /// New entities come last in the file, in the order they were made.
    fn place_last(&mut self, world: &World, new: &[Entity]) {
        for e in scene_ops::subtrees(world, new) {
            if let Ok(id) = world.get::<&StableId>(e) {
                self.order.place(*id);
            }
        }
    }

    fn select(&mut self, world: &World, t: &mut Tools, wanted: &[String]) {
        let (mut entities, unknown) = ids::look_up(world, wanted);
        if !unknown.is_empty() {
            self.line.error(ids::missing(&unknown));
            if entities.is_empty() {
                return;
            }
        }
        // Inside the editor the primary one is the last.
        let any = usize::from(!entities.is_empty());
        entities.rotate_left(any);
        t.state.select_all(entities);
    }

    /// Point the editor's camera at something.
    fn look(&mut self, sys: &mut SystemCtx, t: &Tools, command: &Command) {
        let Some(camera) = sys.resources.get_mut::<EditorCamera>() else {
            return;
        };
        if !camera.enabled && t.state.is_playing() {
            self.line
                .error("Stop the game first: the view is the game's own camera while it runs");
            return;
        }
        camera.enabled = true;
        match command {
            Command::Focus => view::focus(sys, t.state.selection.as_slice()),
            Command::View { axis } => view::look_along(sys, *axis),
            _ => view::frame_all(sys),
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
}

fn now(sys: &SystemCtx) -> f64 {
    sys.resources.get::<Time>().map_or(0.0, Time::elapsed_secs)
}

/// Whether the next message sets the same value again, in the middle of a drag. (Not when it is the
/// last of the drag: what that sets might be refused.)
fn is_outdated(request: &Result<Request, String>, next: Option<&Result<Request, String>>) -> bool {
    fn target(request: &Result<Request, String>) -> Option<impl PartialEq + '_> {
        let Ok(Request::Command(command)) = request else {
            return None;
        };
        match command {
            Command::Set {
                ids,
                component,
                path,
                last: false,
                ..
            } => Some((ids.iter().collect::<Vec<_>>(), component, path)),
            Command::SetEach {
                component,
                path,
                values,
                last: false,
            } => Some((values.iter().map(|one| &one.id).collect(), component, path)),
            _ => None,
        }
    }
    target(request).is_some_and(|this| next.and_then(target) == Some(this))
}
