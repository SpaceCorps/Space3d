---
title: The Space3d editor in your browser: a Rust game engine editor on WebGPU
description: The full Space3d editor, with hierarchy, inspector, gizmos, undo and redo, and texture and model editors, now runs in a browser tab at space3d.dev/play/editor.
date: 2026-11-20
slug: the-space3d-editor-in-your-browser
tags: [editor, webgpu, examples, release-notes]
---
The Space3d editor is part of the engine, and because the engine builds to WebAssembly, the editor does too. [Pull request #56](https://github.com/SpaceCorps/Space3d/pull/56) added `src/examples/web_editor`, built into [/play/editor/](/play/editor/), so you can open the editor in a tab with nothing installed.

## What you get

The page describes it as the full Space3d editor: a hierarchy, an inspector, gizmos, undo and redo, and texture and model editors. In the pull request we verified in a browser that the editor loads, selects entities, shows the inspector and the gizmo, and logs no console errors. Controls are: click to pick, drag the gizmo, and press Space to play or pause.

The editor is the same code that opens on the desktop with `space3d editor`; see the [CLI reference](/cli/) for the command. The web example only wraps it for the browser.

## How it is built

Like every example, the editor page is generated from an entry in the site's example list, and the WebAssembly is built from the repository's `src/examples/web_editor` crate. The page uses WebGPU where available and falls back to WebGL2. See [our post on playable examples](/blog/examples-run-in-your-browser/) for how that works.

## Try it

1. Open [/play/editor/](/play/editor/).
2. Click an entity to select it and drag a gizmo handle.
3. Press Space to play and pause the scene.

The editor card is featured on the [examples page](/examples.html), and the home page has a "Try the editor" button. The [documentation](/docs/) covers the rest of the engine.
