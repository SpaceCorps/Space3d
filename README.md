# Space3d — a cross-platform 3D game engine in Rust

[![CI](https://github.com/SpaceCorps/Space3d/actions/workflows/ci.yml/badge.svg)](https://github.com/SpaceCorps/Space3d/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/SpaceCorps/Space3d?label=release)](https://github.com/SpaceCorps/Space3d/releases/latest)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue)](LICENSE)

Space3d is an open-source Rust game engine for **Windows, macOS, Linux, the web, Android and iOS**.
Build a scene in the editor, render it with **wgpu**, and test gameplay one tick at a time with
`cargo test`. The same Rust game code runs natively and in the browser through WebAssembly.

**[Try the 3D editor](https://space3d.dev/play/editor/)** · [Play the examples](https://space3d.dev/examples.html) · [Quickstart](#quickstart) · [Engine tools](#engine-tools) · [Documentation](https://space3d.dev/docs/) · [CLI reference](https://space3d.dev/cli/)

[![Eleven survivors fire from behind a barricade as a horde of zombies advances across a suspension bridge](src/site/public/video/bridge-defense.webp)](https://space3d.dev/video/bridge-defense.mp4)

**[Watch the bridge defense with sound](https://space3d.dev/video/bridge-defense.mp4)** (20 seconds) · A scripted scene rendered in Space3d with 10,000 zombies.

[Play the space battle](https://space3d.dev/play/graphics_showcase/) or [read its Rust source](src/examples/graphics_showcase). Press **1** to toggle bloom, **2** for shadows or **Q** to switch quality presets.

## Quickstart

Download the [Rust runtime SDK and CLI](https://space3d.dev/downloads/#rust) for your desktop platform.
Use both archives from [Space3D 0.5.0](https://github.com/SpaceCorps/Space3d/releases/tag/v0.5.0).
Compare each archive’s SHA-256 hash with its matching checksum. On Windows, choose the
`-signed.zip` files and check that the engine DLL and CLI list **SpaceCorps Technology AB**
as the publisher in Properties → Digital Signatures. Add the extracted CLI to your PATH.
Extract the SDK, set `SPACE3D_SDK` to its absolute path and install Rust with rustup and Python 3.11+.

```sh
space3d new pilot --runtime
cd pilot
python build.py --test
python build.py --run
```

Change `game.rs` and run the test again. Add `--release` to optimize gameplay.
The engine stays optimized in both modes. The [runtime guide](src/runtime/README.md)
also covers native Rust extensions, which require the SDK's exact compiler.
For C#, download the [.NET starter kit](https://space3d.dev/downloads/#dotnet) from the same release
and follow the [C# setup guide](src/dotnet/README.md).

### Build from source

Install [Rust](https://rustup.rs/) 1.98 or newer. On Linux, install the [native development libraries](src/docs/platforms.md#desktop) first.
Use a [prebuilt CLI](https://space3d.dev/downloads/#rust) or build it from source with Cargo.

```sh
cargo install --locked --git https://github.com/SpaceCorps/Space3d --tag v0.5.0 space3d-cli
space3d new my_game --rev v0.5.0
cd my_game
space3d run
```

Move the cube with **WASD** or the **arrow keys**. Close the window, change `PLAYER_SPEED`
in [`src/lib.rs`](src/crates/space3d-cli/templates/basic/src/lib.rs) from `3.0` to `6.0`, then run
`space3d run` again. The cube now moves twice as fast.

| In your game directory | What happens |
| --- | --- |
| `space3d editor` | Edit the objects, lights and camera in `assets/scene.ron`. |
| `space3d test` | Run gameplay tests and generate a screenshot comparison report. |
| `space3d serve --watch` | Play at [localhost:8080](http://localhost:8080) and rebuild on save. |
| [`space3d assets`](src/docs/open-assets.md) | Search open models and sound effects, fetch pinned files, verify imports and check triangle budgets. |
| `space3d doctor` | Check your toolchain and get commands for missing platform dependencies. |

For a physics game, start with `space3d new arena --template 3d`. For a client and an
authoritative server, use `space3d new party --template multiplayer`.
The [getting started guide](src/docs/getting-started.md) walks through the generated files.

## Engine tools

The [scene editor](src/docs/editor.md) and the game share `assets/scene.ron`. In a basic or 3D
Rust project, try adding a tree beside a path and a footstep sound for the player.

```sh
space3d assets search "tree oak" --kind model
space3d assets show nature-tree-oak
space3d assets show sfx-oga-footsteps-wood01
space3d assets fetch nature-tree-oak
space3d assets fetch sfx-oga-footsteps-wood01
space3d assets verify
space3d assets credits
```

[Search the catalog online](https://space3d.dev/#catalog) or use the CLI's offline index.
Review the licence evidence in `show` before fetching. The CLI downloads selected files from
pinned GitHub revisions. Keep the [import receipts](src/docs/open-assets.md) in `space3d-assets/`.

| Task | How the tools fit together |
| --- | --- |
| Place a prop | Set a [level model](src/docs/level-assets.md) to `assets/models/nature-tree-oak.glb`. Move it with `space3d editor` and give it a [collider](src/crates/space3d-physics) if it should block the player. |
| Animate a character | Use a rigged GLB with clips, or [retarget a BVH recording in Blender](src/scripts/character/README.md). Check it in [character_preview](src/crates/space3d/examples/character_preview.rs), then blend idle and walk with [CharacterAnimator](src/crates/space3d-assets/src/character/animator.rs). The level model loader is for static geometry. |
| Add sound and behaviour | Play `assets/sounds/sfx-oga-footsteps-wood01.ogg` through a [spatial emitter](src/crates/space3d-audio) when game logic detects a footfall. Use [visual scripts](src/docs/visual-scripting.md) for scene interactions. |
| Check the result | The [Claude Code plugin](https://space3d.dev/claude-code.html) supplies the [space3d-game skill](src/integrations/claude-code/skills/space3d-game/SKILL.md) and an [AGENTS.md template](src/integrations/claude-code/AGENTS.template.md). Ask the agent to verify imports, test a fixed number of ticks and show the screenshot diff. |

[Walk through motion capture, clip blending and footsteps](https://space3d.dev/blog/character-animation-bvh-to-glb/)

## Use the same release across projects

The CLI and the engine are separate dependencies. The source example pins both to
[v0.5.0](https://github.com/SpaceCorps/Space3d/releases/tag/v0.5.0). Pass `--rev v0.5.0`
to `space3d new` with any template to pin the engine and its text layout patch together.

For an existing Rust workspace, keep your feature selections and use the same Git URL
and revision for every direct Space3d dependency. For example, a workspace with the
default engine features can use the following entries in its root `Cargo.toml`.

```toml
[workspace.dependencies]
space3d = { git = "https://github.com/SpaceCorps/Space3d", rev = "v0.5.0" }

[patch.crates-io]
epaint = { git = "https://github.com/SpaceCorps/Space3d", rev = "v0.5.0" }
```

Member crates can then use `space3d.workspace = true` in `[dependencies]`.
Run `cargo check`, review and commit the updated `Cargo.lock`, and use `--locked` in CI.
If you maintain a local copy of [the text layout patch](src/third_party/README.md),
refresh it from the same revision instead of adding a second patch.

When upgrading from 0.2, update checkout-relative paths from `crates/`, `examples/`
and `third_party/` to `src/crates/`, `src/examples/` and `src/third_party/`.
The workspace manifest stays at the repository root.

## Playable Rust examples

Each demo runs in the browser. To run one locally, clone this repository and use its package name
from the repository root, for example `cargo run --locked -p hello_cube`.

| Play in the browser | Try this | Source |
| --- | --- | --- |
| [Hello cube](https://space3d.dev/play/hello_cube/) | Press **Space** to pause the rotation. Follow the camera, light and mesh setup in one file. | [`hello_cube`](src/examples/hello_cube/src/lib.rs) |
| [City at dusk](https://space3d.dev/play/city_demo/) | Press **F** to fly through the procedural city. Look for reflections on the wet streets. | [`city_demo`](src/examples/city_demo) |
| [Physics playground](https://space3d.dev/play/physics_playground/) | Click to drop a rigid body, then press **R** to make it rain. | [`physics_playground`](src/examples/physics_playground) |
| [GPU instancing](https://space3d.dev/play/instancing_million/) | Watch the moving band of cubes and compare the instance count with the bytes uploaded per frame. | [`instancing_million`](src/examples/instancing_million) |
| [Save game](https://space3d.dev/play/save_game/) | Collect coins, save with **F5**, then restore with **F9**. | [`save_game`](src/examples/save_game) |

[Browse all examples](src/examples) · [Renderer performance and measurements](src/docs/performance.md)

## How Space3d works

- **Game logic** runs in systems that operate on a [hecs entity component system](src/crates/space3d-core). Put simulation in `Stage::FixedUpdate` (60 Hz by default) and frame-dependent work in `Stage::Update`. Plugins group related systems and resources.
- **[Offline mesh tools](src/docs/character-assets.md)** drape cloth, remesh bodies, bake normal and occlusion maps and render transparent PNG cards with `space3d mesh`.
- **3D rendering** uses [wgpu](src/docs/graphics.md) for physically based materials, shadows, HDR, GPU instancing and [particles](src/docs/graphics/particles.md). Import glTF models, tune lighting in the [scene editor](src/docs/editor.md) and add custom render passes with [render nodes](src/docs/graphics/frame.md).
- **Game assets and simulation** include [asynchronous asset loading](src/crates/space3d-assets), [Rapier physics](src/crates/space3d-physics), [spatial audio](src/crates/space3d-audio) and [visual scripting](src/docs/visual-scripting.md). The editor and game share the same scene file.
- **Multiplayer** clients send input to a [dedicated Rust game server](src/docs/server.md). The [arena example](src/examples/multiplayer_arena) shows how to share simulation code, predict movement on the client and reconcile it with server snapshots.

### Test gameplay without a GPU

At 60 ticks per second, holding **Right** for 30 ticks should move the player half a second's
worth of distance. The [starter game's input tests](src/crates/space3d-cli/templates/basic/tests/input.rs)
check that rule without opening a window. Run them with `cargo test --test input` inside `my_game`.

```rust
use my_game::{GamePlugin, PLAYER_SPEED};
use space3d::prelude::*;
use space3d::test::prelude::*;

#[test]
fn move_right_for_half_a_second() {
    let mut app = TestApp::no_render();
    app.add_plugin(GamePlugin);
    app.step(); // Spawn the player.

    let player = app.find_by_name("player").unwrap();
    let start = app.translation(player);
    app.hold_key(KeyCode::ArrowRight, 30);

    let distance = app.translation(player).x - start.x;
    assert!((distance - PLAYER_SPEED * 0.5).abs() < 1e-3);
}
```

For visual tests, [save a reference screenshot](src/docs/testing.md) and inspect the expected,
actual and difference images when a frame changes. Screenshot tests skip when no GPU adapter
is available. Use [Storybook](src/docs/storybook.md) to isolate a scene or material and render a gallery of variations.

## Platform support

| Target | Graphics | Release build |
| --- | --- | --- |
| Windows, macOS, Linux | DirectX 12, Metal, Vulkan or OpenGL ES, depending on the OS | `space3d build --release` |
| WebAssembly | WebGPU with a lower-detail WebGL2 fallback | `space3d build --target web --release` |
| Android | Vulkan or OpenGL ES | `space3d build --target android --release` |
| iOS | Metal | `space3d build --target ios --release` |

See the [platform setup guide](src/docs/platforms.md) for the WebAssembly toolchain, Android SDK and NDK,
and Xcode on macOS. The [web build guide](src/docs/web-size.md) covers compression and hosting.

**Can I write a game in C#?** The [C# SDK preview](src/dotnet/README.md) exposes a subset of the
engine on desktop, in the browser and on Android (on iOS as a first proof). Its API can change. Rust
projects do not require .NET.

## Repository layout

Run Cargo from the repository root. The [workspace manifest](Cargo.toml) and [toolchain pin](rust-toolchain.toml)
apply to the whole project.

| Directory | Contents |
| --- | --- |
| [`src/crates/`](src/crates) | [Engine API](src/crates/space3d), [renderer](src/crates/space3d-render), [editor](src/crates/space3d-editor), [CLI](src/crates/space3d-cli) and supporting Rust crates |
| [`src/examples/`](src/examples) | Playable demos, sample games and servers |
| [`src/dotnet/`](src/dotnet) | C# SDK, templates, tools and tests |
| [`src/docs/`](src/docs) · [`src/site/`](src/site) · [`src/daily/`](src/daily) | Engine guides, [space3d.dev](https://space3d.dev/) and the example publishing schedule |
| [`src/integrations/`](src/integrations) · [`src/scripts/`](src/scripts) | Developer integrations, build scripts and benchmarks |
| [`src/third_party/`](src/third_party) | Vendored dependencies and patches |

**Updating a local checkout?** Change path dependencies from `crates/space3d` to `src/crates/space3d`
and the `epaint` patch from `third_party/epaint` to `src/third_party/epaint`. When creating a game
with `--space3d-path`, pass the repository root to the updated CLI.

## Contributing

Read the [contributor guide and crate map](AGENTS.md). To try a change locally, run the cube example
and the workspace checks from the root.

```sh
cargo run --locked -p hello_cube
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Built by [SpaceCorps](https://spacecorps.tech) for [SpaceCorps 2027](https://play.spacecorps.tech/).
See also [Space3d Molecular](https://github.com/SpaceCorps/Space3d-Molecular), a molecular dynamics viewer built on the engine.

## License

Space3d is licensed under the [Apache License 2.0](LICENSE). See [NOTICE](NOTICE) for copyright and third-party notices.

The Apache License 2.0 also covers all earlier revisions and other branches, including those that
still carry the proprietary license text from before the source was published.

Unless you say otherwise, any contribution you submit for inclusion in Space3d is licensed
under the same terms, without additional conditions.
