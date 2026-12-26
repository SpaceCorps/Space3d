//! All integration tests of `space3d-replication` in one test binary: one link instead of one per file
//! (src/docs/build-speed.md). Add a new test file to this directory and a `mod` line below;
//! run one file with `cargo test -p space3d-replication --test it -- <file>::`.

#[path = "../common/mod.rs"]
mod common;

mod features;
mod harness;
mod regressions;
mod ws_socket;
