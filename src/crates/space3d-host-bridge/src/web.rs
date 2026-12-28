//! `window.parent`, one `message` listener and its queue.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use wasm_bindgen::JsCast;
use wasm_bindgen::JsValue;
use wasm_bindgen::closure::Closure;

/// Messages kept while nobody takes them. What comes after so many is dropped: the first ones say what
/// is to be edited at all.
const QUEUE_LIMIT: usize = 10_000;

thread_local! {
    static QUEUE: RefCell<VecDeque<String>> = const { RefCell::new(VecDeque::new()) };
    static LISTENING: Cell<bool> = const { Cell::new(false) };
}

/// The parent window, when there is one other than this window.
pub(crate) fn parent() -> Option<web_sys::Window> {
    let window = web_sys::window()?;
    let parent = window.parent().ok().flatten()?;
    let same = AsRef::<JsValue>::as_ref(&parent) == AsRef::<JsValue>::as_ref(&window);
    (!same).then_some(parent)
}

/// Listen for the parent's messages (once). `false` without a parent.
pub(crate) fn listen() -> bool {
    let (Some(window), Some(parent)) = (web_sys::window(), parent()) else {
        return false;
    };
    if LISTENING.get() {
        return true;
    }
    let listener = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |event: web_sys::MessageEvent| {
        let from_parent = event
            .source()
            .is_some_and(|source| AsRef::<JsValue>::as_ref(&source) == AsRef::<JsValue>::as_ref(&parent));
        if !from_parent {
            return;
        }
        let data = event.data();
        if !data.is_object() {
            return;
        }
        let Ok(json) = js_sys::JSON::stringify(&data) else {
            return;
        };
        QUEUE.with_borrow_mut(|queue| {
            if queue.len() < QUEUE_LIMIT {
                queue.push_back(String::from(json));
            } else {
                tracing::warn!("host bridge: dropped a message, too many wait already");
            }
        });
    });
    if window
        .add_event_listener_with_callback("message", listener.as_ref().unchecked_ref())
        .is_err()
    {
        return false;
    }
    // The listener lives as long as the page.
    listener.forget();
    LISTENING.set(true);
    true
}

pub(crate) fn take() -> Vec<String> {
    QUEUE.with_borrow_mut(|queue| queue.drain(..).collect())
}

pub(crate) fn post(json: &str) {
    let Some(parent) = parent() else { return };
    let sent = js_sys::JSON::parse(json).and_then(|message| parent.post_message(&message, "*"));
    if let Err(err) = sent {
        tracing::warn!("host bridge: could not post a message: {err:?}");
    }
}
