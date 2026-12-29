//! All integration tests of `space3d-particles` in one test binary: one link instead of one per file
//! (src/docs/build-speed.md). Add a new test file to this directory and a `mod` line below;
//! run one file with `cargo test -p space3d-particles --test it -- <file>::`.

#[path = "../common/mod.rs"]
mod common;

mod assets;
mod battle;
mod budget;
mod determinism;
mod distortion;
mod emitter_draws;
mod flipbook;
mod follow;
mod gl;
mod headless;
mod parity;
mod render;
mod sorting;
mod strips;
