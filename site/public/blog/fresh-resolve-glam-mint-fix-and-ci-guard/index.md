# A fresh Cargo resolve broke our scaffold: the glam mint fix and a CI guard

*November 21, 2026 · tags: ci, rust, cargo, release-notes · https://space3d.dev/blog/fresh-resolve-glam-mint-fix-and-ci-guard/*

Right after installing the Space3d CLI, `space3d new game` followed by `space3d test` failed to compile `space3d-audio`. [Pull request #66](https://github.com/SpaceCorps/Space3d/pull/66) fixed it and [#67](https://github.com/SpaceCorps/Space3d/pull/67) added a CI job so it cannot come back unnoticed.

## The bug

The error was `the trait bound mint::vector::Vector3<f32>: From<Vec3> is not satisfied`, in `crates/space3d-audio/src/backend.rs`. The audio crate passes glam vectors to the kira audio library, which takes `Into<mint::Vector3>`. That compiled in the engine's own repository only because `Cargo.lock` unified kira's `glam` onto the engine's version 0.33.9 with kira's `mint` feature switched on.

A scaffolded game has no engine lockfile, so Cargo resolves it fresh. Kira picked glam 0.34.3, the engine's own glam 0.33.9 had no `mint` feature in the build, and the conversion did not exist.

## The fix

One line: `glam = { workspace = true, features = ["mint"] }` in the audio crate's manifest. The crate now declares what it relies on, and `Cargo.lock` did not change. It was reproduced with an empty cargo home and no lockfile. After the fix, a fresh scaffold built and `space3d test` passed (seven test binaries in 4 minutes 39 seconds, including input and screenshot tests).

## The guard

CI builds with `Cargo.lock`, but `cargo install --git` and every scaffold resolve without it. So #67 added `.github/workflows/fresh-resolve.yml`. It runs nightly, on demand, and on pull requests that touch manifests, templates or `third_party/`:

1. delete `Cargo.lock`, generate a fresh one and `cargo check` the whole workspace with all targets;
2. install the CLI from the tree, scaffold a game with `space3d new smoke --template 3d`, and `cargo check` the scaffold.

A scan for other lockfile-only reliance found nothing else using `mint`, and the whole workspace builds on a fresh lockfile. The job does not cover non-default feature combinations or other platforms, and because a fresh resolve is a moving target, it can fail without a repository change when a dependency releases.

## Lesson

If your users resolve dependencies without your lockfile, test that too. See the [testing guide](https://space3d.dev/docs/testing/) and the Cargo documentation on [features](https://doc.rust-lang.org/cargo/reference/features.html).

## Related posts

- [Fixing flaky Rust tests at the root: WebSocket close resets and f32 particle pre-aging](https://space3d.dev/blog/fixing-flaky-tests-at-the-root/)
- [shield_demo: 3D hull shields in a Rust game engine, deterministic and tested](https://space3d.dev/blog/shield-demo-3d-shields-rust/)
- [city_demo: fog, SSAO and screen-space reflections in a Rust wgpu renderer](https://space3d.dev/blog/city-demo-fog-ssao-ssr/)
