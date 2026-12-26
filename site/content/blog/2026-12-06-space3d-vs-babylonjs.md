---
title: Space3d vs Babylon.js: Two WebGPU Engines, Rust vs TypeScript
description: Babylon.js 9 and Space3d compared: a TypeScript web engine with a Playground and Inspector vs a Rust engine compiled to WASM, plus WebGPU, physics, tools and testing.
date: 2026-12-06
slug: space3d-vs-babylonjs-webgpu-comparison
tags: [comparison, babylonjs, webgpu, engines]
image: /img/blog/2026-12-06-vs-babylonjs.webp
image_width: 1920
image_height: 540
alt: Left, Space3d's pbr_showcase with three test ships over a rocky field; right, the same test ship loaded into Babylon.js 9.38 with a hemispheric light and a shadow-casting sun
---

[Babylon.js](https://www.babylonjs.com) is a complete 3D engine for the web, developed in the open by a team at Microsoft and written in TypeScript. Space3d is a Rust game engine that runs on the web through WebAssembly and also natively on desktop and mobile. Both use WebGPU with a WebGL2 fallback and both are real engines rather than rendering libraries, so the comparison is closer than with three.js. This article compares Babylon.js 9.38 with Space3d's `main` branch as of December 2026.

The picture above shows Space3d's `pbr_showcase` on the left. On the right is the same `ship.glb` from the Space3d repository, loaded into Babylon.js 9.38.1 with the glTF loader, a hemispheric light and a sun with a PCF shadow generator. We rendered it in headless Chrome on a software WebGL2 renderer, with no environment map; it is a minimal scene, not the best Babylon.js can do.

## Space3d vs Babylon.js at a glance

| | Space3d | Babylon.js |
|---|---|---|
| Latest version | `0.1.0` on `main` | [9.38.1](https://www.npmjs.com/package/@babylonjs/core) (December 2026); 9.0 shipped in March 2026 |
| License | Apache-2.0 | Apache-2.0 |
| Language | Rust, compiled to WebAssembly for the web | TypeScript and JavaScript |
| Renderers | wgpu: WebGPU and WebGL2; Vulkan, Metal, DX12 natively | WebGPU and WebGL 2 engines; Babylon Native for apps |
| Tools | Editor and inspector, storybook, CLI | Playground, Inspector, Node Material Editor, Node Particle Editor, Sandbox |
| Physics | rapier on a fixed tick | Havok plugin, plus other physics engines |
| Networking and saves | HTTP, WebSocket, dedicated server, SQLite and localStorage | Left to the application |
| Testing | Headless tests, input simulation, golden screenshots | Babylon's own visual tests cover the engine; your game uses web test tools |

Babylon.js's version history comes from [npm](https://www.npmjs.com/package/@babylonjs/core) and its [changelog](https://github.com/BabylonJS/Babylon.js/blob/master/CHANGELOG.md); 9.0's features from the [announcement on the Windows Developer Blog](https://blogs.windows.com/windowsdeveloper/2026/03/26/announcing-babylon-js-9-0/).

## What Babylon.js 9 brings

Babylon.js 9.0 added clustered lighting, which groups lights into screen tiles and depth slices on both WebGPU and WebGL 2; textured area lights; volumetric light shafts; a Node Particle Editor; flow maps and attractors for particles; the first full release of its Frame Graph for controlling the render pipeline; animation retargeting; and broader Gaussian splat support. A later part of the series covered OpenPBR materials. Frequent minor releases followed, reaching 9.38 by December.

Its tools are a real strength. The [Playground](https://playground.babylonjs.com/) lets you write and share a scene in the browser, the Inspector lets you poke at any running scene, and the node editors build materials, particles and render graphs visually.

## TypeScript or Rust?

Babylon.js is TypeScript, so a web team can start without leaving its language, bundler and debugger. Its README creates a scene in a few lines:

```javascript
var engine = new BABYLON.Engine(canvas, true);
var scene = new BABYLON.Scene(engine);
var camera = new BABYLON.FreeCamera('camera1', new BABYLON.Vector3(0, 5, -10), scene);
var light = new BABYLON.HemisphericLight('light1', new BABYLON.Vector3(0, 1, 0), scene);
var sphere = BABYLON.MeshBuilder.CreateSphere('sphere1', { segments: 16, diameter: 2 }, scene);
engine.runRenderLoop(function () { scene.render(); });
```

Space3d is Rust: the same crate builds for the web, desktop, Android and iOS, with an ECS, a deterministic fixed tick and systems instead of a scene object tree.

```rust
use space3d::prelude::*;

fn build(app: &mut App) {
    app.add_plugin(DefaultPlugins::new().title("Hello cube"));
    app.add_system(Stage::FixedUpdate, |ctx| { /* deterministic simulation */ });
}

space3d::main!(build);
```

## Size, startup and native platforms

The Babylon.js test page behind the picture above, bundled and minified with esbuild from `@babylonjs/core` and the glTF loader, is 1.78 MB gzipped; importing from deep paths instead of the package root would shrink it. A Space3d web build is a WebAssembly binary of several megabytes. Both are fine for a game and heavy for a landing page.

Outside the browser, Babylon.js runs in WebViews, Electron and similar shells, and Babylon Native runs it in native apps. Space3d compiles to a native binary on Windows, macOS, Linux, Android and iOS, rendering through Vulkan, Metal or DirectX 12.

## Testing and game systems

Babylon.js leaves the game architecture to you: state, networking, saves and tests are application code. Space3d builds them in: a [dedicated authoritative game server](/blog/dedicated-game-server-rust-authoritative-arena/), [WebSocket networking](/blog/websocket-chat-rust-game-networking-non-blocking/), [save slots](/blog/save-game-system-rust-slots-autosave/), and a [test harness](/docs/testing/) with headless runs, input simulation and golden screenshots. The deterministic tick means a test that holds a key for 30 ticks always ends in the same place, which is also what lets an AI coding agent check its own work (see the [Claude Code setup](/blog/claude-code-setup-from-zero/)).

## Which should you choose?

Choose **Babylon.js** if your team works in TypeScript, the web is the main target, you want a visual Playground, Inspector and node editors, advanced web rendering features like clustered and area lights, Gaussian splats, or Microsoft-backed long-term maintenance.

Choose **Space3d** if you want one Rust codebase for the web and native desktop and mobile apps, deterministic simulation, built-in networking, server and saves, and automated screenshot tests, and you are comfortable with a young engine.

## Questions developers ask

### Are both open source under the same license?

Yes, both are Apache-2.0, so you can use, modify and ship them commercially.

### Which has better WebGPU support?

Both use WebGPU with a WebGL2 fallback. Babylon.js has had a WebGPU engine for years and has a larger renderer feature set. Space3d's wgpu renderer is GPU-driven, with GPU culling and indirect draws on WebGPU, described in the [performance notes](/docs/performance/).

### Can Babylon.js load the same models as Space3d?

Yes. Both load glTF 2.0; the picture above is the same GLB file in both engines.

## Videos and links

<video controls preload="none" poster="/img/blog/2026-12-05-graphics-showcase.webp" width="1920" height="1080"><source src="https://spacecorps.tech/blog/media/space3d-engine.mp4" type="video/mp4">The Space3d engine reel.</video>

- The Space3d engine reel above; Space3d examples [run in your browser](/examples.html).
- [Babylon.js 9.0 release video](https://www.youtube.com/watch?v=Th9mD_D5DrQ), embedded in Microsoft's 9.0 announcement.
- [Announcing Babylon.js 9.0](https://blogs.windows.com/windowsdeveloper/2026/03/26/announcing-babylon-js-9-0/) and [Part 3: OpenPBR and more](https://blogs.windows.com/windowsdeveloper/2026/04/02/part-3-babylon-js-9-0-openpbr-and-additional-engine-updates/).
- The [Babylon.js Playground](https://playground.babylonjs.com/) and [documentation](https://doc.babylonjs.com).
- Compare with the other web option: [Space3d vs three.js](/blog/space3d-vs-threejs-webgpu-comparison/).
- All comparisons: [Space3d vs every major game engine](/blog/space3d-vs-game-engines-comparison-2026/).
