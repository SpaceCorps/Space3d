//! Run a story or embed an app in an egui panel.
//!
//! The viewer accepts a book of game-defined stories. The editor host
//! provides the window, while each preview owns its simulation and inputs.
#![warn(missing_docs)]

mod storybook;
mod sub_app;

use space3d_editor_tools::{files, texture_editor, widgets};
pub use storybook::{StorybookConfig, StorybookPlugin, StorybookViewer, build_story_app};
pub use sub_app::{LiveView, SubApp, panics_are_isolated};

/// Environment variable: run without a window (`1`/`true`, or `WIDTHxHEIGHT`).
pub const ENV_HEADLESS: &str = "SPACE3D_HEADLESS";
/// Environment variable: quit after this many frames.
pub const ENV_EXIT_AFTER_FRAMES: &str = "SPACE3D_EXIT_AFTER_FRAMES";

/// Read [`ENV_HEADLESS`] / [`ENV_EXIT_AFTER_FRAMES`] (never set on the web).
pub fn env_overrides(default_size: (u32, u32)) -> (Option<(u32, u32)>, Option<u64>) {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = default_size;
        (None, None)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let var = |n: &str| {
            std::env::var(n)
                .ok()
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        let headless = var(ENV_HEADLESS).and_then(|v| match v.to_ascii_lowercase().as_str() {
            "0" | "false" | "no" => None,
            "1" | "true" | "yes" => Some(default_size),
            other => other
                .split_once('x')
                .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
                .or(Some(default_size)),
        });
        let frames = var(ENV_EXIT_AFTER_FRAMES).and_then(|v| v.parse().ok());
        (headless, frames)
    }
}
