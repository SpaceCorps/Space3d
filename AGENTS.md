# Space3d — contributor & agent guide

Rust cross-platform game engine (desktop, web/wasm, Android, iOS). Cargo workspace, edition 2024, Rust 1.101.0.

## Rules
1. **Latest stable versions only.** Every dependency is pinned to its newest stable release
   (no alpha/beta/rc). Before adding a crate, check `cargo search --limit 1 <crate>` /
   crates.io `max_stable_version`. Prefer `[workspace.dependencies]` entries in the root
   `Cargo.toml` via `foo.workspace = true`.
2. **Never block the frame.** I/O goes through `space3d_tasks::{spawn, AsyncQueue}`; CPU work
   through `spawn_compute`. Systems poll `Task::poll()` — never `.block()` in engine code.
3. **Everything is a `Plugin`.** Each crate exposes `XxxPlugin: space3d_core::Plugin`.
   Systems are `FnMut(&mut SystemCtx)` registered on a `Stage`.
4. **Deterministic simulation** runs in `Stage::FixedUpdate` at `TickRate` (default 60 Hz).
   Tests drive time with `App::step_ticks(n)` — never wall-clock.
5. **Cross-platform.** All runtime crates must `cargo check --target wasm32-unknown-unknown`.
   Native-only pieces are gated with `#[cfg(not(target_arch = "wasm32"))]` and provide a web
   fallback or a clear `Unsupported` error.
6. **Testable.** Unit tests next to code, integration tests in `tests/`. GPU tests must skip
   (not fail) when no adapter is available. Visual output is verified with golden screenshots
   via `space3d-test`.
   Build a scene once for all tests, not once per test: read `space3d test guide`
   (`src/crates/space3d-cli/src/commands/test_guide.md`) before writing tests.
7. **Never steal focus.** Windowed runs from tests, scripts, CI or agents must not take the
   developer's focus. The platform runner's background mode (`space3d_platform::background`)
   is on automatically when `CI`, `CLAUDECODE`, `SPACE3D_EXIT_AFTER_FRAMES`/`_SECS` is set, or
   via `SPACE3D_BACKGROUND=1` / `set_background_mode(true)`. Prefer headless runs
   (`SPACE3D_HEADLESS=1`, `RenderPlugin::headless`) whenever a window isn't needed.
8. `cargo fmt`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`
   must pass.
9. **Patched crates live in `src/third_party/`** (`[patch.crates-io]`, not workspace members):
   `epaint` carries kinsoku line breaking for Chinese and Japanese and three UAX #14 rules for all
   scripts (no break before U+00A0, none after an ASCII opening bracket, none next to a word
   joiner U+2060). After an egui bump run
   `python3 src/scripts/update-epaint.py`; after editing `src/third_party/epaint`, `--refresh` the patch
   (`src/third_party/README.md`).
10. **Games in C# (`src/dotnet/`, a preview) and their crates change together.** Whoever changes
   `space3d-dotnet-wire` runs `cargo run -p space3d-dotnet-gen` and commits the made files; whoever
   changes what a bridge crate does looks at `src/dotnet/src` in the same commit. Only
   `.github/workflows/dotnet*.yml` needs .NET, nothing else here does. See `src/dotnet/README.md`.

## Crate map
| crate | role |
|---|---|
| `space3d-core` | App, Plugin, ECS (hecs), Resources, Events, Stage schedule, fixed tickrate, Transform |
| `space3d-tasks` | async runtime bridge (tokio native / wasm-bindgen-futures web), `Task`, `JoinOnDrop`, `AsyncQueue`; more tests in `space3d-tasks-tests` |
| `space3d-render-readback` | Culling statistics and SDR/HDR frame transfers from the GPU |
| `space3d-render-targets` | Camera grouping, viewport clipping, pass formats and reusable frame textures |
| `space3d-render` | wgpu renderer: meshes, materials, cameras, lights, instancing, HDR frame modes + tonemapping, post (bloom, FXAA, vignette, CA, grain), RenderNode extension API, overlay stages, headless capture; see src/docs/graphics/ |
| `space3d-particle-data` | Particle definitions, curve sampling, RON parsing and validation |
| `space3d-particle-material` | Particle vertex formats, textures and draw pipelines for sprites, strips and distortion |
| `space3d-particle-sim` | Spawn scheduling, layer sizing, deterministic tick replay and CPU particle kernels |
| `space3d-particles` | GPU/CPU particle system: emitters, effect prefabs (RON), curves, flipbooks, soft particles, bridges; see src/docs/graphics/particles.md |
| `space3d-mesh-edit` | CPU mesh operations, tangents and OBJ/glTF export |
| `space3d-texture-edit` | RGBA8 image operations, brushes and image history without file codecs |
| `space3d-assets` | asset server, handles, image/glTF/OBJ loading, hot reload, texture & mesh editing ops |
| `space3d-net` | HTTP client/server, WebSocket client/server, native + web |
| `space3d-player-services` | Player service REST contracts and optional native and web HTTP client |
| `space3d-replication-protocol` | Packet formats, IDs and wire codecs without networking or ECS |
| `space3d-replication-schema` | Replicated ECS components, inputs, messages, entity mapping, simulation schedule, snapshot buffers and component codecs |
| `space3d-replication-transport` | Transport traits, in-memory links, link conditioning, network clocks, traffic budgets and statistics |
| `space3d-replication` | multiplayer netcode shared by client + server (wasm-clean): transports, protocol, delta snapshots, interest, prediction/reconciliation, interpolation, test harness |
| `space3d-replication-stall-tests` | tests of a server that falls behind its clients (nobody punished, everyone back in step), and of one that runs several or no ticks in an update (snapshots keep coming, predictions hold) |
| `space3d-server-fleet` | Fleet messages, leases, server presence and room allocation |
| `space3d-server-load` | Native headless client load tests, metrics sampling and service-level objectives |
| `space3d-server-matchmaking` | Native lobby state, queue matching and build compatibility for server allocation |
| `space3d-server-ops` | Native process lifecycle, clocks, health probes and metrics |
| `space3d-server-admission` | Token buckets and secret comparison shared by the gateway and replication server |
| `space3d-server-security` | Native server configuration, secrets, room tickets, passwords, rate limits, bans and the accounts deleted a short while ago |
| `space3d-server-transport` | Native game callbacks, WebSocket links and connection admission |
| `space3d-server` | dedicated authoritative game server + player service (auth, matchmaking, lobbies, fleet, checkpoints, admin/metrics); see src/docs/server.md |
| `space3d-server-erasure` | Deleting a player's account and what is stored about them from the player service's database, in one transaction (native) |
| `space3d-server-erasure-tests` | tests of account deletion: what goes and stays, that nothing brings it back, bans and running rooms |
| `space3d-db` | SQLite (rusqlite, native), KV + save slots + migrations, web fallback |
| `space3d-workflow-templates` | Generate GitHub Actions workflows for game projects without an HTTP client |
| `space3d-github` | GitHub REST: releases, issues (crash reports), CI templates |
| `space3d-audio` | kira-based audio, spatial emitters |
| `space3d-physics` | rigid bodies, colliders, raycasts |
| `space3d-scene` | scene/prefab serialization (RON), save/load |
| `space3d-level` | what a game needs to load `assets/scene.ron`: render component reprs, `MeshSource`, `Tags`, `RuntimeOnly`, `load_level` (re-exported as `space3d::level`) |
| `space3d-level-assets` | shows the models and pictures that a level names by path (re-exported as `space3d::level_assets`); see src/docs/level-assets.md |
| `space3d-graph` | visual scripting: node graphs (RON) on entities, deterministic fixed-tick interpreter with a step budget, node library, `graph_node!`; see src/docs/visual-scripting.md |
| `space3d-input` | InputPlugin, injectable state and actions, keyboard layouts and touch gestures |
| `space3d-gamepad` | Filter controller events and map Android inputs into the shared input state |
| `space3d-platform` | winit runner: desktop, web, Android, iOS; input |
| `space3d-metal-sim` | Apple's Simulator only: its Metal aborts on indirect command buffers, which wgpu 31 tries while it opens a device (gfx-rs/wgpu#11504); this makes it answer no, and the renderer calls it |
| `space3d-ui-theme` | egui density presets, style synchronization and theme previews without the renderer |
| `space3d-ui-input` | egui event translation, key repeat, IME and pointer cancellation without the renderer |
| `space3d-ui-srgb-blit` | draws an sRGB texture's bytes into a linear one where the GPU cannot copy them (WebGL2, GLES), for textures shown in egui; tests in `space3d-ui-tests` |
| `space3d-ui` | egui integration, debug overlay, profiler |
| `space3d-editor-model` | Model editing, mesh operations, face picking and offscreen preview without the editor host |
| `space3d-editor-scene` | Editor scene operations, component access and undo history without the editor host |
| `space3d-editor-tools` | Texture and project panels, egui widgets and file jobs without the editor host |
| `space3d-editor-viewport` | editor cameras, surface picking and transform gizmos |
| `space3d-editor-viewer` | Storybook viewer plugin, offscreen apps and live views |
| `space3d-editor-browser` | Asset folder scans, the thumbnail cache, tile selection and drag payloads |
| `space3d-editor` | scene inspector, texture editor, model editor; host mode when a web page frames it (`src/host/`, tests in `space3d-editor-host-tests`), see src/docs/editor.md |
| `space3d-editor-protocol` | the JSON messages between a framed editor and its page (Studio) |
| `space3d-host-bridge` | web only: the parent page's messages in, JSON posts out |
| `space3d-editor-reports` | what a framed editor tells its page, and when |
| `space3d-component-values` | for editors: change, check and compare component values as scene files hold them |
| `space3d-scene-ids` | for editors: an id of its own for every entity of a scene file |
| `space3d-scene-loss` | for editors: what of a scene file would be lost when it is loaded and written again |
| `space3d-scene-outline` | for editors: what is in a scene, as a list in the order of its file |
| `space3d-placement` | for editors: world places, keeping them under another parent, putting things on a surface |
| `space3d-view-fit` | where a camera has to stand to see everything |
| `space3d-ground-grid` | for editors: the grid on the ground |
| `space3d-selection-outline` | for editors: outlines around what is selected or under the pointer |
| `space3d-box-select` | for editors: what a box drawn on the screen touches |
| `space3d-axis-widget` | for editors: the small axes in a corner of the view |
| `space3d-view-icons` | for editors: icons of lights, cameras and empty things |
| `space3d-view-guides` | for editors: lines of a light's direction or range and a camera's view |
| `space3d-showcase` | Deterministic graphics assets and scenes shared by Storybook, the example and performance tests |
| `space3d-story-data` | story definitions, knob values, filtering and setup without the gallery or renderer |
| `space3d-stories` | Engine stories, gallery and batch screenshots |
| `space3d-render-lod` | Camera-driven mesh level selection and fallback while meshes upload |
| `space3d-render-resources` | GPU assets, node contracts, device capabilities and ray tracing |
| `space3d-pipeline-cache` | compiled pipelines kept on disk between runs: file format, one cache per device |
| `space3d-render-extract` | ECS batching, material caching and instance uploads |
| `space3d-render-post` | post-processing, screen effects and transient texture pool |
| `space3d-render-lighting` | directional shadow fit, skybox and environment bindings |
| `space3d-prepared` | test fixtures built once: in memory, and on disk for one-process-per-test runners; no dependencies; `space3d test guide` explains it; tests in `space3d-prepared-tests` |
| `space3d-test-image` | image comparisons and PNG I/O without app or renderer dependencies |
| `space3d-test-input` | input scripts, gesture builders, recording and replay without the headless renderer |
| `space3d-test` | test harness: headless app, input simulation, golden screenshot diffing |
| `space3d-dotnet-wire` | games in C#: the memory that Rust and .NET share, written by hand only here |
| `space3d-dotnet-gen` | games in C#: makes the C#, JavaScript and Markdown files from that layout |
| `space3d-dotnet-rows` | games in C#: slots, and entities copied to rows and back |
| `space3d-dotnet-scenes` | games in C#: scene files with C# components, bodies and meshes that go with their entity |
| `space3d-dotnet-host` | games in C#: the plugin that runs the rules in the fixed tick and does their commands |
| `space3d-dotnet-buttons` | games in C#: buttons on the screen, for a finger or the mouse |
| `space3d-dotnet-bounds` | games in C#: the box around a model file, read without decoding the model |
| `space3d-dotnet-files` | games in C#: the files of a game, for the bridge and the engine's loaders |
| `space3d-dotnet-web`, `space3d-dotnet-native` | games in C#: the engine as a browser module and as a native library |
| `space3d-dotnet-window` | games in C#: a window around the bridge, for the desktop player |
| `space3d-dotnet-bridge-tests`, `space3d-dotnet-growth-tests` | tests of these; what stays in memory when things come and go |
| `space3d-dotnet-schema` | multiplayer games in C#: the protocol that C# describes, registered by server and client |
| `space3d-dotnet-server` | multiplayer games in C#: the engine's dedicated server around C# rooms, loaded by `src/dotnet/src/Space3d.Server` |
| `space3d-dotnet-server-tests` | tests of these two, and the server in memory that the C# tests drive |
| `space3d-dotnet-client` | multiplayer games in C#: the engine's replication client behind the C# `Net`, for the desktop player and the page |
| `space3d-dotnet-client-tests` | tests of it, against the server in memory |
| `space3d-dotnet-online` | multiplayer games in C#: where the server is, the player's guest account, and the way into a room |
| `space3d-dotnet-online-tests` | tests of it, against a real server on this machine |
| `space3d-dotnet-steer-bench` | games in C#: the sample's steering written in Rust, to compare the speed |
| `space3d-dotnet-scene-bench` | games in C#: the bench scene as a game in Rust, without a window, to compare whole ticks |
| `space3d-cli` | `space3d` binary: new/run/build/test/stories/snapshot/publish |
| `space3d` | facade + prelude |
