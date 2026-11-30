# Every Space3d example now runs in your browser (WebGPU with a WebGL2 fallback)

*November 20, 2026 · tags: examples, webgpu, web, release-notes · https://space3d.dev/blog/examples-run-in-your-browser/*

Space3d is a Rust game engine that targets desktop, the web, Android and iOS from one codebase. Until this week the web target was something you had to build yourself. Now every example in the repository is playable straight from [the examples page](https://space3d.dev/examples.html), with nothing to install.

## What shipped

[Pull request #53](https://github.com/SpaceCorps/Space3d/pull/53) made every example playable in the browser at `/play/<id>/`. Each example is compiled to WebAssembly, and its page loads the engine and attaches it to the page. The engine uses WebGPU where the browser has it and falls back to WebGL2 where it does not. You can force the fallback to compare the two paths by adding `?webgl2` to the address of a play page.

Each play page lists the example's controls in a small status line at the bottom. Open [Hello cube](https://space3d.dev/play/hello_cube/) for the smallest complete game, or the [PBR showcase](https://space3d.dev/play/pbr_showcase/) for materials, shadows and blend modes.

## The fullscreen fix

[Pull request #56](https://github.com/SpaceCorps/Space3d/pull/56) fixed a bug we found while testing: the engine ignored the page's `#space3d` canvas and appended its own 1280×720 canvas below the fold, so the top half of the page was black. Any canvas the engine renders to now fills the whole viewport (100vw by 100dvh), and overlays sit above it. We checked it on a desktop browser and at a 375 px phone width, and on a display with a device pixel ratio of 1.5, where a 1024×768 viewport gets a 1536×1152 render buffer.

[Pull request #59](https://github.com/SpaceCorps/Space3d/pull/59) then moved the site's own buttons into the bottom corners, because the engine's debug and editor UI lives in the top left.

## Why this matters for a game engine

A web build you can link to is the fastest way to show what an engine does. It is also useful to AI agents: the [Space3d CLI](https://space3d.dev/cli/) can build the web version and serve it with `space3d serve`, so an agent can hand a person a URL instead of a screenshot.

## Where to go next

- Play the [web editor](https://space3d.dev/play/editor/) and read [our post on it](https://space3d.dev/blog/the-space3d-editor-in-your-browser/).
- Read how the platforms differ in the [platforms guide](https://space3d.dev/docs/platforms/).
- Browse all [examples](https://space3d.dev/examples.html) or their [source on GitHub](https://github.com/SpaceCorps/Space3d/tree/main/examples).
- Check the WebGPU API itself in the [W3C WebGPU specification](https://www.w3.org/TR/webgpu/).

## Related posts

- [city_demo: fog, SSAO and screen-space reflections in a Rust wgpu renderer](https://space3d.dev/blog/city-demo-fog-ssao-ssr/)
- [The Space3d editor in your browser: a Rust game engine editor on WebGPU](https://space3d.dev/blog/the-space3d-editor-in-your-browser/)
- [shield_demo: 3D hull shields in a Rust game engine, deterministic and tested](https://space3d.dev/blog/shield-demo-3d-shields-rust/)
