---
title: About Space3d
description: Space3d is an open-source cross-platform 3D game engine in Rust, made by SpaceCorps and designed to be driven by AI coding agents such as Claude Code.
path: about
---
# About Space3d

Space3d is an open-source, cross-platform 3D game engine written in Rust. One codebase builds for desktop, the web (WebGPU with a WebGL2 fallback), Android and iOS. It is made by [SpaceCorps](https://spacecorps.tech) and released under the Apache-2.0 licence.

## What it is for

Space3d is built so that an AI coding agent can check its own work. Simulation runs on a deterministic fixed tick, tests drive time with `step_ticks(n)` and simulate input, and screenshots are compared against golden images, all as ordinary `cargo test` runs. The renderer can draw headless, so an agent can build, test and look at a game without opening a window on your desktop. That loop is what makes it a good target for [Claude Code](/claude-code.html), and it is also what makes it pleasant for people.

## What is in the repository

The engine is a workspace of small crates: the core (an ECS with a fixed tick), a [wgpu](https://wgpu.rs) renderer, assets, audio, physics, scenes, UI and an editor, networking with a dedicated authoritative game server, a database layer, and the `space3d` [command-line tool](/cli/) that scaffolds, builds, tests and serves a game. The [documentation](/docs/) covers each part, and the [examples](/examples.html) run in your browser.

## Status

Space3d is at version 0.1. There are no prebuilt binaries or package-manager packages yet: you build the `space3d` tool from source with Rust 1.98 or newer, which takes a few minutes. The project is developed in the open on GitHub, where releases, issues and the full history live.

## Where to go next

- Source code, issues and releases: [github.com/SpaceCorps/Space3d](https://github.com/SpaceCorps/Space3d)
- The company behind it: [spacecorps.tech](https://spacecorps.tech)
- Questions, bugs and press enquiries: see [Contact](/contact/)
- How the site treats your data: [Privacy](/privacy/)
