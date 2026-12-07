//! All integration tests of `space3d-ui` in one test binary: one link instead of one per file
//! (docs/build-speed.md). Add a new test file to this directory and a `mod` line below;
//! run one file with `cargo test -p space3d-ui --test it -- <file>::`.

mod cursor;
mod kinsoku;
mod line_breaks;
mod pointer;
mod spans;
mod theme;
mod tools;
mod ui;
