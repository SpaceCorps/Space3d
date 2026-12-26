---
title: Space3d vs Stride: Open Source 3D Engines in Rust and C#
description: Stride 4.4 and Space3d compared: a C# .NET engine with Game Studio vs a code-first Rust engine. Rendering backends, platforms, the web, editor, testing and licensing.
date: 2026-12-06
slug: space3d-vs-stride-game-engine-comparison
tags: [comparison, stride, engines]
image: /img/blog/2026-12-04-pbr-showcase.webp
image_width: 1920
image_height: 1080
alt: Three riveted grey test ships with orange stripes and glowing cyan panels over a rocky field in the Space3d pbr_showcase example, with long sun shadows, a blue shield bubble and three glowing beacons
---

[Stride](https://www.stride3d.net) is a free, open source 3D engine written in C# on .NET, with a full editor called Game Studio. It began life as Xenko at Silicon Studio and is now a community project supported by the .NET Foundation. Space3d is an open source 3D engine written in Rust. Both are permissively licensed, code-friendly 3D engines without the business model of the big commercial engines, which makes them a natural pair for developers who want to own their engine. This article compares Stride 4.4 with Space3d's `main` branch as of December 2026.

The picture above is Space3d's `pbr_showcase`: a glTF ship with PBR maps, image-based lighting and a shadow-casting sun.

## Space3d vs Stride at a glance

| | Space3d | Stride |
|---|---|---|
| Latest version | `0.1.0` on `main` | 4.4.3 (November 2026) |
| License | Apache-2.0 | MIT |
| Language | Rust | C# on .NET |
| Graphics | wgpu: Vulkan, Metal, DX12, WebGPU, WebGL2 | Direct3D 12, Direct3D 11 and Vulkan 1.3 |
| Editor | Inspector, gizmos, texture and model editors; also in the browser | Game Studio (Windows; Linux through Proton or Wine) |
| Physics | rapier | Bullet, with Bepu Physics integrated since 4.3 |
| Platforms | Windows, macOS, Linux, web, Android, iOS | Windows, Linux, macOS, Android, iOS; no web |
| Testing | Built-in headless tests and golden screenshots | .NET test frameworks |

Stride's details come from the [Stride 4.4 release notes](https://doc.stride3d.net/latest/en/releasenotes/) and the [Stride 4.3 announcement](https://stride3d.net/blog/announcing-stride-4-3-in-dotnet-10/).

## What changed in Stride recently?

Stride 4.3, released in November 2025, moved to .NET 10 and C# 14, integrated Bepu Physics next to Bullet, added Vulkan compute shaders and custom assets, and let Game Studio open projects in Rider and VS Code. Stride 4.4 is a larger step: a new `stride` command-line tool for installing the engine and creating projects, a rewritten shader compiler built on a SPIR-V pipeline, NativeAOT and trimming support, an asset build cache, a launcher rewritten with Avalonia, and an overhaul of the Vulkan (now 1.3) and Direct3D 12 backends. OpenGL was removed and 32-bit support dropped. Stride also removed telemetry from Game Studio, and its new crash reporter sends nothing without consent.

## C# or Rust?

Stride games are C# scripts attached to entities in scenes edited in Game Studio, so the workflow resembles Unity's with a fully open engine underneath. C# on .NET 10 is productive, has excellent IDEs and a huge ecosystem of libraries.

Space3d is Rust, with an ECS and systems on a fixed 60 Hz tick:

```rust
use space3d::prelude::*;

fn build(app: &mut App) {
    app.add_plugin(DefaultPlugins::new().title("Hello cube"));
    app.add_system(Stage::FixedUpdate, |ctx| { /* deterministic simulation */ });
}

space3d::main!(build);
```

The choice usually follows your team's language. If you already write C#, Stride is the obvious open source alternative to Unity. If you want Rust, Space3d is built for it.

## The web and platforms

Stride has no browser target. Space3d builds every example for the web with WebGPU and a WebGL2 fallback, and they [run on this site](/blog/examples-run-in-your-browser/). Both target desktop and mobile; Stride's 4.4 notes show an iOS sample running on an iPhone and describe Linux and macOS builds working much as on Windows, while Game Studio itself is Windows-first. Space3d's tools are a CLI and an editor that run on every desktop and in the browser.

## Rendering

Stride has a mature renderer with physically based materials, a configurable graphics compositor, post effects, VR through OpenXR, and HDR rendering on Direct3D. Space3d has GPU-driven instancing and culling ([one million cubes in one draw](/blog/instancing-million-cubes-rust-wgpu/)), HDR with AgX and ACES, bloom, [post-processing](/blog/post-processing-bloom-agx-film-grain-rust/), GPU particles and optional hardware ray tracing on wgpu. We have not benchmarked the two engines.

## Testing and automation

Space3d ships a test harness in the engine: headless `TestApp`, input simulation and golden screenshot tests, run with `space3d test` ([testing guide](/docs/testing/)). The fixed simulation tick makes them reproducible, which also lets an AI coding agent build and check a game without opening a window ([Claude Code setup](/blog/claude-code-setup-from-zero/)). In Stride you would write tests with .NET test frameworks and build screenshot comparison yourself.

## Which should you choose?

Choose **Stride** if your team writes C#, wants a full visual editor and an open source Unity-like workflow, needs VR through OpenXR, and does not need the web.

Choose **Space3d** if you want Rust, the web as a first-class target, determinism and screenshot tests in the engine, built-in networking with a dedicated server, and an engine designed for coding agents.

## Questions developers ask

### Is Stride free for commercial games?

Yes. Stride is MIT-licensed, and Space3d is Apache-2.0; neither charges fees or royalties.

### Does Stride run on macOS and Linux?

Its 4.4 release notes describe builds on Linux and macOS working much as on Windows. Game Studio runs natively on Windows and through Proton or Wine on Linux.

### Can Stride games run in a browser?

No. Stride has no web target. Space3d builds for the web with WebGPU and WebGL2.

## Videos and links

<video controls preload="none" poster="/img/blog/2026-12-05-graphics-showcase.webp" width="1920" height="1080"><source src="https://spacecorps.tech/blog/media/space3d-engine.mp4" type="video/mp4">The Space3d engine reel.</video>

- The Space3d engine reel above, and the [PBR materials post](/blog/pbr-materials-shadows-rust-game-engine/).
- [Stride's YouTube channel](https://www.youtube.com/@Stride3D), linked from its 4.3 announcement.
- [Stride 4.4 release notes](https://doc.stride3d.net/latest/en/releasenotes/) and [Stride on GitHub](https://github.com/stride3d/stride).
- All comparisons: [Space3d vs every major game engine](/blog/space3d-vs-game-engines-comparison-2026/).
