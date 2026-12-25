//! The prebuilt engine for the browser: one build for every C# game.
//!
//! `dotnet/web/loader.js` starts it, copies the shared memory between this module and .NET, and calls C#.
#![cfg(target_arch = "wasm32")]

mod net;

use space3d::level_assets::LevelAssetsPlugin;
use space3d::prelude::*;
use space3d_dotnet_host::{Bridge, BridgePlugin, Rules};
use std::cell::RefCell;
use wasm_bindgen::prelude::*;

type Wish = Box<dyn FnOnce(&mut Bridge)>;

thread_local! {
    /// Asked for by the page, done at the start of the next frame: the engine's loop has the app.
    static WISHES: RefCell<Vec<Wish>> = const { RefCell::new(Vec::new()) };
}

#[wasm_bindgen]
extern "C" {
    /// A JavaScript function without arguments that answers a number.
    pub type Function;
    #[wasm_bindgen(method, catch, js_name = call)]
    fn run(this: &Function, of: &JsValue) -> Result<f64, JsValue>;
    /// The same function type, for one that is told something.
    #[wasm_bindgen(method, catch, js_name = call)]
    fn tell(this: &Function, of: &JsValue, text: &str) -> Result<(), JsValue>;
    #[wasm_bindgen(js_namespace = console)]
    fn error(what: &JsValue);
}

/// The way to C# goes through two functions of the page.
struct Page;

thread_local! {
    static PAGE: RefCell<Option<(Function, Function)>> = const { RefCell::new(None) };
    static PROBLEM: RefCell<Option<Function>> = const { RefCell::new(None) };
}

fn ask(which: impl Fn(&(Function, Function)) -> &Function) -> i32 {
    PAGE.with_borrow(|page| {
        let Some(page) = page else {
            return 1;
        };
        match which(page).run(&JsValue::NULL) {
            Ok(code) => code as i32,
            Err(err) => {
                error(&err);
                2
            }
        }
    })
}

impl Rules for Page {
    fn start(&mut self) -> i32 {
        ask(|page| &page.0)
    }

    fn tick(&mut self) -> i32 {
        ask(|page| &page.1)
    }
}

/// Start the engine in `<canvas id="space3d">`. Gives the addresses of the shared memory and of the
/// `Counts`. Nothing is played until [`begin`]. `on_problem` gets each text about something that went wrong while
/// the game plays on. A multiplayer game calls [`net::network`] first.
#[wasm_bindgen]
pub fn start(on_begin: Function, on_tick: Function, on_problem: Function) -> Vec<u32> {
    PAGE.set(Some((on_begin, on_tick)));
    let mut addresses = Vec::new();
    PROBLEM.set(Some(on_problem));
    space3d::entry::run_web(|app| {
        app.add_plugin(DefaultPlugins::new().window(WindowPlugin {
            title: "Space3d".into(),
            canvas_id: Some("space3d".into()),
            ..WindowPlugin::default()
        }));
        app.add_plugin(LevelAssetsPlugin::default());
        app.add_system_named(Stage::PreUpdate, "csharp::wishes", |ctx| {
            for wish in WISHES.take() {
                wish(ctx.resources.expect_mut::<Bridge>());
            }
        });
        net::add(app);
        app.add_plugin(BridgePlugin::new(Page));
        app.add_system_ordered(Stage::Last, 100, "csharp::problems", |ctx| {
            for text in std::mem::take(&mut ctx.resources.expect_mut::<Bridge>().problems) {
                PROBLEM.with_borrow(|tell| tell.as_ref().map(|tell| tell.tell(&JsValue::NULL, &text)));
            }
        });
        let bridge = app.resources.expect::<Bridge>();
        addresses = vec![bridge.region.address() as u32, &raw const *bridge.numbers as u32];
    });
    addresses
}

/// Give the game a file. It is there from the next frame on.
#[wasm_bindgen]
pub fn file(path: String, bytes: Vec<u8>) {
    WISHES.with_borrow_mut(|wishes| wishes.push(Box::new(move |bridge| bridge.file(&path, bytes))));
}

/// Begin the game, or begin it again.
#[wasm_bindgen]
pub fn begin() {
    WISHES.with_borrow_mut(|wishes| wishes.push(Box::new(|bridge| bridge.begin())));
}

/// A direct call from C#, see `space3d_dotnet_host::call`.
#[wasm_bindgen]
pub fn call(op: u32, length: u32) -> i32 {
    space3d_dotnet_host::call(op, length)
}

/// The layout this engine was built with.
#[wasm_bindgen]
pub fn hash() -> String {
    format!("{:016x}", space3d_dotnet_wire::layout_hash())
}
