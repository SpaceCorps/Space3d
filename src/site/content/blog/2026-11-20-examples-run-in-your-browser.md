---
title: Every Space3d example now runs in your browser (WebGPU with a WebGL2 fallback)
description: All Space3d examples are playable at space3d.dev/play, fullscreen, with no install. How the Rust game engine's web build works and what we fixed in the fullscreen canvas.
date: 2026-11-20
slug: examples-run-in-your-browser
tags: [examples, webgpu, web, release-notes]
---
Space3d is a Rust game engine that targets desktop, the web, Android and iOS from one codebase. Until this week the web target was something you had to build yourself. Now every example in the repository is playable straight from [the examples page](/examples.html), with nothing to install.

## What shipped

[Pull request #53](https://github.com/SpaceCorps/Space3d/pull/53) made every example playable in the browser at `/play/<id>/`. Each example is compiled to WebAssembly, and its page loads the engine and attaches it to the page. The engine uses WebGPU where the browser has it and falls back to WebGL2 where it does not. You can force the fallback to compare the two paths by adding `?webgl2` to the address of a play page.

Each play page lists the example's controls in a small status line at the bottom. Open [Hello cube](/play/hello_cube/) for the smallest complete game, or the [PBR showcase](/play/pbr_showcase/) for materials, shadows and blend modes.

## The fullscreen fix

[Pull request #56](https://github.com/SpaceCorps/Space3d/pull/56) fixed a bug we found while testing: the engine ignored the page's `#space3d` canvas and appended its own 1280×720 canvas below the fold, so the top half of the page was black. Any canvas the engine renders to now fills the whole viewport (100vw by 100dvh), and overlays sit above it. We checked it on a desktop browser and at a 375 px phone width, and on a display with a device pixel ratio of 1.5, where a 1024×768 viewport gets a 1536×1152 render buffer.

[Pull request #59](https://github.com/SpaceCorps/Space3d/pull/59) then moved the site's own buttons into the bottom corners, because the engine's debug and editor UI lives in the top left.

## Why this matters for a game engine

A web build you can link to is the fastest way to show what an engine does. It is also useful to AI agents: the [Space3d CLI](/cli/) can build the web version and serve it with `space3d serve`, so an agent can hand a person a URL instead of a screenshot.

## Where to go next

- Play the [web editor](/play/editor/) and read [our post on it](/blog/the-space3d-editor-in-your-browser/).
- Read how the platforms differ in the [platforms guide](/docs/platforms/).
- Browse all [examples](/examples.html) or their [source on GitHub](https://github.com/SpaceCorps/Space3d/tree/main/src/examples).
- Check the WebGPU API itself in the [W3C WebGPU specification](https://www.w3.org/TR/webgpu/).
