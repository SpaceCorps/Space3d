//! A window around the bridge, for the player of C# games on a desktop (`dotnet/src/Space3d.Player`).
//!
//! The engine runs its own loop on the thread that calls [`run`]: macOS wants the program's first thread, and
//! Windows wants it too, as a single-threaded apartment. At the start of every frame it asks the [`Shell`] what
//! it wants. With `SPACE3D_HEADLESS` there is no window and the same loop draws offscreen.
//!
//! On a phone a finger is the mouse too, and the UI stays clear of the camera's cutout, at the size the phone
//! gives text.
#![cfg(not(target_arch = "wasm32"))]

use space3d::core::{AppExit, SystemCtx};
use space3d::level_assets::LevelAssetsPlugin;
use space3d::prelude::*;
use space3d::render::Renderer;
use space3d::ui::{UiAppExt, egui};
use space3d_dotnet_host::{Bridge, BridgePlugin, Rules, press};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// An app on a phone or a tablet.
const PHONE: bool = cfg!(any(target_os = "android", target_os = "ios"));
/// The shorter side of a phone's screen in the points of the UI: about what Android and iOS call it.
const PHONE_POINTS: f32 = 420.0;

/// The program around the game.
pub trait Shell: Send + 'static {
    /// Once at the start of every frame, on the thread that runs the window. False closes it.
    fn frame(&mut self, mail: &mut Mail) -> bool;
}

/// What the shell is told, and what it asks for. The bridge gets it after the call, before the tick of the frame.
#[derive(Debug, Default)]
pub struct Mail {
    /// Ticks since the game began.
    pub ticks: u32,
    /// What went wrong while the game played on. The shell takes them.
    pub problems: VecDeque<String>,
    /// Files for the game.
    pub files: Vec<(String, Vec<u8>)>,
    /// Begin the game, again if one runs.
    pub begin: bool,
    /// Keys and mouse buttons to press or release, as a player would.
    pub keys: Vec<(String, bool)>,
    /// Where to move the mouse, in pixels from the top left, as a player would.
    pub mouse: Option<Vec2>,
    /// Text over the picture, until it is changed. Empty shows nothing.
    pub message: String,
}

/// The text over the picture (an engine resource).
#[derive(Default)]
struct Message(String);

/// An app with a window, files, sound and the bridge to `rules`. The window is not open yet: the game gets its
/// files through the [`Bridge`], which [`Bridge::begin`] starts with the first frame. `before` adds what has to come
/// before the bridge: the network client of a multiplayer game, or nothing.
pub fn new(title: &str, rules: impl Rules, before: impl FnOnce(&mut App)) -> App {
    let mut plugins = DefaultPlugins::new().window(WindowPlugin {
        title: title.into(),
        touch_as_mouse: PHONE,
        ..WindowPlugin::default()
    });
    if let Some(ui) = plugins.ui.as_mut().filter(|_| PHONE) {
        ui.inside_safe_area = true;
        ui.short_side_points = Some(PHONE_POINTS);
        // A tablet has the room: the size its system asks for, not a phone's made large.
        ui.short_side_only_shrinks = true;
    }
    if let Some(assets) = &mut plugins.assets {
        // The files come from the shell, never from a folder that happens to be there.
        assets.hot_reload = false;
    }
    let mut app = App::new();
    app.add_plugin(plugins);
    app.add_plugin(LevelAssetsPlugin::default());
    before(&mut app);
    app.add_plugin(BridgePlugin::new(rules));
    app
}

/// Open the window of an app of [`new`] and run until it is closed (or `SPACE3D_EXIT_AFTER_FRAMES` or the last
/// `SPACE3D_SCREENSHOT` ends it). An error says that there was no window to run in.
pub fn run(mut app: App, mut shell: impl Shell) -> Result<(), String> {
    let headless = DefaultPlugins::headless_from_env((1280, 720)).is_some();
    let (ran, blind) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
    let (frames, unseen) = (ran.clone(), blind.clone());
    app.insert_resource(Message::default());
    let mut mail = Mail::default();
    app.add_system_ordered(Stage::PreUpdate, -100, "csharp::shell", move |ctx| {
        // Without a window system the engine plays on, unseen; a player wants to know.
        if !frames.swap(true, Relaxed) && !headless && ctx.resources.get::<Renderer>().is_none() {
            unseen.store(true, Relaxed);
            ctx.send(AppExit);
            return;
        }
        ask(ctx, &mut shell, &mut mail);
    });
    app.add_ui_system(show);
    app.run();
    match (ran.load(Relaxed), blind.load(Relaxed)) {
        (true, false) => Ok(()),
        _ => Err("No window could be opened: is there a screen, and a driver for the graphics card?".into()),
    }
}

/// One frame of the shell: tell it what there is, then do what it asks for.
fn ask(ctx: &mut SystemCtx, shell: &mut impl Shell, mail: &mut Mail) {
    let bridge = ctx.resources.expect_mut::<Bridge>();
    mail.ticks = bridge.ticks();
    mail.problems.extend(bridge.problems.drain(..));
    // An iPhone app does not close itself: iOS ignores the request and the picture would stand still.
    let quit = std::mem::take(&mut bridge.quit) && !cfg!(target_os = "ios");
    if !shell.frame(mail) || quit {
        ctx.send(AppExit);
    }
    let bridge = ctx.resources.expect_mut::<Bridge>();
    for (path, bytes) in mail.files.drain(..) {
        bridge.file(&path, bytes);
    }
    if std::mem::take(&mut mail.begin) {
        bridge.begin();
    }
    let input = ctx.resources.expect_mut::<Input>();
    for (name, down) in mail.keys.drain(..) {
        press(input, &name, down);
    }
    if let Some(at) = mail.mouse.take() {
        input.inject_mouse_move(at);
    }
    ctx.resources.expect_mut::<Message>().0.clone_from(&mail.message);
}

/// The message, over the lower part of the picture.
fn show(egui: &egui::Context, ctx: &mut SystemCtx) {
    let Some(Message(text)) = ctx.resources.get::<Message>() else {
        return;
    };
    if text.is_empty() {
        return;
    }
    egui::Area::new(egui::Id::unique("csharp.message"))
        .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -16.0])
        .interactable(false)
        .show(egui, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                let screen = ui.ctx().content_rect().size();
                ui.set_max_width((screen.x - 64.0).max(100.0));
                let font = egui::TextStyle::Monospace.resolve(ui.style());
                // Only the rows that fit: what went wrong comes first, and a long trace would push it off the
                // screen. The terminal or the log has all of it.
                let rows = (screen.y - 64.0) / ui.fonts_mut(|fonts| fonts.row_height(&font));
                let mut words = egui::text::LayoutJob::simple(text.clone(), font, egui::Color32::LIGHT_RED, 0.0);
                words.wrap.max_rows = (rows as usize).max(3);
                ui.add(egui::Label::new(words).wrap());
            });
        });
}
