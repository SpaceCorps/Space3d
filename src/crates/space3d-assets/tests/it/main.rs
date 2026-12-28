//! All integration tests of `space3d-assets` in one test binary: one link instead of one per file
//! (src/docs/build-speed.md). Add a new test file to this directory and a `mod` line below;
//! run one file with `cargo test -p space3d-assets --test it -- <file>::`.

mod common;

mod export;
mod gltf_materials;
mod hot_reload;
mod loaders;
mod server;
