//! Messages between a web build and the page that frames it (`window.parent`), as JSON text.
//!
//! Only the web has a parent: elsewhere [`Parent::connect`] is `None`.
//!
//! ```
//! if let Some(mut parent) = space3d_host_bridge::Parent::connect() {
//!     parent.post(r#"{"type":"hello"}"#);
//!     for message in parent.receive() {
//!         println!("{message}");
//!     }
//! }
//! ```
//!
//! The parent may be of any origin (a sandboxed frame has none to name), so messages are posted
//! to `"*"`: post nothing secret. Only messages whose `source` is `window.parent` are received;
//! what they ask for is for the caller to check.
#![warn(missing_docs)]

#[cfg(target_arch = "wasm32")]
mod web;

/// Whether this is a web page inside a frame.
pub fn is_framed() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        web::parent().is_some()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        false
    }
}

/// The page that frames this one.
#[derive(Debug)]
pub struct Parent {
    _private: (),
}

impl Parent {
    /// Start listening to the parent page. `None` when there is none (not framed, not the web).
    /// Messages that arrive before [`Self::receive`] wait for it.
    pub fn connect() -> Option<Self> {
        #[cfg(target_arch = "wasm32")]
        {
            web::listen().then_some(Self { _private: () })
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            None
        }
    }

    /// The messages received since the last call, as JSON, oldest first.
    pub fn receive(&mut self) -> Vec<String> {
        #[cfg(target_arch = "wasm32")]
        {
            web::take()
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            Vec::new()
        }
    }

    /// Post a message, given as JSON, to the parent page.
    pub fn post(&mut self, json: &str) {
        post(json);
    }
}

/// Post a message, given as JSON, to the parent page, if there is one: for who cannot reach the
/// [`Parent`], such as a panic hook.
pub fn post(json: &str) {
    #[cfg(target_arch = "wasm32")]
    web::post(json);
    #[cfg(not(target_arch = "wasm32"))]
    let _ = json;
}
