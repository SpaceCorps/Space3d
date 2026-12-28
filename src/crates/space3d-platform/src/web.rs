//! Web (wasm32) support: canvas attachment and logging setup.
//!
//! ```ignore
//! #[wasm_bindgen::prelude::wasm_bindgen(start)]
//! pub fn start() {
//!     space3d_platform::init_web_logging();
//!     let mut app = space3d_core::App::new();
//!     app.add_plugin(space3d_platform::PlatformPlugin {
//!         window: space3d_platform::WindowPlugin { canvas_id: Some("space3d".into()), ..Default::default() },
//!     });
//!     app.run(); // returns immediately; the browser drives the frame loop
//! }
//! ```
//! The renderer is created asynchronously (WebGPU when available, WebGL2 otherwise) and
//! inserted as soon as it is ready; frames before that run simulation only.
//!
//! In a page of its own the canvas has the keyboard from the start. In a frame it does not take it from
//! the page around: it gets it with a press on the canvas, or when that page focuses the frame.

use tracing_subscriber::layer::SubscriberExt;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::HtmlCanvasElement;
use winit::platform::web::{WindowAttributesExtWebSys, WindowExtWebSys};
use winit::window::{Window, WindowAttributes};

/// The `tracing-wasm` config the engine uses: console output at INFO and above, and **no**
/// `performance.mark`/`measure` entries. The crate's default records every span and event as
/// a timing entry, which the browser keeps for the life of the page (tens of MB per second
/// in a busy frame loop).
pub fn web_log_config() -> tracing_wasm::WASMLayerConfig {
    let mut b = tracing_wasm::WASMLayerConfigBuilder::new();
    b.set_report_logs_in_timings(false).set_max_level(tracing::Level::INFO);
    b.build()
}

/// Route panics to `console.error` and `tracing` to the browser console (no performance
/// timing entries, see [`web_log_config`]). Safe to call twice; a subscriber you installed
/// before stays.
pub fn init_web_logging() {
    console_error_panic_hook::set_once();
    let _ = tracing::subscriber::set_global_default(
        tracing_subscriber::registry().with(tracing_wasm::WASMLayer::new(web_log_config())),
    );
}

static PAUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static RESUMED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

thread_local! {
    static WINDOW: std::cell::RefCell<Option<std::sync::Arc<Window>>> = const { std::cell::RefCell::new(None) };
}

pub(crate) fn register_window(w: &std::sync::Arc<Window>) {
    WINDOW.with(|c| *c.borrow_mut() = Some(w.clone()));
    follow_focus_of_the_frame(w);
}

/// Pause (`true`) or resume (`false`) the frame loop. While paused no frame is requested, so
/// the page makes no `requestAnimationFrame` calls and the game's systems stand still; on
/// resume the first frame gets `dt = 0` (no catch-up for the time spent paused). Call it from
/// the page thread, e.g. on `visibilitychange` or when a host app hides the view.
pub fn set_web_paused(paused: bool) {
    use std::sync::atomic::Ordering::SeqCst;
    let was = PAUSED.swap(paused, SeqCst);
    if was && !paused {
        RESUMED.store(true, SeqCst);
        WINDOW.with(|c| {
            if let Some(w) = c.borrow().as_ref() {
                w.request_redraw();
            }
        });
    }
}

/// Whether [`set_web_paused`] has paused the loop.
pub fn is_web_paused() -> bool {
    PAUSED.load(std::sync::atomic::Ordering::SeqCst)
}

/// True once after a resume: the runner then forgets the last frame time.
pub(crate) fn take_resumed() -> bool {
    RESUMED.swap(false, std::sync::atomic::Ordering::SeqCst)
}

/// Find `<canvas id=...>` in the document.
pub fn find_canvas(id: &str) -> Option<HtmlCanvasElement> {
    web_sys::window()?
        .document()?
        .get_element_by_id(id)?
        .dyn_into::<HtmlCanvasElement>()
        .ok()
}

/// Attach to an existing canvas (by id) or create one and append it to `<body>`.
pub(crate) fn window_attributes(attrs: WindowAttributes, canvas_id: Option<&str>) -> WindowAttributes {
    let canvas = canvas_id.and_then(|id| {
        let c = find_canvas(id);
        if c.is_none() {
            tracing::warn!("canvas #{id} not found; creating one");
        }
        c
    });
    let append = canvas.is_none();
    // (winit focuses the canvas of an active window as soon as it is made.)
    let attrs = if is_framed() { attrs.with_active(false) } else { attrs };
    attrs
        .with_canvas(canvas)
        .with_append(append)
        .with_focusable(true)
        .with_prevent_default(true)
}

/// Whether another page has this one in a frame.
fn is_framed() -> bool {
    web_sys::window().is_some_and(|window| {
        let parent = window.parent().ok().flatten();
        parent.is_some_and(|parent| parent != window)
    })
}

/// In a frame: when the page around it focuses the frame, the keys go to the canvas.
fn follow_focus_of_the_frame(window: &Window) {
    let (Some(page), Some(canvas)) = (web_sys::window(), canvas_of(window)) else {
        return;
    };
    if !is_framed() {
        return;
    }
    let focus = move || {
        // (Not away from a text field of the page's.)
        let document = web_sys::window().and_then(|page| page.document());
        let free = document.is_some_and(|document| {
            let active = document.active_element();
            active.is_none_or(|active| active.tag_name().eq_ignore_ascii_case("body"))
        });
        if free {
            let _ = canvas.focus();
        }
    };
    // It has it already when the person clicked into the frame while the game was loading.
    if page
        .document()
        .is_some_and(|document| document.has_focus().unwrap_or(false))
    {
        focus();
    }
    let focus = Closure::<dyn FnMut()>::new(focus);
    let _ = page.add_event_listener_with_callback("focus", focus.as_ref().unchecked_ref());
    // The listener lives as long as the page.
    focus.forget();
}

/// The canvas backing a winit window.
pub(crate) fn canvas_of(window: &Window) -> Option<HtmlCanvasElement> {
    window.canvas()
}

/// Whether the page holds the pointer.
pub(crate) fn pointer_locked() -> bool {
    web_sys::window()
        .and_then(|w| w.document())
        .is_some_and(|d| d.pointer_lock_element().is_some())
}

/// Capture the pointer for mouse look, asking for the mouse's own movement. Without that,
/// Chrome on Windows works movement out from where the system cursor went, and now and then
/// the view jumps. Browsers that cannot give it get the plain request.
pub(crate) fn lock_pointer(canvas: HtmlCanvasElement) {
    let raw = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&raw, &"unadjustedMovement".into(), &true.into());
    // By name: `web_sys` has no form of `requestPointerLock` that takes options.
    let Some(request) = js_sys::Reflect::get(&canvas, &"requestPointerLock".into())
        .ok()
        .and_then(|f| f.dyn_into::<js_sys::Function>().ok())
    else {
        return;
    };
    // Where the answer is a promise (Chrome), it rejects if raw movement is not on offer
    // (Linux). Others ignore the option and answer with nothing.
    if let Ok(answer) = request.call1(&canvas, &raw)
        && let Ok(promise) = answer.dyn_into::<js_sys::Promise>()
    {
        wasm_bindgen_futures::spawn_local(async move {
            if wasm_bindgen_futures::JsFuture::from(promise).await.is_err() {
                canvas.request_pointer_lock();
            }
        });
    }
}
