//! All integration tests of `space3d` in one test binary: one link instead of one per file
//! (src/docs/build-speed.md). Add a new test file to this directory and a `mod` line below;
//! run one file with `cargo test -p space3d --test it -- <file>::`.

mod api_compat_249c874;
mod feature_policy;
mod prelude_policy;
