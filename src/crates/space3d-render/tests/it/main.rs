//! All integration tests of `space3d-render` in one test binary: one link instead of one per file
//! (src/docs/build-speed.md). Add a new test file to this directory and a `mod` line below;
//! run one file with `cargo test -p space3d-render --test it -- <file>::`.

#[path = "../common/mod.rs"]
mod common;
#[path = "../common/post/mod.rs"]
mod post_common;

mod capture_hdr;
mod city_effects;
mod custom_shader;
mod depth_precision;
mod depth_views;
mod environment;
mod footprint;
mod frame_modes;
mod gl;
mod gl_materials;
mod gl_post;
mod gpu_timings;
mod headless;
mod instancing;
mod materials;
mod nodes;
mod overlay;
mod overlay_stages;
mod post;
mod post_distortion;
mod quality;
mod ray_tracing;
mod shadows;
mod sky_precision;
mod textures;
mod transfer;
