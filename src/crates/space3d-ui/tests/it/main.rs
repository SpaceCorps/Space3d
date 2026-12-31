//! All integration tests of `space3d-ui` in one test binary: one link instead of one per file
//! (src/docs/build-speed.md). Add a new test file to this directory and a `mod` line below;
//! run one file with `cargo test -p space3d-ui --test it -- <file>::`.
//! `tools.rs` stays its own binary: the profiler and console keep process-wide state
//! (published frame timelines, the log buffer) that the other files' apps would fill.

mod cursor;
mod kinsoku;
mod line_breaks;
mod pointer;
mod shape_geometry;
mod spans;
mod text_geometry;
mod theme;
mod ui;
