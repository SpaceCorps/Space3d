#![warn(missing_docs)]
//! Space3d storybook.
//!
//! A [`Story`] is an isolated, parameterized scene/UI/component setup. The same
//! story is used three ways:
//! * the interactive viewer (`space3d stories`) — browse, tweak [`Knob`]s live;
//! * headless batch screenshotting (`space3d stories --headless`) for galleries —
//!   [`run_story_headless`], [`screenshot_all`];
//! * golden screenshot tests — every story is automatically a visual test —
//!   [`assert_storybook`], [`storybook_tests!`].
//!
//! With the default `engine` feature, `engine_storybook` provides built-in stories that
//! exercise the engine (lighting, materials, instancing, textures, cameras, hierarchies,
//! physics).
//!
//! ```
//! use space3d_core::prelude::*;
//! use space3d_stories::{Story, Storybook};
//! let mut book = Storybook::new();
//! book.add(
//!     Story::new("Primitives/Cube", |app, knobs| {
//!         let size = knobs.f32("size");
//!         app.world.spawn((Transform::default().with_scale(Vec3::splat(size)),));
//!     })
//!     .knob_f32("size", 1.0, 0.1..=4.0)
//!     .ticks(10),
//! );
//! assert_eq!(book.get("Primitives/Cube").unwrap().name, "Cube");
//! ```
//!
//! # Hosting stories
//! A story's `setup` only adds content. Hosts provide the rest:
//! * **headless** — [`story_app`] builds a [`space3d_test::TestApp`] (input, render plugin,
//!   headless renderer when a GPU exists) and applies the story; [`render_story`] also steps
//!   [`Story::ticks`] and captures the frame;
//! * **interactive viewer** — add the platform/render plugins, then call [`Story::apply`] with
//!   the knob values edited in the UI (use [`Knob::clamp`] to sanitize widget input) and
//!   rebuild the app whenever knobs change.

pub use space3d_story_data::{Knob, KnobKind, KnobValue, KnobValues, NO_SCREENSHOT_TAG, Story, StorySetup, Storybook};

#[cfg(feature = "engine")]
mod engine;
mod gallery;
mod regression;
mod runner;

#[cfg(feature = "engine")]
pub use engine::engine_storybook;
/// The graphics showcase: the content and scenes of the `Engine/Showcase/*` stories, shared
/// with `benches/graphics.rs`, `tests/perf_graphics.rs` and `src/examples/graphics_showcase`.
#[cfg(feature = "engine")]
pub use engine::showcase;
pub use gallery::{GalleryManifest, StoryResult, StoryStatus, render_gallery_html, screenshot_all};
pub use regression::{
    StoryCheck, StoryCheckOutcome, StorybookTestOptions, assert_storybook, assert_storybook_in, check_storybook,
};
pub use runner::{StoryError, StoryRender, StoryRunOptions, render_story, run_story_headless, story_app};

/// Re-export so [`storybook_tests!`] works in crates that do not depend on `space3d-test`.
pub use space3d_test;
