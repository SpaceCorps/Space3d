//! The engine plugin behind a C# game.
//!
//! The engine keeps the loop. On each fixed tick, after the physics step, [`BridgePlugin`] writes one
//! block of numbers (input, events, one row for each thing), lets the [`Rules`] run, and then does the
//! commands and reads the rows that C# changed. While the rules run they may ask [`call`]. An
//! [`Extension`] adds commands and calls of its own; a program can add several. When a phone's app
//! leaves the screen and comes back, the rules run for that news alone (`Header::app_state`).

mod calls;
mod commands;
mod extension;
mod hud;
mod keys;
mod region;
mod words;

pub use extension::{Extension, extend};
pub use hud::Text;
pub use keys::{binding, press};
pub use region::Region;
pub use space3d_dotnet_wire::Counts;
pub use words::{Reader, Writer};

use space3d::assets::AssetServer;
use space3d::audio::{Audio, Fade, SoundId, StaticSoundData};
use space3d::core::hecs::Entity;
use space3d::core::{App, BackgroundHooks, EventReader, Events, Plugin, Stage, SystemCtx, Time};
use space3d::glam::{UVec2, Vec2};
use space3d::level_assets::{FileState, LevelAssets};
use space3d::physics::{CollisionEvent, Physics};
use space3d::platform::touch_pointer::TouchMouse;
use space3d::platform::{ActionMap, ActionState, Input};
use space3d::render::{AmbientLight, RenderAssets, Renderer};
use space3d::scene::ComponentRegistry;
use space3d::ui::{EguiContext, UiAppExt};
use space3d_dotnet_buttons::{Button, Buttons};
use space3d_dotnet_files::GameFiles;
use space3d_dotnet_rows::Slots;
use space3d_dotnet_scenes::{Meshes, SceneFile};
use space3d_dotnet_wire::{self as wire, Event, Header};
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ptr::NonNull;
use std::sync::{Arc, Mutex};
use web_time::Instant;

/// Events that may wait for a later tick: a second of the most that a tick can take.
const MOST_WAITING: usize = 60 * wire::MAX_EVENTS as usize;

/// The other half. Both functions answer 0, or something else when the game has to stop.
pub trait Rules: Send + 'static {
    /// A new game: controls, first scene.
    fn start(&mut self) -> i32;
    /// One fixed tick. When `Header::app_state` says that the app left the screen or came back, it is no tick but
    /// that news.
    fn tick(&mut self) -> i32;
}

/// `Resources` wants `Sync`; the rules are only reached through `&mut`.
struct TheRules(Mutex<Option<Box<dyn Rules>>>);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    /// Nothing to play yet, or the game stopped after an error.
    #[default]
    Idle,
    /// Begin a game before the next tick.
    Begin,
    Playing,
}

/// Everything the bridge knows (an engine resource).
pub struct Bridge {
    /// The shared memory.
    pub region: Region,
    /// Which thing is in which slot.
    pub slots: Slots,
    /// Texts on the screen, by name.
    pub texts: BTreeMap<String, Text>,
    /// Buttons on the screen.
    pub buttons: Buttons,
    /// C# asked to close the game. A shell that can do that takes it.
    pub quit: bool,
    /// Costs and counts.
    pub numbers: Box<Counts>,
    /// What went wrong while the game plays on, for the person who makes it. The shells take it.
    pub problems: Vec<String>,
    hash: u64,
    files: GameFiles,
    /// Files that came since the last game began: the engine may have shown an older one.
    fresh: Vec<String>,
    /// Models and pictures that the engine still loads.
    loading: Vec<String>,
    /// The answer to the last question about a scene file, and which file it was.
    described: (String, Vec<u8>),
    /// Events that no tick has seen yet, because there were too many.
    waiting: VecDeque<Event>,
    scenes: HashMap<String, Arc<SceneFile>>,
    sounds: HashMap<String, StaticSoundData>,
    playing: Vec<SoundId>,
    meshes: Meshes,
    registry: ComponentRegistry,
    state: State,
    /// The app is off the screen, and C# was told so.
    away: bool,
    tick: u32,
    /// Actions below this one can be bound.
    bound: u32,
    /// One bit for each stick that a finger moves too.
    dragged: u32,
    /// Where the mouse was last: it stays there when it leaves the window.
    mouse: Vec2,
    /// Presses and releases that no tick has seen yet. A press lasts one frame in the engine, and a
    /// frame can have no tick, or several.
    edges: [u32; wire::MAX_ACTIONS as usize],
    /// The same for the input that a multiplayer game sends: its samples and its ticks take them apart.
    sampled: [u32; wire::MAX_ACTIONS as usize],
    events: EventReader,
}

impl Default for Bridge {
    fn default() -> Self {
        Self {
            region: Region::default(),
            slots: Slots::default(),
            texts: BTreeMap::new(),
            buttons: Buttons::default(),
            quit: false,
            numbers: Box::default(),
            problems: Vec::new(),
            hash: wire::layout_hash(),
            files: GameFiles::default(),
            fresh: Vec::new(),
            loading: Vec::new(),
            described: Default::default(),
            waiting: VecDeque::new(),
            scenes: HashMap::new(),
            sounds: HashMap::new(),
            playing: Vec::new(),
            meshes: Meshes::default(),
            registry: space3d_dotnet_scenes::registry(),
            state: State::Idle,
            away: false,
            tick: 0,
            bound: 0,
            dragged: 0,
            mouse: Vec2::ZERO,
            edges: [0; wire::MAX_ACTIONS as usize],
            sampled: [0; wire::MAX_ACTIONS as usize],
            events: EventReader::default(),
        }
    }
}

impl Bridge {
    /// Give the game a file (`assets/scene.ron`). A file with the same path is replaced.
    pub fn file(&mut self, path: &str, bytes: Vec<u8>) {
        // All scenes: the size of a model is in them.
        self.scenes.clear();
        self.sounds.remove(path);
        self.files.insert(path, bytes);
        self.fresh.push(path.into());
    }

    /// Begin the game, again if one is running, before the next tick.
    pub fn begin(&mut self) {
        self.state = State::Begin;
    }

    /// Whether a game runs.
    pub fn is_playing(&self) -> bool {
        self.state == State::Playing
    }

    /// Fixed ticks since the game began.
    pub fn ticks(&self) -> u32 {
        self.tick
    }

    /// Show what was pressed and released since the last sample, and where the mouse is, before C# samples the
    /// input that a multiplayer game sends.
    pub fn sample_input(&mut self, input: Option<&Input>) {
        self.mouse = input.and_then(Input::mouse_position).unwrap_or(self.mouse);
        let mouse = self.mouse;
        let header = self.region.header();
        (header.mouse_x, header.mouse_y) = (mouse.x, mouse.y);
        let bound = self.bound as usize;
        for (action, edges) in self.region.actions()[..bound].iter_mut().zip(&mut self.sampled) {
            action.bits = action.bits & wire::HELD | std::mem::take(edges);
        }
    }

    /// Forget what was pressed for the samples: nobody takes them.
    pub fn skip_samples(&mut self) {
        self.sampled = Default::default();
    }

    /// Tell the person about something that does not stop the game.
    pub fn problem(&mut self, text: String) {
        space3d::tracing::error!("{text}");
        // One is enough: a sound can be missing in every tick.
        if self.problems.len() < 20 && !self.problems.contains(&text) {
            self.problems.push(text);
        }
    }

    fn bytes(&self, path: &str) -> Result<Arc<[u8]>, String> {
        self.files.get(path).ok_or(format!("there is no file {path}"))
    }

    fn scene(&mut self, path: &str) -> Result<Arc<SceneFile>, String> {
        if let Some(file) = self.scenes.get(path) {
            return Ok(file.clone());
        }
        let bytes = self.bytes(path)?;
        let text = std::str::from_utf8(&bytes).map_err(|_| format!("{path} is not text"))?;
        let file = SceneFile::read(text, &self.registry, &self.files).map_err(|err| format!("{path}: {err}"))?;
        let file = Arc::new(file);
        self.scenes.insert(path.into(), file.clone());
        Ok(file)
    }

    fn sound(&mut self, path: &str) -> Result<StaticSoundData, String> {
        if let Some(sound) = self.sounds.get(path) {
            return Ok(sound.clone());
        }
        let sound = space3d::audio::decode(self.bytes(path)?.to_vec()).map_err(|err| err.to_string())?;
        self.sounds.insert(path.into(), sound.clone());
        Ok(sound)
    }
}

fn action_name(action: u32, part: u32) -> String {
    format!("csharp.{action}.{part}")
}

/// Adds the [`Bridge`] and its systems. The engine's `PhysicsPlugin` must come before it, so that C#
/// sees each step's result.
pub struct BridgePlugin {
    rules: Cell<Option<Box<dyn Rules>>>,
}

impl BridgePlugin {
    /// A bridge to these rules.
    pub fn new(rules: impl Rules) -> Self {
        Self {
            rules: Cell::new(Some(Box::new(rules))),
        }
    }
}

impl Plugin for BridgePlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(TheRules(Mutex::new(self.rules.take())));
        app.init_resource::<Bridge>();
        let files = app.resources.expect::<Bridge>().files.clone();
        if let Some(server) = app.resources.get_mut::<AssetServer>() {
            server.set_default_source(files);
        }
        // After the engine has read the actions of this frame.
        app.add_system_ordered(Stage::PreUpdate, 10, "csharp::begin", begin);
        app.add_system_ordered(Stage::PreUpdate, 11, "csharp::input", collect_input);
        app.add_system_named(Stage::FixedUpdate, "csharp::tick", tick);
        app.add_ui_system(hud::draw);
        app.add_system_named(Stage::Last, "csharp::count", count);
        app.resources.init::<BackgroundHooks>().add_system(background);
    }
}

thread_local! {
    /// The context of the system that is letting the rules run right now, and only then.
    static CONTEXT: Cell<Option<NonNull<SystemCtx<'static>>>> = const { Cell::new(None) };
}

/// Let the other half run. It may come back through [`call`] while it does.
fn enter(ctx: &mut SystemCtx, run: impl FnOnce(&mut dyn Rules) -> i32) -> i32 {
    let mut rules = ctx
        .resources
        .expect_mut::<TheRules>()
        .0
        .get_mut()
        .expect("no thread panicked")
        .take();
    let Some(inner) = rules.as_deref_mut() else {
        return 1;
    };
    let code = during(ctx, || run(inner));
    *ctx.resources
        .expect_mut::<TheRules>()
        .0
        .get_mut()
        .expect("no thread panicked") = rules;
    code
}

/// Run C# from the system of `ctx`: while `run` does, C# may make direct calls ([`call`]).
pub fn during<R>(ctx: &mut SystemCtx, run: impl FnOnce() -> R) -> R {
    // `ctx` is not touched below until `run` is back, so `call` has it alone.
    let pointer = NonNull::from(&mut *ctx).cast::<SystemCtx<'static>>();
    let before = CONTEXT.replace(Some(pointer));
    let result = run();
    CONTEXT.set(before);
    result
}

/// A direct call from C#: the request is in the call part of the [`Region`], and so is the answer.
/// Gives the length of the answer, or minus the length of an error text.
pub fn call(op: u32, length: u32) -> i32 {
    // Taken out, so a call inside a call (there is none) would find nothing and not a second `&mut`.
    let Some(mut pointer) = CONTEXT.take() else {
        return i32::MIN;
    };
    // SAFETY: `during` put it there, is still below us on this thread's stack, and does not use the
    // context until C# is back.
    let ctx = unsafe { pointer.as_mut() };
    let request = {
        let buffer = ctx.resources.expect_mut::<Bridge>().region.call();
        buffer[..(length as usize).min(wire::CALL_BYTES as usize)].to_vec()
    };
    let mut answer = calls::answer(ctx, op, &request);
    if answer
        .as_ref()
        .is_ok_and(|bytes| bytes.len() > wire::CALL_BYTES as usize)
    {
        answer = Err("the answer is too long".into());
    }
    let (sign, bytes) = match answer {
        Ok(bytes) => (1, bytes),
        Err(mut text) => {
            text.truncate(text.floor_char_boundary(wire::CALL_BYTES as usize));
            (-1, text.into_bytes())
        }
    };
    ctx.resources.expect_mut::<Bridge>().region.call()[..bytes.len()].copy_from_slice(&bytes);
    CONTEXT.set(Some(pointer));
    sign * bytes.len() as i32
}

/// Let the engine load the files again that came in the place of others.
fn show_again(shown: &mut LevelAssets, fresh: &[String], files: &GameFiles) {
    let is_model = |path: &&String| [".glb", ".gltf", ".obj"].iter().any(|end| path.ends_with(end));
    for path in fresh {
        shown.reload(path);
    }
    // A picture or a buffer can be a part of any model that is written in several files.
    if fresh
        .iter()
        .any(|path| !is_model(&path) && !path.ends_with(".ron") && !path.ends_with(".wav"))
    {
        for path in files.paths().iter().filter(is_model) {
            shown.reload(path);
        }
    }
}

/// Clear the world and let C# set up a new game.
fn begin(ctx: &mut SystemCtx) {
    if ctx.resources.expect::<Bridge>().state != State::Begin {
        return;
    }
    // Before the world is cleared: an extension may have things of its own in it.
    extension::begin(ctx);
    let all: Vec<Entity> = ctx.world.iter().map(|entity| entity.entity()).collect();
    for entity in all {
        let _ = ctx.world.despawn(entity);
    }
    // A fresh physics world: the same game played again has to go the same way.
    ctx.resources.insert(Physics::default());
    ctx.resources.insert(AmbientLight::default());
    let playing = std::mem::take(&mut ctx.resources.expect_mut::<Bridge>().playing);
    if let Some(audio) = ctx.resources.get_mut::<Audio>() {
        for sound in playing {
            audio.stop(sound, Fade::IMMEDIATE);
        }
    }
    let map = ctx.resources.expect_mut::<ActionMap>();
    let ours: Vec<String> = map
        .actions()
        .filter(|name| name.starts_with("csharp."))
        .map(str::to_owned)
        .collect();
    for name in ours {
        map.unbind(&name);
    }
    ctx.resources.scope::<Bridge, _>(|resources, bridge| {
        if let Some(events) = resources.get::<Events<CollisionEvent>>() {
            let _ = bridge.events.read(events).count();
        }
        bridge.slots.clear();
        bridge.texts.clear();
        bridge.buttons.clear();
        (bridge.quit, bridge.away) = (false, false);
        bridge.waiting.clear();
        bridge.problems.clear();
        bridge.loading.clear();
        let fresh = std::mem::take(&mut bridge.fresh);
        if let Some(shown) = resources.get_mut::<LevelAssets>() {
            show_again(shown, &fresh, &bridge.files);
        }
        bridge.edges = Default::default();
        bridge.sampled = Default::default();
        (bridge.tick, bridge.bound, bridge.dragged) = (0, 0, 0);
        bridge.state = State::Playing;
        let rows = bridge.region.rows(wire::MAX_ROWS);
        rows.fill(Default::default());
    });
    pack(ctx);
    let code = enter(ctx, |rules| rules.start());
    take(ctx, code);
}

/// How far a finger goes until the stick is at its end, as a part of the window's shorter side.
const DRAG: f32 = 0.12;

/// Where the first finger that is no button's holds the stick: right and up, 1 at the end and more beyond it.
fn finger(input: &Input, buttons: &Buttons) -> Vec2 {
    let whole = DRAG * input.window_size().min_element().max(1.0);
    let finger = input.touches().iter().find(|finger| !buttons.claims(finger.id));
    finger.map_or(Vec2::ZERO, |finger| {
        (finger.position - finger.start) / whole * Vec2::new(1.0, -1.0)
    })
}

/// Keep what was pressed and released until a tick has seen it.
fn collect_input(ctx: &mut SystemCtx) {
    // Where the texts stand, which a phone keeps inside its camera cutout; without a UI, the whole window.
    let ui = ctx.resources.get::<EguiContext>().map(|egui| {
        let (area, ppp) = (egui.ctx().content_rect(), egui.pixels_per_point());
        let area = [
            Vec2::new(area.min.x, area.min.y) * ppp,
            Vec2::new(area.max.x, area.max.y) * ppp,
        ];
        (area, ppp)
    });
    ctx.resources.scope::<Bridge, _>(|resources, bridge| {
        let Some(state) = resources.get::<ActionState>() else {
            return;
        };
        let input = resources.get::<Input>();
        if let Some(input) = input {
            let (area, ppp) = ui.unwrap_or(([Vec2::ZERO, input.window_size()], 1.0));
            bridge.buttons.place(area, ppp);
            bridge.buttons.read(input);
        }
        let finger = input.map_or(Vec2::ZERO, |input| finger(input, &bridge.buttons));
        for action in 0..bridge.bound {
            let button = state.get(&action_name(action, wire::PART_BUTTON));
            let screen = bridge.buttons.of(action).map(Button::state).unwrap_or_default();
            let part = |part| state.value(&action_name(action, part));
            let mut edges = 0;
            edges |= if button.just_pressed || screen.pressed {
                wire::PRESSED
            } else {
                0
            };
            edges |= if button.just_released || screen.released {
                wire::RELEASED
            } else {
                0
            };
            bridge.edges[action as usize] |= edges;
            bridge.sampled[action as usize] |= edges;
            let row = &mut bridge.region.actions()[action as usize];
            row.x = button.value.max(f32::from(screen.held)) + part(wire::PART_RIGHT) - part(wire::PART_LEFT);
            row.y = part(wire::PART_UP) - part(wire::PART_DOWN);
            row.bits = if button.pressed || screen.held { wire::HELD } else { 0 };
            if bridge.dragged & 1 << action != 0 {
                row.x += finger.x;
                row.y += finger.y;
            }
        }
    });
    // A finger on a button is no mouse and no part of a gesture.
    let buttons: Vec<[Vec2; 2]> = ctx.resources.expect::<Bridge>().buttons.rects().collect();
    if let Some(touch) = ctx.resources.get_mut::<TouchMouse>() {
        touch.controls = buttons;
    }
}

/// The app leaves the screen (`away`) or comes back: C# is told at once, as on a phone no frame runs in between, and
/// its commands are done. What only a frame does, such as sending over the network, waits for one.
fn background(ctx: &mut SystemCtx, away: bool) {
    let world = &mut *ctx.world;
    let Some(bridge) = ctx.resources.get_mut::<Bridge>() else {
        return;
    };
    // The first resume is the start of the app, and nothing left the screen before it.
    if !bridge.is_playing() || bridge.away == away {
        return;
    }
    bridge.away = away;
    // The rows afresh. A web page has its own copy of the memory and takes this one over it, and here a slot that
    // got a new thing in the last tick still has the old one's row. Events and presses wait for a tick.
    let rows_used = bridge.slots.used();
    bridge.slots.pack(world, bridge.region.rows(rows_used));
    let header = bridge.region.header();
    header.rows_used = rows_used;
    header.app_state = if away { wire::APP_PAUSED } else { wire::APP_RESUMED };
    let code = enter(ctx, |rules| rules.tick());
    take(ctx, code);
}

/// Write everything that C# sees.
fn pack(ctx: &mut SystemCtx) {
    let world = &mut *ctx.world;
    ctx.resources.scope::<Bridge, _>(|resources, bridge| {
        let time = resources.expect::<Time>();
        if let Some(events) = resources.get::<Events<CollisionEvent>>() {
            for event in bridge.events.read(events) {
                let (a, b) = event.entities();
                let (Some(a), Some(b)) = (bridge.slots.of(world, a), bridge.slots.of(world, b)) else {
                    continue;
                };
                bridge.waiting.push_back(Event {
                    kind: if event.is_started() {
                        wire::TOUCH_BEGAN
                    } else {
                        wire::TOUCH_ENDED
                    },
                    a_slot: a.0,
                    a_generation: a.1,
                    b_slot: b.0,
                    b_generation: b.1,
                    spare: 0,
                });
            }
        }
        // More than fit into one tick come with the next ones, in order.
        let used = bridge.waiting.len().min(wire::MAX_EVENTS as usize);
        for (place, event) in bridge.region.events().iter_mut().zip(bridge.waiting.drain(..used)) {
            *place = event;
        }
        if bridge.waiting.len() > MOST_WAITING {
            bridge.waiting.clear();
            bridge.problem(format!(
                "More than {MOST_WAITING} touches waited to be told, so they were forgotten: too many things touch at once."
            ));
        }
        let bound = bridge.bound as usize;
        for (action, edges) in bridge.region.actions()[..bound].iter_mut().zip(&mut bridge.edges) {
            action.bits = action.bits & wire::HELD | std::mem::take(edges);
        }
        let input = resources.get::<Input>();
        bridge.mouse = input.and_then(Input::mouse_position).unwrap_or(bridge.mouse);
        // The picture that is drawn; without a graphics card, the window.
        let size = resources.get::<Renderer>().map_or_else(
            || input.map_or(Vec2::ZERO, Input::window_size),
            |renderer| UVec2::from(renderer.size()).as_vec2(),
        );
        let rows_used = bridge.slots.used();
        bridge.slots.pack(world, bridge.region.rows(rows_used));
        let hash = bridge.hash;
        *bridge.region.header() = Header {
            hash_low: hash as u32,
            hash_high: (hash >> 32) as u32,
            tick: bridge.tick,
            frame: time.frame as u32,
            step: time.fixed_delta_secs(),
            rows_used,
            events_used: used as u32,
            events_waiting: bridge.waiting.len() as u32,
            mouse_x: bridge.mouse.x,
            mouse_y: bridge.mouse.y,
            width: size.x,
            height: size.y,
            app_state: wire::APP_RUNS,
        };
    });
}

/// Do what C# asked for. After an error the game stands still, and what C# asked for since the last
/// flush is not done. (A flush comes when the commands of a tick are more than fit, and with `FLUSH`.)
fn take(ctx: &mut SystemCtx, code: i32) {
    if code != 0 {
        let bridge = ctx.resources.expect_mut::<Bridge>();
        bridge.state = State::Idle;
        let _ = bridge.region.take_commands();
        return;
    }
    let start = Instant::now();
    commands::run(ctx);
    let between = Instant::now();
    let world = &mut *ctx.world;
    let bridge = ctx.resources.expect_mut::<Bridge>();
    let out = *bridge.region.out();
    if out.rows_changed != 0 {
        bridge.slots.apply(world, bridge.region.rows(out.rows_used));
    }
    bridge.numbers.commands = (between - start).as_secs_f64() * 1e3;
    bridge.numbers.rows = between.elapsed().as_secs_f64() * 1e3;
}

fn tick(ctx: &mut SystemCtx) {
    if !ctx.resources.expect::<Bridge>().is_playing() {
        return;
    }
    let start = Instant::now();
    pack(ctx);
    let between = Instant::now();
    let code = enter(ctx, |rules| rules.tick());
    let rules = between.elapsed();
    let frame = ctx.time().update_duration.as_secs_f64() * 1e3;
    let bridge = ctx.resources.expect_mut::<Bridge>();
    bridge.tick += 1;
    bridge.numbers.pack = (between - start).as_secs_f64() * 1e3;
    bridge.numbers.rules = rules.as_secs_f64() * 1e3;
    bridge.numbers.ticks += 1.0;
    bridge.numbers.frame = frame;
    take(ctx, code);
}

fn count(ctx: &mut SystemCtx) {
    let entities = ctx.world.len();
    ctx.resources.scope::<Bridge, _>(|resources, bridge| {
        let numbers = &mut *bridge.numbers;
        numbers.things = bridge.slots.count() as f64;
        numbers.entities = f64::from(entities);
        numbers.bodies = resources.get::<Physics>().map_or(0, Physics::body_count) as f64;
        numbers.meshes = resources.get::<RenderAssets>().map_or(0, RenderAssets::mesh_count) as f64;
        numbers.sounding = resources.get::<Audio>().map_or(0, Audio::active_sounds) as f64;
        numbers.stale = bridge.slots.stale as f64;
        numbers.not_finite = bridge.slots.not_finite as f64;
        let Some(shown) = resources.get::<LevelAssets>() else {
            return;
        };
        let mut failed = Vec::new();
        bridge.loading.retain(|path| match shown.state(path) {
            None | Some(FileState::Loading) => true,
            Some(FileState::Ready) => false,
            Some(FileState::Failed(reason)) => {
                failed.push(format!("{path} cannot be shown: {reason}"));
                false
            }
        });
        for text in failed {
            bridge.problem(text);
        }
    });
}
