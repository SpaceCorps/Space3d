---
title: Space3d vs three.js: A Rust/WASM Engine or a JavaScript 3D Library?
description: three.js r187 and Space3d compared for 3D on the web: library vs engine, JavaScript vs Rust and WebAssembly, WebGPU, physics, networking, testing and native builds.
date: 2026-12-06
slug: space3d-vs-threejs-webgpu-comparison
tags: [comparison, threejs, webgpu, engines]
image: /img/blog/2026-12-06-vs-threejs.webp
image_width: 1920
image_height: 540
alt: Left, Space3d's pbr_showcase with three test ships over a rocky field; right, the same test ship loaded into three.js r187 with a room environment and a shadow-casting sun
---

[three.js](https://threejs.org) is the most widely used way to put 3D on a web page, and if you are building anything 3D for the browser you will meet it. Space3d is a Rust game engine that also runs in the browser, compiled to WebAssembly. They overlap on the web, but they are different kinds of software: three.js is a rendering library you build an application around, and Space3d is a full game engine that happens to target the web as one of six platforms. This article compares three.js r187 with Space3d's `main` branch as of December 2026.

The picture above shows Space3d's `pbr_showcase` on the left. On the right is the same test ship, `ship.glb` from the Space3d repository, loaded into three.js r187 by a short script with `GLTFLoader`, a `RoomEnvironment` and one shadow-casting sun. We rendered it in headless Chrome on a software WebGL renderer; it shows how a minimal three.js scene looks, not the best three.js can do.

## Space3d vs three.js at a glance

| | Space3d | three.js |
|---|---|---|
| What it is | Game engine | 3D rendering library |
| Latest version | `0.1.0` on `main` | [0.187.0](https://www.npmjs.com/package/three) (r187, October 2026) |
| License | Apache-2.0 | MIT |
| Language | Rust, compiled to WebAssembly for the web | JavaScript, with TypeScript types |
| Renderers | wgpu: WebGPU and WebGL2 in the browser; Vulkan, Metal, DX12 natively | `WebGLRenderer` and `WebGPURenderer` |
| Platforms | Web, Windows, macOS, Linux, Android, iOS | Wherever a browser or WebView runs |
| Game systems | ECS, fixed tick, physics, audio, UI, networking, saves, editor | Scene graph, loaders, animation; physics and UI from other libraries |
| Testing | Built-in headless tests and golden screenshots | Your choice of web testing tools |

## Library or engine?

three.js gives you a scene graph, cameras, lights, materials, loaders for glTF and many other formats, animation, post-processing and two renderers. Everything else, the game loop, input mapping, physics, audio, UI, networking and saving, you choose from the JavaScript ecosystem or write yourself. That flexibility is why three.js powers product configurators, data visualisations, portfolios and games alike. Its README example spins a cube in about 30 lines:

```javascript
import * as THREE from 'three';

const camera = new THREE.PerspectiveCamera( 70, width / height, 0.01, 10 );
const scene = new THREE.Scene();
const mesh = new THREE.Mesh( new THREE.BoxGeometry( 0.2, 0.2, 0.2 ), new THREE.MeshNormalMaterial() );
scene.add( mesh );
const renderer = new THREE.WebGLRenderer( { antialias: true } );
renderer.setAnimationLoop( ( time ) => { mesh.rotation.y = time / 1000; renderer.render( scene, camera ); } );
```

Space3d makes those choices for you: an ECS with systems on a fixed 60 Hz tick, rapier physics, kira audio, egui UI, HTTP and WebSocket clients, localStorage saves on the web, and an editor. The same Rust code builds a desktop app, an Android or iOS app, or a web page.

```rust
use space3d::prelude::*;

fn build(app: &mut App) {
    app.add_plugin(DefaultPlugins::new().title("Hello cube"));
    app.add_system(Stage::FixedUpdate, |ctx| { /* deterministic simulation */ });
}

space3d::main!(build); // fn main on desktop, #[wasm_bindgen(start)] on the web
```

## WebGPU in both

three.js ships a `WebGPURenderer` next to its `WebGLRenderer`, with TSL, the three.js shading language that compiles to WGSL or GLSL, and it falls back to WebGL 2 where WebGPU is missing. Space3d uses wgpu, which maps to WebGPU in the browser, and every feature has a WebGL2 path: CPU particles, CPU culling and an LDR fallback. Its renderer is GPU-driven: on WebGPU it culls on the GPU and draws with indirect draws, and it uploads only the byte ranges that changed. The [web demo post](/blog/rust-game-in-the-browser-wasm-webgpu-webgl2/) explains how Space3d picks a backend in the browser.

## Download size and startup

This is three.js's advantage. The test page behind the picture above, three.js plus `GLTFLoader` and `RoomEnvironment` bundled and minified with esbuild, is 157 KB gzipped, and it starts almost immediately. A Space3d page loads a WebAssembly binary that contains the whole engine: several megabytes, and the city demo is 14.4 MB after `wasm-opt`, according to the comment in the site's build script. For a landing page with a spinning product, three.js is the better fit. For a full game, the physics, UI and networking code has to come from somewhere either way.

## Testing, determinism and the rest of the game

Space3d's distinctive feature is its test harness: a headless `TestApp`, tick-accurate input simulation and golden screenshots with diffs, run by `space3d test`. Because the simulation runs on a fixed tick, a recorded input script gives the same frames every time. In a three.js project you would build this from tools like Playwright and pixel-diff libraries. See the [testing guide](/docs/testing/).

Space3d also includes a [dedicated authoritative game server](/blog/dedicated-game-server-rust-authoritative-arena/) and networking crates shared between client and server, which three.js leaves entirely to you.

## Which should you choose?

Choose **three.js** for 3D on web pages, product viewers, visualisations, creative coding, small bundles, a JavaScript or TypeScript team, and the largest collection of web 3D examples and answers anywhere.

Choose **Space3d** for a game that should run in the browser and also natively on desktop and mobile from one Rust codebase, with physics, networking, saves, an editor and automated screenshot tests already in the engine.

## Questions developers ask

### Can I use three.js with Rust?

You can call JavaScript from Rust compiled to WebAssembly, but you would be gluing two worlds together. Space3d is written in Rust throughout.

### Is three.js a game engine?

It describes itself as a JavaScript 3D library. Games are built on it by adding other libraries for physics, input and UI.

### Does Space3d load the same glTF files?

Yes. Space3d loads glTF and GLB with every material slot, as the test ship in the picture above shows. The [PBR post](/blog/pbr-materials-shadows-rust-game-engine/) covers how.

## Videos and links

<video controls preload="none" poster="/img/blog/2026-12-05-graphics-showcase.webp" width="1920" height="1080"><source src="https://spacecorps.tech/blog/media/space3d-engine.mp4" type="video/mp4">The Space3d engine reel.</video>

- The Space3d engine reel above; Space3d examples [run in your browser](/examples.html).
- [three.js examples](https://threejs.org/examples/), the best way to see what it can do, and its [manual](https://threejs.org/manual/).
- [three.js source and release notes](https://github.com/mrdoob/three.js/releases).
- Compare with the other web engine: [Space3d vs Babylon.js](/blog/space3d-vs-babylonjs-webgpu-comparison/).
- All comparisons: [Space3d vs every major game engine](/blog/space3d-vs-game-engines-comparison-2026/).
