# Build and test speed

How long the workspace takes to build and test, what was changed to make it faster, and how to
measure it again. Numbers from 2026-12-07, on the main development PC (Windows 11, 32 threads).

For the workspace survey, dependency boundaries and focused test commands, see
[Choosing what to rebuild](workspace-boundaries.md).

## How it was measured

`src/scripts/build-speed/measure.sh <repo> <target-dir> <out-dir>` (Git Bash). Phases:

| phase | what it times |
|---|---|
| cold | `cargo test --workspace --exclude hello_cube_mobile --no-run --timings` in an empty target dir |
| noop | the same again, nothing changed |
| scene / core / render | an edit in that crate's `src/lib.rs` (a new private function), then `cargo test -p <crate> --no-run` |
| core_ws | an edit in `space3d-core`, then `cargo test --workspace --no-run` (everything depends on core) |
| render_test | an edit in the render `headless` test file, then `cargo test -p space3d-render --no-run` |
| check | `cargo check --workspace --all-targets` once, then after a core edit |
| run | `cargo test --workspace --no-fail-fast`, warm |
| nextest | `cargo nextest run --workspace --no-fail-fast`, then `cargo test --workspace --doc` |

Edit phases are the median of 3 edits. Conditions, so the numbers can be read correctly:

- **6 cargo jobs** (`CARGO_BUILD_JOBS=6`, the shared build-slot pool of this PC). Other projects'
  builds ran at the same time, so single numbers carry noise of roughly ±20 %. Only differences
  well above that are claimed below.
- **sccache off** (`RUSTC_WRAPPER=` empty): the compiler's time is measured, not the cache's.
- The run phases use CI's settings, `SPACE3D_NO_GPU=1 SPACE3D_PERF_BUDGET_SCALE=4`. With the GPU on,
  this PC's run did not finish: tests on the shared GPU hung (see "Not solved").
- On Windows, `sampler.ps1` records the peak working set of the build's rustc and linker processes
  and how long linkers ran (summed over parallel links).

## Before and after

`before` is main at afe5d72. `after` is merged test binaries (PR #100) plus rust-lld (this PR's
`.cargo/config.toml`). Both columns were taken with the same script, on the same PC, hours
apart. The other levers below are measured separately.

| | before | after |
|---|---:|---:|
| cold `cargo test --workspace --no-run` | 1836 s (30.6 min) | **1271 s (21.2 min)** |
| test binaries built | 144 | 81 (82 with ui `tools.rs` kept apart) |
| linker processes / summed linker time (cold) | 180 / 2030 s | **94 / 166 s** |
| peak RAM of rustc + linkers (cold) | 11.3 GB | **6.7 GB** |
| all build units, summed (`--timings`) | 10855 s | 6935 s |
| no-op rebuild | 3.4 s | 3.9 s |
| edit `space3d-scene`, `test -p` | 8.5 s | 9.8 s |
| edit `space3d-core`, `test -p` | 5.7 s | 8.0 s |
| edit `space3d-core`, `test --workspace` | 223 s | **159 s** |
| edit `space3d-render` src, `test -p` | 40.2 s | **14.0 s** |
| edit a render test file, `test -p` | 9.5 s | **5.0 s** |
| `check --workspace --all-targets`, first | 413 s | **218 s** |
| `check`, after a core edit | 73.6 s | **22.7 s** |

Test run, warm, GPU off, on main (both runs back to back on the same tree):

| | time |
|---|---:|
| `cargo test --workspace` (incl. doctests) | 196 s |
| `cargo nextest run --workspace` + `cargo test --workspace --doc` | 99 s + 38 s = **137 s** |

All 1799 tests pass in the merged layout with every lever applied, the same count as on main.

Reading the table honestly:

- The leaf-crate edit loops (`scene`, `core` with `-p`) were already short. They did not get
  faster; the differences are within the noise.
- The big wins are links and the critical path: anything that relinks many test binaries (a
  render `src` edit, a core edit across the workspace, a cold build).
- `cargo check` profits because fewer test targets have to be checked.

## What changed and what each lever gave

1. **One integration-test binary per crate** (PR #100). 70 files in 10 crates became modules of
   `tests/it/main.rs`, so the shared helpers compile once and there is one link per crate:
   144 → 82 test binaries. Files with their own `#[global_allocator]`, the custom-harness test,
   `space3d-test` (it sets a process env var), `space3d-ui`'s `tools.rs` (process-wide
   profiler state), `space3d-server`'s `logging.rs` (a scoped `tracing` subscriber races
   tracing's process-wide callsite-interest cache) and `space3d-github`'s `crash.rs` (installs
   the process-global panic hook) stay as separate binaries. Before moving a file into `it/`,
   read its header: a file that says it needs its own binary stays apart. Trade-off: an edit to one render test file now
   recompiles the whole render test binary (17k lines), but with rust-lld that is still faster
   than before (5.0 s vs 9.5 s).
2. **rust-lld on Windows** (`.cargo/config.toml`). Linker time in a cold build goes from 2030 s
   to 166 s (together with 1.). Opt out with `CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER=link.exe`.
   Linux x86_64 already links with rust-lld (the default since Rust 1.90) and macOS with ld-prime,
   so only the MSVC host is configured.
3. **rustls with `ring` instead of aws-lc-rs** (separate PR, the owner decides). `aws-lc-sys`'s
   build script compiles aws-lc from C. It took **902 s and sat on the critical path** of the
   cold build: net → replication → server waited for it (`cargo --timings`). With ring, rustls
   was ready at 264 s instead of 591 s (with lld) or 1226 s (main). At 6 jobs the build is
   throughput-bound, so the wall-time saving is that job time / 6, about 1–2.5 min; on a machine
   with idle cores it is up to the whole 7–15 min. The cost: no post-quantum key exchange
   (rustls' `prefer-post-quantum` needs aws-lc).
4. **`debug = "line-tables-only"` for dependencies** (`[profile.dev.package."*"]`). Dependencies
   keep file:line in backtraces but drop full debug info. **Not in a PR yet**: a run with it
   happened while the machine was much busier (unchanged dependencies built 36 % slower), so it
   could not be told apart from load. A back-to-back A/B is queued in `src/scripts/build-speed`.
5. **cargo-nextest in CI**: every test in its own process, all binaries at once. Warm local run:
   137 s (nextest + doctests) vs 196 s (`cargo test`). Process-per-test also isolates the
   process-wide state that made one ui test fail after the merge. `.config/nextest.toml` stops a
   hung test after 10 minutes instead of holding the run.

Levers looked at and not taken:

- **Examples out of `cargo test --workspace`**: 19 of the 20 examples contain `#[test]`s (unit
  tests in `src/`), so leaving them out would lose coverage. `default-members` changes only
  `cargo test` without `--workspace`. Kept as is.
- **`doctest = false`**: only `space3d-core` and `space3d-cli` have no doctests. The saving is a few
  seconds of rustdoc per crate, so this was not worth a manifest knob.
- **workspace `opt-level` 0**: not measured. Many tests drive whole frames and simulations, and
  their run time would grow. Left at 1.
- **`split-debuginfo`**: on Windows only `packed` (PDB) exists; macOS is already `unpacked`.
- **Splitting `space3d-render`**: with 6 cargo jobs the cold build is throughput-bound (on average
  5.9 of 6 jobs busy, `cargo --timings`); there is no single long chain through render to cut.
  A split would add work (another crate's metadata and link), not remove it.
- **Feature-gating heavy deps for `-p space3d-core` / `-p space3d-scene`**: they already depend
  only on hecs, glam, serde, ron and friends (plus criterion as a dev-dependency for benches).

## Not solved

- **GPU tests on a shared desktop GPU**: with other sessions using the GPU, render's
  `gpu::tests::growth_is_clamped_to_max_buffer_size` (lib) and the render `headless` binary sat
  idle for 20–47 minutes on main (a wgpu device that never answers). The GL-backend tests
  `gl_blend_modes_composite_exactly`, `cube_on_gl_is_texture_cube_map` and
  `gl_instant_converges_frame_1` fail on main on this PC. The nextest slow-timeout now ends such a
  hang. One cause is known from the call stacks of a test program that hung (NVIDIA driver on
  Windows): a thread that ends holds the lock of the system's loader and waits for one of the
  driver, which tidies up after it, while another one is in `request_device`, holds the driver's
  and waits for the loader's, because the driver loads a library there. The thread that ended was
  that of a test that was over, so run device tests with `--test-threads=1`. (wgpu's own thread
  for WGL ends too, when an instance with the GL backend goes.)
- Cold builds are still dominated by dependencies (wgpu, naga, egui, rapier, image, gltf). sccache
  (`E:/cache/sccache` here, `Swatinem/rust-cache` in CI) is the lever for those, not this repo.

## Reproduce

```sh
# Git Bash on Windows; any shell with bash on Linux/macOS (the sampler is Windows-only)
export CARGO_TARGET_DIR=/path/to/empty-target
src/scripts/build-speed/measure.sh . "$CARGO_TARGET_DIR" /tmp/build-speed
cat /tmp/build-speed/results.txt
# subsets: PHASES="cold render render_test" REPEAT=5 src/scripts/build-speed/measure.sh ...
```

## Generating GitHub Actions for a game

Use `cargo test -p space3d-workflow-templates` when changing the build matrix, target
names or generated YAML. The CLI and games can keep using `space3d_github::templates`
and `space3d_github::Target`. The client still owns dispatch, credentials and releases.
The starter games stay in `space3d-cli/templates` so their relative paths, editor
fixtures and the CLI's file watcher stay together.

For a change to the default deployment branch, the Windows library test build went
from 166 packages to 26, including the root and build and test dependencies. The parent
now builds 159 packages. Its YAML parser is only needed by the focused tests.

| Warm build | Samples | Median |
|---|---:|---:|
| Original GitHub library | 6 | 2.51 s |
| Workflow library | 6 | 1.89 s |
| GitHub library after moving generation | 5 | 2.89 s |

These are pooled wall times for two rounds with the shared cache. Ten attempts waited
for Cargo locks and were discarded. One parent round had just two accepted samples.
The focused build was faster in both rounds. The parent took longer overall and varied
from 2.41 to 7.67 s. Use the focused command for iteration and run both
`cargo test -p space3d-github` and `cargo test -p space3d-cli` for integration.

To reproduce from the changed checkout, put a disposable checkout of `4a69d987` at
`../story-before`. Run the following twice in a shell with a primed cache.

```bash
export CARGO_BUILD_JOBS=5 CARGO_NET_OFFLINE=true
bench="$PWD/src/scripts/bench-crate-edits.py"
(cd ../story-before && python "$bench" --workflows)
python "$bench" --workflows
python "$bench" --workflows --parents
```

## Local renderer iteration

Use `cargo build --locked --profile iterate -p space3d-render` during development.
This profile uses incremental unoptimized workspace code without debug symbols
and inherits dev's optimization for external packages. The first run populates
a separate Cargo profile in the configured shared target directory. Keep dev
for debugging and release for frame-time measurements.

For ray settings and GPU table layout changes, run
`cargo test --profile iterate -p space3d-rt` first. The small crate has no
wgpu dependency. Verify shader changes with the renderer too:

```sh
cargo run --profile iterate -p space3d-render --example rt_effects -- captures 1280 720 dusk
```

On Windows use `./scripts/bench-rebuild.ps1 -Profile dev` and repeat with
`-Profile iterate`. The script warms each build, touches lib.rs three times,
and reports wall time including Cargo startup. Run without other builds using
the same cache. A lock wait or dependency recompile invalidates a sample.
Pass `-Package space3d-rt` for the isolated ray settings build.

### Measuring a real mesh edit

Run `python src/scripts/bench-render-edit.py` from a clean disposable checkout.
The script warms `cargo build --locked --profile iterate -p space3d-render`,
sets the edge collapse length cost to 2e-4, 3e-4 and the original 1e-4, and
reports wall time and recompiled targets from Cargo JSON. Pass
`--package space3d-mesh-lod` to build only that library. To reproduce the
comparison, run the same script from a separate checkout at 5a3fa48, 97047b0
and dcde4ec, with the same shared Cargo cache and Rust 1.98.1.

| Revision | Warm edit seconds | Median | Recompiled |
|---|---|---:|---|
| 5a3fa48 | 2.208, 3.009, 4.572 | 3.009 | Renderer including GPU code |
| 97047b0 | 8.993, 14.814, 8.434 | 8.993 | Mesh library and renderer including GPU code |
| dcde4ec | 1.441, 1.603, 7.062 | 1.603 | Mesh library and public re-exports |

These Windows measurements include Cargo startup. Other jobs were running
on the same machine and the slowest final sample exceeded every baseline
sample. The reliable change is that Cargo reused the GPU backend for all
three final edits. These numbers measure neither clean builds nor game links.
Changes to the GPU backend itself still compile that package. Measure those
with `./scripts/bench-rebuild.ps1 -Package space3d-render-backend`.

### Editing the GPU backend

Applications keep depending on `space3d-render`. For day-to-day work on the
engine, use the narrowest package for the code being edited. None of the
following packages depends on `space3d-render-backend`. Geometry, IBL and
pipeline can build in parallel. Resources uses all three. Lighting, extraction and
post-processing can build in parallel on top of resources. None depends
on the frame driver.

| Package | What to edit |
|---|---|
| `space3d-render-data` | Scene components, handles, lighting settings, texture sources and vertex layouts |
| `space3d-render-geometry` | Mesh arena, CPU culling bounds and instance buffers |
| `space3d-ibl` | Environment baking, lighting compute shaders and BRDF lookup table |
| `space3d-render-pipeline` | Pipeline cache, shader generation and validation, forward and depth WGSL |
| `space3d-pipeline-cache` | The file that keeps compiled pipelines between runs |
| `space3d-render-resources` | GPU assets and textures, cubemap uploads, device capabilities, render-node contracts, output and ray tracing |
| `space3d-render-lod` | Runtime level selection, projected size, hysteresis and fallback to uploaded meshes |
| `space3d-render-extract` | Instance uploads, ECS sorting and batching, material caching |
| `space3d-render-post` | Bloom, exposure, grading, distortion, FXAA, screen effects and pooled textures |
| `space3d-render-presentation` | HDR output policy and calibration, presentation shader, overlay registration and ordering |
| `space3d-render-lighting` | Lighting, shadows, skybox and environment bindings |

Run `cargo test --locked --profile iterate -p space3d-render-lod --lib` for camera-driven
mesh selection. To check the actual GPU fallback and draw paths too, run
`cargo test --locked --profile iterate -p space3d-render-backend --lib -- lod::tests a_level_without_a_mesh --test-threads=1`.

Run `cargo test --locked --profile iterate -p space3d-render-presentation --lib`
to check HDR settings, shader validation and overlay ordering without building the frame driver.
For headless GPU coverage, run `cargo test --locked --profile iterate -p space3d-render --test hdr_output`
and `cargo test --locked --profile iterate -p space3d-render --test it -- overlay:: overlay_stages:: capture_hdr::`.

For example, after a shader change run
`cargo test --locked --profile iterate -p space3d-render-pipeline --lib`.
This runs the offline shader tests without building the renderer. The tests
that create pipelines on a real device stay in the backend. Run those with
`cargo test --locked --profile iterate -p space3d-render-backend --lib pipeline_device_tests -- --test-threads=1`.
Run `cargo test --locked --profile iterate -p space3d-render-post --lib`
to check post-processing without rebuilding the frame driver. Its GPU tests
request an offscreen device and submit their own passes. Run the backend
tests to check frame scheduling and interaction between packages. Building a full application after changing a dependency can
still recompile its consumers and relink the application.

Run `cargo test --locked --profile iterate -p space3d-render-lighting --lib`
to check shadow fitting in isolation. For an end-to-end edit loop run
`python src/scripts/bench-shadow-edit.py` from the root of a clean, disposable
checkout with an idle build cache. This warms the `headless_capture` example,
changes the directional shadow fade constant twice and restores the original
for the third timed build. Each sample includes Cargo startup, compilation
and the final executable link. Cargo's timing reports separate the example
from the library builds. For comparisons use the same script and toolchain
on both revisions. Discard samples with lock waits or unrelated rebuilds.
Use `python src/scripts/bench-shadow-edit.py --bloom` for the same measurement
with edits to the bloom shader knee (30, 31 and the original 32).

Run `cargo test --locked --profile iterate -p space3d-render-extract --lib`
to check batch ordering, material interning and mask iteration without the
backend or a GPU. To time an executable rebuild after changing the parallel
matrix gather threshold (31,744, 33,792 and the original 32,768 instances),
run `python src/scripts/bench-shadow-edit.py --gather`.

## Testing the jungle example

In `src/examples`, `jungle-world` owns the ground height, stream, paths,
collision grid, movement queries and ray casts. Only `glam` is a direct dependency.
The game constructs the meshes and registers the obstacles. This keeps plant
placement and walking on the same terrain. For example, a player wading in
the stream stands on the bed while a shot hits the water surface.

Run `cargo test -p jungle-world` to change those rules. Follow up with
`cargo test -p jungle_shooter` for the meshes, player, ruins and headless game.
The command to play is unchanged.

| Edit and binary | Packages before / after | Before | After |
|---|---|---:|---:|
| Step height, focused tests | 419 / 9 | 4.62 s | 1.46 s |
| Step height, game tests | 419 / 420 | 4.62 s | 5.77 s |
| Step height, playable game | 419 / 420 | 4.70 s | 6.86 s |
| Player radius, playable game | 419 / 420 | 4.85 s | 4.28 s |

Before extraction, the game test binary contained the collision tests. The
first two rows share that baseline. A step-height change now rebuilds both
the world library and its consumer when building the game. A player-only
change still compiles just the game. Prefer the smaller target for iterating
on collisions. Expect a cost when taking the same edit through to play.

These are pooled medians of two Windows rounds. Each cell has six accepted
samples except the game tests after extraction, which have five. The script
discarded 15 step-height attempts and seven player-radius attempts that waited
on Cargo locks. Other machine load varied too. One accepted game test rebuild
took 18.40 s. Counts include the root and build dependencies, plus dev
dependencies for tests.

Run the following from the changed checkout with a clean checkout of
`4a69d987` at `../story-before`. Use a primed shared cache. The test benchmark
rebuilds the selected test binary without running it. The game benchmark uses
`cargo build --locked --profile iterate -p jungle_shooter --bin jungle_shooter`.

```bash
export CARGO_BUILD_JOBS=5 CARGO_NET_OFFLINE=true
bench="$PWD/src/scripts/bench-crate-edits.py"
before() {
    (cd ../story-before && python "$bench" --jungle-world && python "$bench" --jungle-build)
}
after() {
    python "$bench" --jungle-world
    python "$bench" --jungle-world --parents
    python "$bench" --jungle-build
}
before
after
after
before

# A separate control edit in the player, with the opposite order.
python "$bench" --jungle-player
(cd ../story-before && python "$bench" --jungle-player && python "$bench" --jungle-player)
python "$bench" --jungle-player
```

## Editing input, particles and editor tools

Keep existing game imports. For a quick feedback loop, run
`cargo test --locked --profile iterate -p space3d-input` or select another package below.

| Edit | Focused package | Integration package |
|---|---|---|
| Action bindings, keyboard layout, pointer gestures and input events | `space3d-input` | `space3d-platform` owns windows and event dispatch |
| Keyboard shortcuts, text composition, key repeat and pointer cancellation in egui | `space3d-ui-input` | `space3d-ui` starts the egui pass and owns the overlay |
| Gesture scripts, input recording, RON playback data | `space3d-test-input` | `space3d-test` schedules the script on a test app |
| Spawn scheduling, forces, CPU tick replay and packing math | `space3d-particle-sim` | `space3d-particles` owns effect handles, ECS and GPU resources |
| Scene operations, component access and undo history | `space3d-editor-scene` | `space3d-editor` and `space3d-editor-host-tests` exercise the editor and its host bridge |
| Texture panel, project files and shared editor widgets | `space3d-editor-tools` | `space3d-editor` hosts the tools |
| Colors, spacing and egui styles | `space3d-ui-theme` | `space3d-ui` installs the theme |

### Headless tests after a window change

`space3d-test` uses input state and bindings from `space3d-input` directly.
It can still capture GPU frames. A change to wheel scrolling in the window
runner leaves both the harness and storybook test binaries up to date.
Use `cargo test --locked --profile iterate -p space3d-platform` to test
the window runner itself.

Use two clean disposable checkouts and the same Cargo cache. Run the
script from the changed checkout in both trees. The first edit changes
the number of pixels per scroll line. The second changes the frame time
limit inside the harness, which still requires both targets to rebuild.

```bash
export CARGO_BUILD_JOBS=5
bench="$PWD/src/scripts/bench-crate-edits.py"
measure_harness() {
    python "$bench" --harness
    python "$bench" --harness --parents
}
(cd /path/to/checkout-at-4a69d987 && measure_harness)
measure_harness
measure_harness
(cd /path/to/checkout-at-4a69d987 && measure_harness)
```

| Edit and test target | Packages before → after | Warm median before → after |
|---|---:|---:|
| Scroll scaling, harness | 183 → 176 | 6.26 → 1.30 s |
| Scroll scaling, stories | 265 → 258 | 11.59 → 1.82 s |
| Frame time limit, harness | 183 → 176 | 7.49 → 5.99 s |
| Frame time limit, stories | 265 → 258 | 8.39 → 12.33 s |

These Windows runs compared `4a69d987` with `a29dbcf6`. Counts include the
target, build and test dependencies. Each median pools six samples across
two rounds with the order reversed. Two samples with Cargo lock waits
were discarded. Other jobs were running. The story rebuild after a frame
limit edit got slower and ranged from 10.13 to 44.25 s after the change.
The repeatable benefit is skipping compilation after a window edit.

### Scene and particle integration

Run `cargo test --locked --profile iterate -p space3d-editor-scene --lib` to check scene edits.
The editor still exports `components`, `history` and `scene_ops` at their original paths.

For example, the simulation accepts an effect handle as a type parameter. A unit test
can pass `()` and compare two ticks replayed together with the same ticks over two
frames. The engine supplies its real handle and tests rendering in the integration
package. The texture panel and the UI plugin share a theme without either owning
the other's initialization code.

### Following input from a script to a widget

Both input consumers depend on `space3d-input` and can run without the window runner
or a renderer. Run `cargo test --locked --profile iterate -p space3d-test-input`
for recording and replay or substitute `space3d-ui-input` to test event translation.

For example, a test can hold Backspace for three ticks with
`space3d_test::InputScript::new().hold_key(0, KeyCode::Backspace, 3)`.
`TestApp::play` injects the press and release into the same `Input` resource
that a window feeds. The UI translator reads that resource and synthesizes
editing-key repeats using the app clock. Changing the repeat delay belongs in
`space3d-ui-input`. It leaves the recording and its serialized format alone.
Keep using `space3d_ui` and `space3d_test` in games that already depend on them.

For the integration path, run
`cargo test --locked --profile iterate -p space3d-ui -p space3d-ui-tests -p space3d-test`.
The console log test needs info-level logging if you set `RUST_LOG`.
The UI text layout test defines its own screenshot story. Workspace dependencies
on `space3d-stories` opt into the built-in catalog with the `engine` or `ui` feature.
The editor and the facade's `stories` feature both select `ui`, which includes
`engine`.

### Timing these edits

Use two disposable checkouts and the same toolchain and shared Cargo cache. From the
checkout containing the split, save the absolute path to the benchmark. In Bash, run

```bash
bench="$PWD/src/scripts/bench-crate-edits.py"
export CARGO_BUILD_JOBS=5
(cd /path/to/checkout-at-13de66f7 && python "$bench" --tools)
python "$bench" --tools
python "$bench" --tools --parents
```

The script edits the long-press delay, pre-age series threshold, texture noise scale
and tooltip delay. Each case warms the selected library test binary, then measures
three rebuilds with `cargo test --locked --profile iterate -p PACKAGE --lib --no-run`.
The last command measures the cost of rebuilding the original package after the split.
Times include Cargo startup, compilation and linking. They exclude test execution,
cold builds and game linking. Run on an idle machine. If Cargo reports a lock wait,
the script discards that sample and retries for up to nine attempts per case. Check
the sample counts and compiler output before comparing medians.

For the two input consumers use the same setup, with `353ce7a1` as the original
checkout. After setting `bench` above, run

```bash
for edit in --ui-input --test-input; do
    (cd /path/to/checkout-at-353ce7a1 && python "$bench" "$edit")
    python "$bench" "$edit"
    python "$bench" "$edit" --parents
done
```

`--ui-input` changes the key-repeat delay and then the frame delta clamp in the
UI host. The clamp stays in the same crate and serves as a control.
`--test-input` changes the release tick of a scripted drag. Each command restores
the edited source before returning.

To compare scene editing, run the same script with `--editor-scene` in checkouts
before and after the split. This changes a label in the Add menu and then the
editor's default window title. Run with `--editor-scene --parents` to include
rebuilding the editor host after the label change.

## Using action input in graphs and XR

Use `space3d-input` for action bindings and controller state. A graph can receive
the same actions in a headless test and in a window. The `platform` feature on
`space3d-graph` keeps its name and enables the action bridge without the window
runner. The XR runtime still needs the renderer for its two eye cameras.

```bash
cargo test --locked --profile iterate -p space3d-graph --features platform --test interpreter
cargo test --locked --profile iterate -p space3d-xr --test sim
```

For a warm rebuild comparison, use the same Cargo cache and two disposable
checkouts. From the checkout with this change run

```bash
bench="$PWD/src/scripts/bench-crate-edits.py"
export CARGO_BUILD_JOBS=5
(cd /path/to/checkout-at-4a69d987 && python "$bench" --direct-input)
python "$bench" --direct-input
```

These cases change the interpreter's step budget and the simulated camera's near
plane. Each rebuilds the corresponding integration test above with `--no-run`.
The script counts test dependencies, including the XR screenshot harness.
To see the runtime dependencies alone, run
`cargo tree --locked -e normal,build -p space3d-graph --features platform`
or `cargo tree --locked -e normal,build -p space3d-xr`.

## Editing dedicated server configuration and security

Use `cargo test --locked --profile iterate -p space3d-server-security --lib` for settings,
room tickets, passwords, bans and rate limits. Add `--no-default-features` to check the
build without password authentication. For the eight secret-loading scenarios, run
`cargo test --locked --profile iterate -p space3d-server-secrets-tests --test it`.
Both targets build independently of the server executable and database.

For a change to the token bucket, start with
`cargo test --locked --profile iterate -p space3d-server-admission`.
The replication server owns the per-link buckets. The gateway chooses its
keys and limits. Both supply the clock. Settings use protocol IDs directly
and no longer pull in the replication drivers.

Use the same benchmark script from the changed checkout in both trees.
Run `python src/scripts/bench-crate-edits.py --server-settings` to change
the default queue wait, then add `--parents` for the server library. Use
`--bucket-test` to change the refill rate in a unit test. That edit only
affects the test binary, so there is no corresponding parent rebuild.

| Edit and test target | Packages before → after | Warm median before → after |
|---|---:|---:|
| Queue wait, server security | 203 → 95 | 2.55 → 2.34 s |
| Queue wait, server | 258 → 259 | 13.24 → 8.64 s |
| Refill fixture, replication → server admission | 209 → 1 | 5.47 → 1.19 s |

These Windows runs compared `4a69d987` with `71f14418` using the shared
cache and five Cargo jobs. Each median pools six samples across two rounds
with the order reversed. Eight attempts with lock waits were discarded.
Other jobs were active. The server samples ranged from 7.98 to 43.41 s
before and 6.70 to 22.98 s after. Treat the server timings as noisy.
The clearest improvement is the independent refill test. With default
features disabled, the security package count fell from 198 to 54.

The server still exposes `space3d_server::config`, `space3d_server::security` and
`space3d_server::game::RoomSpec`. Run `cargo test --locked --profile iterate -p space3d-server`
to check the integration with the room manager and player service.

## Editing stories

Use `space3d-story-data` for story definitions, grouping, filters and parameter
values. Its only dependencies are `space3d-core` and Serde. The setup function
receives an `App` and the resolved parameters, so a test can call `Story::apply`
and inspect resources without starting the gallery. The viewer, game and screenshot
tests can keep importing the same types from `space3d_stories`.

| Change | Test command |
|---|---|
| Knob values, story definitions or filtering | `cargo test --locked --profile iterate -p space3d-story-data` |
| Runner or gallery with custom stories | `cargo test --locked --profile iterate -p space3d-stories --no-default-features` |
| Built-in catalog, including glTF, physics and particles | `cargo test --locked --profile iterate -p space3d-stories` |

The runner still depends on the renderer. The `engine` feature adds the built-in
catalog and its asset loaders. Add `--features ui` for the UI stories.

To measure a change to the formatting of a color parameter and a separate change
to the gallery's timing display, run these commands from a disposable checkout.
The second checkout supplies the original code. Use an idle shared Cargo cache.

```bash
bench="$PWD/src/scripts/bench-crate-edits.py"
export CARGO_BUILD_JOBS=5
(cd /path/to/checkout-at-4a69d987 && python "$bench" --story-data)
python "$bench" --story-data
python "$bench" --story-data --parents
```

The script times warm library test binary builds. The gallery edit always builds
the host. The color edit builds just the definitions after the split unless
`--parents` is set. Compare both targets before drawing conclusions about the cost
of integrating a story change.

## Editing assets and multiplayer code

Games can keep their existing imports. For example, `space3d_assets::edit::mesh::subdivide`
calls the same function that the mesh crate tests. To iterate on one algorithm, run
`cargo test --locked --profile iterate -p space3d-mesh-edit` or substitute the relevant
package below.

| Edit | Focused package | Also test before shipping |
|---|---|---|
| Mesh topology, normals, tangents, OBJ and glTF export | `space3d-mesh-edit` | `space3d-assets` for importer round trips and undo |
| Image filters, painting, resampling, image history | `space3d-texture-edit` | `space3d-assets` for encoding, decoding and loading |
| IDs, wire encoding, packet formats and delivery lanes | `space3d-replication-protocol` | `space3d-replication` for client and server interoperability |
| Clocks, tick pacing, latency, packet loss and in-memory links | `space3d-replication-transport` | `space3d-replication` for WebSockets and game simulation |

The editing libraries share `space3d-core` data types and build independently of each other.
The transport library uses the protocol's tick, link ID and lane types. Neither network
library depends on the ECS, HTTP, WebSockets or the database. Register plugins in the
runtime crates, where the engine owns the resources. Keep tests that need two layers in
the crate that already depends on both.

### Reproduce a warm edit

Use a disposable checkout with an idle Cargo cache. From the repository root, run
`python src/scripts/bench-crate-edits.py` and then
`python src/scripts/bench-crate-edits.py --parents`. The first run selects each small
crate. The second rebuilds the corresponding asset or replication test binary.
For a baseline, run the same script by absolute path from a checkout at `2140b2cd`.
It detects the old source locations and builds the original packages.

Each case warms `cargo test --locked --profile iterate -p PACKAGE --lib --no-run`.
It varies the weld attribute tolerance, contrast clamp, packet block limit or tick
slew rate twice, then restores the original value for the third sample. The times
include Cargo startup, compilation and linking. Inspect the compiler output for
unrelated rebuilds and repeat if any samples were discarded for lock contention.
These measurements exclude test execution. Full builds can recompile dependent
crates and relink games, so measure a game separately before making claims about it.

## Editing controller events and the asset browser

* Run `cargo test -p space3d-gamepad` to change the stick dead zone, trigger thresholds,
  device events or Android key and touch mapping. Tests inject `PadEvent` values
  into `Pads` and inspect the same `space3d_input::Input` used by the game. The window
  runner still owns device polling, focus and the decision to start gilrs.
  Existing `space3d_platform::gamepad` imports work.
* Run `cargo test -p space3d-editor-browser` for folder scans, the thumbnail cache,
  tile selection and drag payloads. Keep an `AssetBrowser` across frames and handle
  the returned `AssetAction` values in the host. The scene, prefab jobs, spawning
  and undo history stay there. Games and editor extensions can keep importing
  `space3d_editor::AssetBrowser`.

These Windows timings cover warm rebuilds of the library test binary after a
stick dead zone or tile width change. Package counts include the root, build and
dev dependencies. The parent column includes rebuilding the changed dependency.

| Edit | Packages before / focused / parent | Before | Focused | Parent |
|---|---|---:|---:|---:|
| Gamepad | 226 / 40 / 227 | 2.93 s | 1.45 s | 3.16 s |
| Asset browser | 308 / 159 / 310 | 4.42 s | 2.32 s | 5.62 s |

Each cell is the median of nine samples over three rounds for gamepad edits or
six samples over two rounds for the browser. Seven attempts waited for a Cargo
lock and were discarded. Both parent builds were slower overall. The platform
parent alone ranged from 2.45 to 8.99 s under shared load. These measurements
support running focused tests during edits. They do not predict launch times.

We also tried putting the browser in `space3d-editor-tools`. Its two rounds gave
5.24 / 2.25 / 5.81 s for 308 / 158 / 309 packages, with three lock waits excluded.
The model editor depends on those tools, so changing one tile also recompiled
the model editor. The standalone browser uses the same file helpers and avoids
that rebuild. The small timing difference between layouts is within the observed
variation. Both editor parent counts include the new gamepad dependency.

To repeat on a primed shared cache, run the commands below from a disposable checkout
of this change. Place a clean checkout of `4a69d987` at `../story-before`. Use the
script from `1b00564` in a checkout of that revision to reproduce the intermediate
editor tools layout with `--asset-browser`.

```bash
export CARGO_BUILD_JOBS=5 CARGO_NET_OFFLINE=true
bench="$PWD/src/scripts/bench-crate-edits.py"
for edit in --asset-browser --gamepad; do
    (cd ../story-before && python "$bench" "$edit")
    python "$bench" "$edit"
    python "$bench" "$edit" --parents
done
```
