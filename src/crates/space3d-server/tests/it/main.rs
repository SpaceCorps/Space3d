//! All integration tests of `space3d-server` in one test binary: one link instead of one per file
//! (src/docs/build-speed.md). Add a new test file to this directory and a `mod` line below;
//! run one file with `cargo test -p space3d-server --test it -- <file>::`.

mod common;

mod abuse;
mod acceptance;
mod cluster;
mod deploy;
mod e2e;
mod handoff;
mod hardening;
mod player_service;
mod room_saves;
mod split;
