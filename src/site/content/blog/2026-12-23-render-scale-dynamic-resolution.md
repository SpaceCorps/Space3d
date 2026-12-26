---
title: Render scale in Rust: dynamic resolution in Space3d
description: Render scale in Rust with Space3d: draw the 3D scene into a smaller texture, upscale it, and let dynamic resolution step it down when frames run long.
date: 2026-12-23
slug: render-scale-dynamic-resolution-in-space3d
tags: [daily, rendering, performance, resolution, examples]
image: /img/blog/2026-12-23-render-scale-dynamic-resolution.webp
image_width: 1920
image_height: 1080
alt: Sixteen coloured bars of increasing width above a lit white sphere on a dark background, rendered at half render scale with visibly stepped edges
---

Render scale in Rust games is the simplest way to trade sharpness for frame time: draw the 3D scene into a smaller texture, then stretch it to the window. The picture above is Space3d's `Engine/Frame/Render Scale` story captured at 1920 by 1080 with a scale of 0.5, so the scene was drawn at half the width and half the height and then upscaled. The slanted bars and the sphere are there on purpose, because thin geometry and curved outlines show the loss first.

This post covers the fixed setting, the automatic one, and what each leaves untouched. The rules come from the [frame guide](/docs/graphics/frame/) and the code from the [frame stories](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-stories/src/engine/frame.rs).

## How do I set the render scale?

Insert a `FrameSettings` resource. This is the story's setup line, with the scale coming from a storybook knob that ranges from 0.25 to 1 and starts at 0.5:

```rust
app.insert_resource(FrameSettings::default().with_render_scale(k.f32("scale")));
let bar = mesh(app, MeshData::cube(1.0));
let sphere = mesh(app, MeshData::sphere(0.7, 48, 24));
```

In your own game you pass a number, as in `FrameSettings::default().with_render_scale(0.75)`. A camera group can also carry its own value through `CameraFrame::default().with_render_scale(0.5)`. The guide clamps the range to 0.25 to 1, and the primary target's cameras render into the scaled scene texture.

The composite pass upscales that texture with [bilinear interpolation](https://en.wikipedia.org/wiki/Bilinear_interpolation). Without post-processing this is a plain copy, which the guide calls passthrough. Overlays such as an egui interface stay at full resolution, so text and buttons do not soften along with the world.

## What does a lower scale look like?

The strip below crops the same part of the frame at three scales and enlarges each crop without smoothing. Left is 1, middle is 0.5 and right is 0.25.

![Three enlarged crops of the slanted coloured bars at render scale 1, 0.5 and 0.25, with edges getting more stepped from left to right](/img/blog/2026-12-23-render-scale-dynamic-resolution-2.webp)

At full scale the bar edges are fine stair steps. At 0.5 the steps are roughly twice as large, which follows from each scene pixel covering two window pixels in each direction. At 0.25 the bars wobble and the upscale blurs their borders. Here is the whole frame at that lowest scale:

![The full story frame at render scale 0.25: the bars and the white sphere have blocky, soft outlines](/img/blog/2026-12-23-render-scale-dynamic-resolution-3.webp)

The arithmetic is worth keeping in mind. A scale applies to both axes, so 0.5 means a quarter of the pixels, and 0.25 means a sixteenth. Flat colour areas look nearly the same at every scale, while outlines carry almost all of the difference. If your game already runs [FXAA](/blog/fxaa-anti-aliasing-rust-game-engine/), remember that it cannot bring back detail the smaller texture never had.

## How does dynamic resolution work?

`DynamicResolution` is a resource that `RenderPlugin` inserts, switched off by default. You turn it on with a target frame rate:

```rust
*app.resources.expect_mut::<DynamicResolution>() = DynamicResolution::on(60.0);
```

When on, the renderer multiplies your render scale by one of five steps: 1, 0.85, 0.72, 0.6 and 0.5. Each step is about 0.72 of the pixels of the one before. `min_scale` defaults to 0.5, so the scale never goes below that step unless you change it.

The system reads only the time from one render stage to the next. The [implementation](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-render-backend/src/dynamic_resolution.rs) therefore needs no GPU timestamps and works with or without [vertical sync](https://en.wikipedia.org/wiki/Screen_tearing). An app that paces its own frames can report the milliseconds through `DynamicResolution::frame`.

## When does the scale go down and come back up?

Frame times are averaged over windows of 750 ms, and the window right after a change is ignored because the scene targets are recreated. A single frame of 250 ms or more counts as a hitch and is left out, unless three or more follow one another.

A window more than 12 percent over the budget starts a descent, one step per judged window, until a window fits or the lowest step is reached. After `probe_secs` of good windows, 8 seconds by default, the scale tries one step up. If that probe runs over budget it is taken back and the next probe waits twice as long.

The careful part is the case where pixels are not the problem. If the frame stays slow at the floor and did not get much faster, the limit is probably the CPU, the display or a pass that does not scale. The scale then returns to where the descent started and backs off for 30 seconds, doubling up to 600. Lowering resolution cannot fix a slow simulation, and the engine avoids leaving your picture soft for nothing.

## What does it not change?

Only what `FrameSettings::render_scale` changes is affected: the scene of the primary target's cameras. A camera group with its own `CameraFrame::render_scale`, cameras that draw into a texture, overlays and the window all keep their size. That means a [render-to-texture HUD inset](/blog/render-to-texture-in-space3d/) stays sharp while the battle behind it is scaled.

Static scaling also appears in the [quality tiers](/blog/graphics-quality-tiers-rust-low-medium-high-ultra/): the Low tier renders at 0.75, the others at 1. Before reaching for resolution, check the other costs listed in the [performance guide](/docs/performance/) and the [frame budget post](/blog/frame-budget-in-space3d/). Draw calls and uploads are not helped by fewer pixels.

## How do I run it and capture a frame?

The story renders without a window through the [gallery example](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-stories/examples/gallery.rs):

```bash
cargo run -p space3d-stories --example gallery -- out "Engine/Frame/Render Scale"
```

The gallery writes PNG files and an HTML index at the story's default size and knobs. The 1920 by 1080 frames here were rendered with [`run_story_headless`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-stories/src/runner.rs), which takes knob values and a size. The [storybook guide](/docs/storybook/) explains stories and knobs, and the [headless rendering post](/blog/headless-rendering-rust-render-to-png/) covers capturing in your own app.

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine in motion, and the game it was built for is covered on the [SpaceCorps blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### Does render scale blur my user interface?

No. Overlays such as egui are drawn at full resolution, and only the 3D scene goes through the smaller texture.

### Does dynamic resolution need GPU timestamp support?

No. It measures the time between render stages, so it runs on every backend the engine draws with through [wgpu](https://wgpu.rs).

### Can I combine my own scale with the automatic one?

Yes. The automatic step multiplies `FrameSettings::render_scale`, and the product is clamped to the same 0.25 to 1 range as any render scale.

## Try it

Clone the [Space3d repository](https://github.com/SpaceCorps/Space3d), run the gallery command above, and read the [graphics guide](/docs/graphics/) for the rest of the frame settings.
