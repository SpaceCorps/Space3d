//! All integration tests of `space3d-github` in one test binary: one link instead of one per file
//! (docs/build-speed.md). Add a new test file to this directory and a `mod` line below;
//! run one file with `cargo test -p space3d-github --test it -- <file>::`.

mod common;

mod api;
mod crash;
