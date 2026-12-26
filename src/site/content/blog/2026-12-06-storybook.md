---
title: Storybook for a Rust Game Engine: Stories, Knobs, Gallery, Tests
description: Space3d's storybook renders isolated stories (a prop, a material, a particle, a UI panel) in a viewer, a PNG gallery and golden tests: 91 stories in one headless run.
date: 2026-12-06
slug: storybook-stories-rust-game-engine
tags: [daily, tooling, testing, examples]
image: /img/blog/2026-12-06-storybook.webp
image_width: 1440
image_height: 540
alt: A contact sheet of six Space3d storybook stories: HDR tonemapping spheres, node phase bands, a multi-camera ship view, a material grid of gold spheres, tonemapper swatches and particle bloom lights
---

Web developers have had Storybook for years: render one component in isolation, tweak its inputs, and check it without clicking through the whole app. Space3d has the same idea for a game: a story is an isolated, parameterised setup (a prop, a material, a camera rig, a level chunk, a UI panel) that you can look at without playing the game to get there. The sheet above is six of the engine's own stories, produced by one headless command.

This post covers how to write a story, the three ways to use it (viewer, gallery, tests), what the engine's own book holds, and what the gallery run printed on my machine. The facts come from the [storybook guide](/docs/storybook/) and the `space3d-stories` crate.

## What is a story in Space3d?

A story is a function that adds content to an app, plus metadata. The guide's example, a physics-stacked tower of crates with two knobs:

```rust
use space3d::prelude::*;

pub fn storybook() -> Storybook {
    let mut book = Storybook::new();
    book.add(
        Story::new("Props/Crate stack", |app, knobs| {
            let height = knobs.i64("height");
            let tint = knobs.color("tint");
            app.add_plugin(PhysicsPlugin::default());
            app.add_system(Stage::Startup, move |ctx| { /* spawn crates, light, camera */ });
        })
        .description("A physics-stacked tower of crates")
        .knob_i64("height", 4, 1..=8)
        .knob_color("tint", [0.8, 0.55, 0.3, 1.0])
        .ticks(30)            // simulate 30 fixed ticks before capturing
        .size(256, 256),      // capture size
    );
    book
}
```

The id `"Group/Sub/Name"` organises the viewer and the gallery. A story's setup only adds content (entities, resources, game plugins); the host adds the window, render and input plugins, so the same story runs in the viewer, headless and in tests. Knobs are `knob_bool`, `knob_f32`, `knob_i64`, `knob_color` (linear RGBA), `knob_text` and `knob_choice`, read back with `knobs.f32("name")` and friends, with defaults filled in for missing values. Tags such as `.tag("slow")` are free-form; the `no-screenshot` tag excludes a story from galleries and golden tests, and `.tolerance(0.02)` loosens the comparison for one story. The engine's own UI stories use exactly this shape, for example the profiler story in [`ui.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-stories/src/engine/ui.rs): `.knob_choice("style", &STYLES, 0).size(480, 330).ticks(3).tag("ui")`.

## How do I look at a story without playing the game?

Three ways, all from the same definitions. `space3d stories` opens the viewer, which comes from `space3d-editor`: a story tree with search, a live viewport, knob widgets, tick controls and screenshot capture. `space3d stories --headless --out target/stories` renders every story to PNG plus an `index.html` and a `manifest.json` that lists knobs, backend, draw calls and timings. And every story is a golden screenshot test. Projects created by `space3d new` have `src/bin/stories.rs`, and the CLI commands are:

| command | does |
|---|---|
| `space3d stories` | opens the viewer |
| `space3d stories --filter crate` | opens the viewer on the first story whose id or tags contain "crate" |
| `space3d stories --list` | prints ids and descriptions |
| `space3d stories --headless --out shots` | renders the gallery into `shots/` (exit code 1 if a story failed) |

The editor itself is the subject of [the Space3d editor in your browser](/blog/the-space3d-editor-in-your-browser/), and the [getting started guide](/docs/getting-started/) shows how a project is created.

## What does the engine's own storybook contain?

`space3d::stories::engine_storybook()` covers lighting, materials, instancing, textures, cameras, hierarchies and physics, plus the graphics areas `Engine/Frame/*`, `Engine/Materials/*`, `Engine/Environment/*`, `Engine/Lights/*`, `Engine/Post/*`, `Engine/Particles/*` and `Engine/Showcase/*`, and the UI stories `Engine/UI/Theme/*` and `Engine/UI/Tools/*`. Add it to your own book with `book.extend(engine_storybook())` to browse both. The UI stories need egui, so they sit behind the crate's `ui` feature, which is not a default; the [UI post](/blog/egui-ui-rust-game-engine-compact-theme-dev-tools/) covers them.

I ran the gallery example with the `ui` feature on an Apple M6 (Metal) and the manifest listed 91 stories, all with status `rendered`: 44 in `Particles`, 10 in `Post`, 9 in `Frame`, 7 in `Materials`, 6 in `UI`, 4 in `Showcase`, 3 in `Environment`, 2 in `Lights`, and one each in `Basics`, `Instancing`, `Textures`, `Camera`, `Transforms` and `Physics`. The count will change as stories are added; the point is that one command exercises them all.

![Six more stories in one sheet: the SpaceCorps Look and Battle showcases, an explosion, engine exhaust, bloom and a laser beam](/img/blog/2026-12-06-storybook-2.webp)

The second sheet mixes the two showcase stories (`Engine/Showcase/SpaceCorps Look` and `Engine/Showcase/Battle`) with a few particle stories and `Engine/Post/Bloom`. The showcases put every graphics feature together, and the same scenes are shared with [the graphics showcase example](/blog/graphics-showcase-300-ships-100k-particles-rust/) and the graphics benchmarks.

## How do I render the gallery myself?

```text
cargo run -p space3d-stories --example gallery -- out_dir [filter]
```

From the example's header: it writes `<out_dir>/index.html`, `<out_dir>/manifest.json` and `<out_dir>/images/**.png`, with `target/storybook` as the default directory, and exits with status 1 if any story failed. The headless gallery uses `space3d::stories::screenshot_all(&book, out_dir, filter)`; each story runs in a fresh `TestApp` with the story's size and tick count, inside `catch_unwind`, so one broken story does not stop the rest. Without a GPU, stories are reported as skipped. Story images are small by design (many of the engine's are 320 by 180), and the sheets here are composed from them.

![Three rows of spheres from the PBR Maps story: plain factor spheres, red spheres and spheres with normal, ORM and emissive maps, captured at the story's own size](/img/blog/2026-12-06-storybook-3.webp)

The picture above is one story at its own capture size, `Engine/Materials/PBR Maps`, where the maps (ORM, normal and emissive) multiply each row's factors. The deeper treatment of those material slots is in the [PBR post](/blog/pbr-materials-shadows-rust-game-engine/).

## How do stories become tests?

With one line in `tests/screenshots.rs`:

```rust
space3d::stories::storybook_tests!(my_game::stories::storybook);
```

That generates one `#[test]` that renders every story except `no-screenshot` ones and compares it against `tests/__screenshots__/<Group>/<Name>.png` using the usual golden workflow: the first run writes the files, `space3d test --update-snapshots` re-blesses them, and a failure produces diffs and an HTML report. For more control the crate offers `check_storybook` and `assert_storybook_in` with `StorybookTestOptions`. The workflow, and why determinism makes it trustworthy, is in [deterministic simulation and golden screenshot tests](/blog/deterministic-simulation-and-golden-screenshot-tests/), and the [testing guide](/docs/testing/) documents the harness.

## Why stories instead of a test scene?

Because a story is cheap to make and cheap to look at: a knob changes one input, so a reviewer can see what `roughness` or `tint` does without a debugger, and a regression shows up as a diff of one named picture. Teams know the pattern from [Storybook](https://storybook.js.org) on the web. The engine uses it for its own graphics work, so each rendering feature has a story that shows it alone, such as `Engine/Frame/Node Phases` for the [render node post](/blog/custom-render-nodes-rust-wgpu-depth-tint/).

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine in motion, and the [SpaceCorps blog](https://play.spacecorps.tech/blog/) follows the game built on it. The tools run on [wgpu](https://wgpu.rs) for rendering.

## Questions developers ask

### Do stories need a window?

No. The story's setup only adds content; the host supplies the window, render and input plugins. Headless galleries and golden tests use the same story with a `TestApp`.

### What if I have no GPU in CI?

Stories are reported as skipped instead of failing. The gallery exits with code 1 only when a story failed.

### How do I keep one noisy story from failing the suite?

Loosen it with `.tolerance(0.02)`, or tag it `no-screenshot` if it only makes sense interactively.

## Try it

Space3d is open source. Read [`gallery.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-stories/examples/gallery.rs), the [storybook guide](/docs/storybook/) and the [UI guide](/docs/ui/), and open an issue on [GitHub](https://github.com/SpaceCorps/Space3d) if a story renders black on your adapter.
