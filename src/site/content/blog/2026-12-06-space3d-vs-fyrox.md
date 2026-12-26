---
title: Space3d vs Fyrox: Rust Game Engines With an Editor, Compared
description: Fyrox 1.0 and Space3d are Rust game engines that both ship an editor. How they differ: scene graph vs ECS, OpenGL vs wgpu, testing, web and mobile support.
date: 2026-12-06
slug: space3d-vs-fyrox-rust-game-engine-comparison
tags: [comparison, rust, fyrox, engines]
image: /img/blog/2026-12-06-ui-tools.webp
image_width: 960
image_height: 540
alt: The Space3d egui debug tools over a running scene, with the compact theme, the debug overlay and the profiler panels open
---

[Fyrox](https://fyrox.rs) is the other Rust game engine with a real scene editor, and with its 1.0 release in March 2026 it became the first Rust engine of its size to call itself stable. Space3d is younger and also ships an editor, so the two are natural to compare. They are built very differently, though: Fyrox is a classic scene-graph engine with an editor at its centre, much like Godot or Unity but written in Rust, while Space3d is a code-first ECS engine with deterministic simulation and a test harness at its centre. This article compares them as of December 2026.

The picture above shows Space3d's egui tools (debug overlay, profiler and console). Fyrox's own editor is shown on the [Fyrox website](https://fyrox.rs) and in the [Fyrox book](https://fyrox-book.github.io/).

## Space3d vs Fyrox at a glance

| | Space3d | Fyrox |
|---|---|---|
| Latest version | `0.1.0` on `main`, built from source | [1.0.1](https://crates.io/crates/fyrox) (March 2026); 2.0 in development |
| License | Apache-2.0 | MIT |
| World model | ECS (hecs) with systems on fixed stages | Scene graph of nodes with scripts and plugins |
| Renderer | wgpu (Vulkan, Metal, DX12, WebGPU, WebGL2) | OpenGL in 1.x; a wgpu backend is being added for 2.0 |
| Editor | Inspector, gizmos, texture and model editors; also [in the browser](/play/editor/) | Full scene editor, project manager, animation and UI editors |
| Export targets | Windows, macOS, Linux, web, Android, iOS | Windows, macOS, Linux, web, Android |
| Testing | Headless `TestApp`, input simulation, golden screenshots | Standard Rust tests |
| AI policy | Developed with Claude Code, documented for agents | "No AI/LLM was (and never will be) used in development" |

Fyrox's details come from its [README](https://github.com/FyroxEngine/Fyrox), its [changelog](https://github.com/FyroxEngine/Fyrox/blob/master/CHANGELOG.md) and the [Fyrox 1.0 announcement](https://fyrox.rs/blog/post/fyrox-game-engine-1-0-0/).

## How mature is each engine?

Fyrox has been developed since 2019 and took seven years to reach 1.0. It has a book, demo projects, a Discord and larger games built by its author and community, such as the third-person shooter [Station Iapetus](https://github.com/mrDIMAS/StationIapetus). Its 1.0 changelog is long and mostly about editor polish and stability, which is what you want from a 1.0.

Space3d published its source in November 2026 and is at 0.1.0. It is younger than Fyrox by years, and it has no prebuilt editor binaries: you install the `space3d` CLI from source. If stability promises matter most to you, Fyrox's 1.0 is the stronger claim.

## Scene graph or ECS?

This is the key design difference. In Fyrox you build a scene in the editor from nodes (meshes, lights, cameras, rigid bodies, sounds), attach scripts written in Rust to nodes, and the editor runs your game. It is a familiar model if you come from Godot or Unity. Fyrox also supports reloading game code while the editor runs, through its `fyrox-dylib` crate.

Space3d has no node tree. Entities are plain data in an ECS, behaviour lives in systems, and the whole game is a function that registers plugins:

```rust
use space3d::prelude::*;

fn build(app: &mut App) {
    app.add_plugin(DefaultPlugins::new().title("Hello cube"));
    app.add_system(Stage::Startup, |ctx| {
        let cube = ctx.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(1.0));
        ctx.world.spawn((Transform::default(), Mesh3d(cube), Material::srgb(0.9, 0.4, 0.2)));
    });
}

space3d::main!(build);
```

Simulation runs in `Stage::FixedUpdate` at a fixed 60 Hz tick, and tests advance time with `App::step_ticks(n)` rather than the wall clock. If you like to compose a level visually and attach code to objects, Fyrox will feel natural. If you prefer data-oriented code and reproducible runs, Space3d fits better.

## Rendering and platforms

Fyrox 1.x renders through OpenGL (its `fyrox-graphics-gl` crate), with WebGL2 on the web. Its repository already contains a `fyrox-graphics-wgpu` crate on the 2.0 branch, and the work-in-progress 2.0 changelog lists "Wgpu support". Fyrox 1.0 also reduced video memory use by switching some render targets to a packed format. Its export CLI, added in 1.0, builds for Windows, Linux, macOS, WebAssembly and Android, and the project's [examples run in the browser](https://fyrox.rs/examples.html).

Space3d renders through wgpu on every platform: DirectX 12 or Vulkan on Windows, Metal on macOS and iOS, Vulkan or GLES on Linux and Android, and WebGPU or WebGL2 on the web. It draws ECS entities with automatic GPU instancing, culls on the GPU, and has HDR, bloom, [fog, SSAO and SSR](/blog/fog-ssao-ssr-api-rust-renderer-postprocess/), [GPU particles](/blog/gpu-particles-rust-stress-test/) and opt-in hardware ray tracing. Space3d also targets iOS through `space3d build -t ios`. We have not benchmarked the two engines against each other.

## Tools beyond the renderer

Fyrox's editor is its strength: a world viewer, an inspector, an animation editor, an animation state machine editor, a curve editor, a UI editor for its own `fyrox-ui` toolkit, terrain tools and a project manager. Space3d's editor is smaller, a hierarchy, inspector, gizmos and texture and model editors, but it is in the engine and runs in a [browser tab](/blog/the-space3d-editor-in-your-browser/).

Where Space3d goes further is everything around the game: HTTP and WebSocket clients and servers, a [dedicated authoritative game server](/blog/dedicated-game-server-rust-authoritative-arena/), [SQLite save slots](/blog/save-game-system-rust-slots-autosave/), a storybook, and a `space3d` CLI that builds every platform, generates GitHub Actions workflows and publishes GitHub releases.

## Testing and how each project is built

Space3d's golden screenshot tests, input simulation and determinism assertions are part of the engine, described in the [testing guide](/docs/testing/). Fyrox uses ordinary Rust tests.

The two projects also take opposite positions on AI. Fyrox's README states that the engine "was written by humans for humans" and that no AI or LLM was or will be used in its development. Space3d is developed with Claude Code and publishes an [agent guide](/agents/) so that coding agents can build games with it. Which matters to you is a personal choice; we mention it because it is part of each project's identity.

## Which should you choose?

Choose **Fyrox** if you want a stable 1.0 Rust engine with an editor-centred workflow, a scene graph, a large set of visual editors, and a project that commits to human-only development.

Choose **Space3d** if you want an ECS with a deterministic fixed tick, built-in screenshot testing, wgpu on every platform including iOS, networking and server code in the box, and a workflow designed for coding agents.

## Questions developers ask

### Does Fyrox support WebGPU?

Fyrox 1.x uses OpenGL and WebGL2. A wgpu backend is in development for Fyrox 2.0, according to its changelog.

### Do both engines support 2D?

Fyrox has dedicated 2D scenes. Space3d is a 3D engine; 2D is done with orthographic cameras and sprites or UI.

### Can I script either engine in another language?

Both are scripted in Rust. Space3d also has a WGSL hook for custom shaders and [render nodes](/blog/custom-render-nodes-rust-wgpu-depth-tint/).

## Videos and links

<video controls preload="none" poster="/img/blog/2026-12-05-graphics-showcase.webp" width="1920" height="1080"><source src="https://spacecorps.tech/blog/media/space3d-engine.mp4" type="video/mp4">The Space3d engine reel.</video>

- The Space3d engine reel above; try the engine live on the [examples page](/examples.html).
- [Fyrox examples in your browser](https://fyrox.rs/examples.html) and their [source code](https://github.com/FyroxEngine/Fyrox-demo-projects).
- [Fyrox 1.0 announcement](https://fyrox.rs/blog/post/fyrox-game-engine-1-0-0/) and the [Fyrox book](https://fyrox-book.github.io/).
- Coverage: [After 7 years of development, Fyrox 1.0 is here](https://gamefromscratch.com/after-7-years-of-development-fyrox-1-0-is-here/) on GameFromScratch.
- All comparisons: [Space3d vs every major game engine](/blog/space3d-vs-game-engines-comparison-2026/).
