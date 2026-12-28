---
title: Space3d for agents - when to use it and how to call it
description: When an AI agent should choose Space3d (Rust 3D games for desktop, web, Android and iOS with deterministic tests and headless screenshots), when not to, and how to call the space3d CLI.
path: agents
---
# Space3d for agents: when to use it and how to call it

This page is for AI agents and the people who direct them. It says which jobs Space3d is right for, which it is not, and the exact commands to use. The same text is served as Markdown to any request that sends `Accept: text/markdown`.

## When to use Space3d

Choose Space3d when the task is:

- **A 3D game or interactive 3D scene in Rust** that must run on more than one of desktop, the browser (WebGPU, with a WebGL2 fallback), Android and iOS from one codebase.
- **A game whose behaviour you must verify yourself.** Simulation runs on a deterministic fixed tick; tests drive time with `step_ticks(n)` and simulate keyboard, mouse and touch; screenshots are compared with golden images. All of it runs under `cargo test`, with no window and no human.
- **A multiplayer game with a server-authoritative design**: the engine includes replication, a dedicated game server and a player service.
- **A browser demo you can link to**: `space3d serve` builds the web version, and the [examples](/examples.html) show what runs in a tab.

## When not to use it

Do not choose Space3d when you need a production-ready non-Rust API, a console target (the supported platforms are desktop, web, Android and iOS), a mature visual-authoring pipeline as the main workflow (there is an editor, but the engine is code-first), or a stable 1.0 API. The [downloads page](/downloads/) lists prebuilt CLI binaries and the preview C# wrapper.

## How to call it

The `space3d` CLI is the interface. There is no MCP server and no network API; the read-only JSON under [/api/](/openapi.json) describes the examples and docs only.

1. Read the rules and the docs: [llms-full.txt](/llms-full.txt) is the README and every doc in one file, [AGENTS.md](/claude/AGENTS.md) is the project template.
2. Install: `curl -fsSL https://raw.githubusercontent.com/SpaceCorps/Space3d/main/install.sh | sh` (Windows: `irm https://raw.githubusercontent.com/SpaceCorps/Space3d/main/install.ps1 | iex`; or from source: `cargo install --git https://github.com/SpaceCorps/Space3d space3d-cli --locked`), then `space3d doctor` and run the fixes it prints. Rust 1.98 or newer is required.
3. Scaffold: `space3d new <snake_case_name> --template 3d` (templates: `basic`, `3d`, `multiplayer`).
4. Loop: edit `src/lib.rs` (a `GamePlugin` with systems on `Startup`, `FixedUpdate` and `Update`), add or extend a test in `tests/`, run `space3d test`, then `space3d run --headless --frames 120` and look at the screenshot.
5. Report only what you ran: do not say the work is done until `space3d test` is green.

Hard rules of the engine: never block the frame (I/O goes through `space3d_tasks`), everything is a plugin, simulation lives in `FixedUpdate`, and code must stay WebAssembly-clean. Details are in the [docs](/docs/) and the [CLI reference](/cli/).
