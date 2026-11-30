# The Space3d editor in your browser: a Rust game engine editor on WebGPU

*November 20, 2026 · tags: editor, webgpu, examples, release-notes · https://space3d.dev/blog/the-space3d-editor-in-your-browser/*

The Space3d editor is part of the engine, and because the engine builds to WebAssembly, the editor does too. [Pull request #56](https://github.com/SpaceCorps/Space3d/pull/56) added `examples/web_editor`, built into [/play/editor/](https://space3d.dev/play/editor/), so you can open the editor in a tab with nothing installed.

## What you get

The page describes it as the full Space3d editor: a hierarchy, an inspector, gizmos, undo and redo, and texture and model editors. In the pull request we verified in a browser that the editor loads, selects entities, shows the inspector and the gizmo, and logs no console errors. Controls are: click to pick, drag the gizmo, and press Space to play or pause.

The editor is the same code that opens on the desktop with `space3d editor`; see the [CLI reference](https://space3d.dev/cli/) for the command. The web example only wraps it for the browser.

## How it is built

Like every example, the editor page is generated from an entry in the site's example list, and the WebAssembly is built from the repository's `examples/web_editor` crate. The page uses WebGPU where available and falls back to WebGL2. See [our post on playable examples](https://space3d.dev/blog/examples-run-in-your-browser/) for how that works.

## Try it

1. Open [/play/editor/](https://space3d.dev/play/editor/).
2. Click an entity to select it and drag a gizmo handle.
3. Press Space to play and pause the scene.

The editor card is featured on the [examples page](https://space3d.dev/examples.html), and the home page has a "Try the editor" button. The [documentation](https://space3d.dev/docs/) covers the rest of the engine.

## Related posts

- [city_demo: fog, SSAO and screen-space reflections in a Rust wgpu renderer](https://space3d.dev/blog/city-demo-fog-ssao-ssr/)
- [Every Space3d example now runs in your browser (WebGPU with a WebGL2 fallback)](https://space3d.dev/blog/examples-run-in-your-browser/)
- [shield_demo: 3D hull shields in a Rust game engine, deterministic and tested](https://space3d.dev/blog/shield-demo-3d-shields-rust/)
