---
title: Faster Rust Game Builds: Space3d Build Speed Guide
description: How the Space3d workspace cut a cold Rust test build from 30.6 to 21.2 minutes: merged test binaries, rust-lld, nextest, with the measured numbers.
date: 2026-12-11
slug: build-speed-in-space3d
tags: [daily, build, rust, tooling]
image: /img/blog/2026-12-11-build-speed.webp
image_width: 1920
image_height: 1080
alt: An orange cube lit from above on a grey ground plane against a dark navy background, rendered headless by the Space3d hello_cube example
---

Faster Rust game builds start with measuring, not with a list of tips. The picture above is the smallest Space3d example, `hello_cube`, rendered headless by the engine; the engine around it is a workspace of many crates, and this post is about what it costs to build and test that workspace, and which changes made it cheaper.

Every number comes from the engine's [build speed guide](/docs/build-speed/), taken on 2026-12-07 on one Windows 11 development PC with 32 threads.

## How was the build speed measured?

The script is [`src/scripts/build-speed/measure.sh`](https://github.com/SpaceCorps/Space3d/blob/main/src/scripts/build-speed/measure.sh). Each phase times one situation a developer meets:

- **cold**: `cargo test --workspace --exclude hello_cube_mobile --no-run --timings` in an empty target directory.
- **noop**: the same again with nothing changed.
- **scene, core, render**: a new private function in that crate's `src/lib.rs`, then `cargo test -p <crate> --no-run`.
- **core_ws**: an edit in `space3d-core`, then `cargo test --workspace --no-run`, because everything depends on core.
- **check**: `cargo check --workspace --all-targets`, first and after a core edit.
- **run** and **nextest**: the warm test run.

Edit phases are the median of three edits. The conditions matter: the PC used 6 cargo jobs and other projects were building at the same time, so single numbers carry noise of roughly 20 percent, and the guide only claims differences well above that. sccache was off so the compiler's own time was measured. The `--timings` flag is the [cargo timings report](https://doc.rust-lang.org/cargo/reference/timings.html).

![The hello_cube scene at frame 20, the orange cube just after the start of its rotation](/img/blog/2026-12-11-build-speed-2.webp)

## What did the changes give?

The guide compares main at commit afe5d72 with a branch that has merged test binaries and rust-lld, both taken with the same script on the same PC hours apart:

| | before | after |
|---|---:|---:|
| cold `cargo test --workspace --no-run` | 1836 s (30.6 min) | 1271 s (21.2 min) |
| test binaries built | 144 | 81 |
| linker processes, cold | 180 | 94 |
| summed linker time, cold | 2030 s | 166 s |
| peak RAM of rustc and linkers, cold | 11.3 GB | 6.7 GB |
| edit `space3d-core`, `test --workspace` | 223 s | 159 s |
| edit `space3d-render` src, `test -p` | 40.2 s | 14.0 s |
| `check --workspace --all-targets`, first | 413 s | 218 s |
| `check`, after a core edit | 73.6 s | 22.7 s |

Not everything improved. A no-op rebuild went from 3.4 s to 3.9 s, and editing `space3d-scene` or `space3d-core` with `-p` stayed in the same range, 8.5 to 9.8 s and 5.7 to 8.0 s, which the guide counts as noise. The wins are where many test binaries have to be relinked: a cold build, a core edit across the workspace, a render source edit.

## Why does one test binary per crate help?

Every file in a crate's `tests/` directory is its own binary, with its own link. Seventy test files in ten crates became modules of a single `tests/it/main.rs` per crate, so shared helpers compile once and there is one link per crate. That took the count from 144 test binaries to 82, including `space3d-ui`'s `tools.rs`, which stays apart.

Some files must keep their own binary. The guide lists the ones with their own `#[global_allocator]`, the custom-harness test, `space3d-test` (it sets a process environment variable), `space3d-server`'s `logging.rs` (a scoped `tracing` subscriber races the process-wide callsite cache) and `space3d-github`'s `crash.rs` (it installs the process-global panic hook). The rule it gives is to read a test file's header before moving it into `it/`. The trade-off is that a change to one render test file recompiles the whole render test binary, 17,000 lines, but with the faster linker that edit still went from 9.5 s to 5.0 s.

## Why is the linker a lever on Windows?

On the MSVC host the repository's [`.cargo/config.toml`](https://github.com/SpaceCorps/Space3d/blob/main/.cargo/config.toml) selects rust-lld:

```toml
[target.x86_64-pc-windows-msvc]
linker = "rust-lld.exe"
```

Together with the merged test binaries, summed linker time in a cold build fell from 2030 s to 166 s. The guide notes that Linux x86_64 already links with rust-lld by default since Rust 1.90 and macOS uses Apple's ld-prime, so only Windows is configured. An environment variable beats the file, so `CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER=link.exe` opts out for one shell. The [LLD project page](https://lld.llvm.org/) has the linker background and the [Cargo configuration reference](https://doc.rust-lang.org/cargo/reference/config.html) the keys.

![The hello_cube scene at frame 150, the cube turned to show a different face](/img/blog/2026-12-11-build-speed-3.webp)

## Which dependency sat on the critical path?

A single build script. `aws-lc-sys` compiles aws-lc from C, which took 902 s in the cold build and held up net, replication and server behind it. Switching rustls to `ring` had rustls ready at 264 s instead of 591 s with lld, or 1226 s on main. Because the build at 6 jobs is throughput-bound, the guide puts the wall-time saving at the job time divided by 6, about 1 to 2.5 minutes, and up to the full 7 to 15 minutes on a machine with idle cores. The price is no post-quantum key exchange, a decision left to the owner. That trade is told in full in the [post-quantum TLS and faster builds post](/blog/post-quantum-tls-over-faster-builds/), so it is not repeated here.

## How do the tests run faster?

CI uses [cargo-nextest](https://nexte.st/), which runs every test in its own process and all binaries at once. Warm and with the GPU tests off, `cargo test --workspace` took 196 s, and nextest plus `cargo test --workspace --doc` (nextest does not run doctests) took 99 s and 38 s, 137 s in all. Process-per-test also isolates process-wide state, which is what made one ui test fail after the merge. [`.config/nextest.toml`](https://github.com/SpaceCorps/Space3d/blob/main/.config/nextest.toml) reports a test after 60 s and kills it after 10 minutes:

```toml
[profile.default]
slow-timeout = { period = "60s", terminate-after = 10 }
```

All 1799 tests pass in the merged layout, the same count as before. That matters for an engine that tests whole frames; see the [golden screenshot tests post](/blog/deterministic-simulation-and-golden-screenshot-tests/).

## What did the guide decide not to do?

The list of rejected levers is as useful as the list of wins. Examples stay in `cargo test --workspace` because 19 of 20 contain `#[test]`s. `doctest = false` would save a few seconds of rustdoc per crate. Splitting `space3d-render` would add a crate's metadata and link rather than cut a chain, since on average 5.9 of 6 jobs were busy. Workspace `opt-level` 0 was not measured because tests that drive whole frames would run longer. `debug = "line-tables-only"` for dependencies is not in a PR, because the run happened on a busy machine and could not be told apart from load.

Open problems are listed too: GPU tests on a shared desktop GPU hung for 20 to 47 minutes, and cold builds are still dominated by wgpu, naga, egui, rapier, image and gltf. Caching, such as [sccache](https://github.com/mozilla/sccache) locally and [Swatinem/rust-cache](https://github.com/Swatinem/rust-cache) in CI, is the lever for those.

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine these builds produce. The [hello world post](/blog/rust-game-engine-hello-world-spinning-cube/) walks through the cube in the pictures, and the [web size post](/blog/web-size-in-space3d/) does the same kind of measuring for the browser build.

## Questions developers ask

### How do I find what is slow in my own cargo build?

Run the build with `--timings`, open the HTML report and look for a build script or crate that sits on the critical path. In this workspace that was `aws-lc-sys` at 902 s.

### Does fewer test binaries always mean faster?

No. It helps where links dominate. Files that need process-global state, such as a custom allocator or a panic hook, must stay separate, and an edit to a merged test file recompiles the whole binary.

### How do I repeat the measurement?

Set `CARGO_TARGET_DIR` to an empty path and run `src/scripts/build-speed/measure.sh . "$CARGO_TARGET_DIR" /tmp/build-speed`. `PHASES` and `REPEAT` choose a subset. The memory sampler is Windows-only.

## Try it

The scene in the pictures is the [`hello_cube` source](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/hello_cube/src/lib.rs). Run it and capture the headless frame:

```text
cargo run -p hello_cube --release
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=60 cargo run -p hello_cube --release --features space3d/test
```

Read the full [build speed guide](/docs/build-speed/) and the [same guide on GitHub](https://github.com/SpaceCorps/Space3d/blob/main/src/docs/build-speed.md), the [performance docs](/docs/performance/), the [platforms guide](/docs/platforms/), and the repository at [github.com/SpaceCorps/Space3d](https://github.com/SpaceCorps/Space3d). The game built on it is at [play.spacecorps.tech](https://play.spacecorps.tech/blog/).
