---
title: FXAA Anti-Aliasing in a Rust Game Engine
description: How FXAA anti-aliasing works in Space3d: PostProcess::with_fxaa and FxaaQuality, the pass after tonemapping, the quality table and a before and after crop.
date: 2026-12-16
slug: fxaa-anti-aliasing-rust-game-engine
tags: [daily, rendering, fxaa, anti-aliasing, post-processing, examples]
image: /img/blog/2026-12-16-fxaa-anti-aliasing.webp
image_width: 1920
image_height: 1080
alt: Three grey ships, a copper planet and two white laser bolts over a purple nebula in the Space3d post_processing example, rendered with only FXAA enabled
---

FXAA anti-aliasing in a Rust game engine is one builder call in Space3d: `PostProcess::with_fxaa(FxaaQuality)`. The picture above is a frame from the [`post_processing` example](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/post_processing/src/main.rs), rendered headless by the engine itself with every effect off except FXAA, so the only thing that touches the pixels after tonemapping is the anti-aliasing pass.

This post explains what the pass does, how the example turns it on, what the four quality levels mean, and how the same ship edge looks with and without it. The [post-processing overview](/blog/post-processing-bloom-agx-film-grain-rust/) covers the other effects; this one is only about edges.

## What is FXAA and why use it?

[Aliasing](https://en.wikipedia.org/wiki/Aliasing) is the staircase you see on a diagonal edge: the scene is sampled once per pixel, so an edge is either in a pixel or not. [FXAA](https://en.wikipedia.org/wiki/Fast_approximate_anti-aliasing) works on the finished picture instead of the geometry: it finds edges by local contrast and blends along them. The [post-processing guide](/docs/graphics/post/) says Space3d implements FXAA 3.11 by Timothy Lottes, the PC quality path.

The alternative is [MSAA](https://en.wikipedia.org/wiki/Multisample_anti-aliasing) on the primary target, which the [graphics guide](/docs/graphics/) sets with `Renderer::set_msaa_samples(4)` or a quality preset. The same guide names FXAA as the choice "where MSAA is too expensive (WebGL2)": the Low tier uses FXAA Low instead of MSAA, and the Medium tier uses 4 samples on tile-based GPUs and one sample plus FXAA Medium elsewhere. The [quality tiers post](/blog/graphics-quality-tiers-rust-low-medium-high-ultra/) has the full table.

## How does the example turn it on?

The example keeps its effects in a list of nine toggles and rebuilds the camera's `PostProcess` from them. The FXAA branch is two lines:

```rust
if fxaa {
    p = p.with_fxaa(FxaaQuality::Medium);
}
```

Key `3` toggles it at run time, and `SPACE3D_POST_EFFECTS=3` starts the example with only that effect on (a list such as `1,4,7` picks several, `none` picks none). `FxaaQuality::Medium` is the default quality; the guide also lets you write `anti_aliasing: AntiAliasing::Fxaa(q)` on the struct.

## What do the four quality levels mean?

| `FxaaQuality` | Lottes preset | search steps | edge threshold | sub-pixel |
|---|---|---|---|---|
| `Low` | 10 | 3 | 1/4 | 0.75 |
| `Medium` (default) | 12 | 5 | 1/6 | 0.75 |
| `High` | 29 | 12 | 1/8 | 0.75 |
| `Ultra` | 39 | 12 | 1/8 | 1.0 |

The table is from the guide. A lower edge threshold finds fainter edges, more search steps follow an edge further, and the sub-pixel value controls how much thin detail is blended. `PostProcess::with_quality` sets the FXAA quality to the tier's (Low, Medium or High) when FXAA is on, so most games never name a level themselves.

## What does it do to a real edge?

The next crop shows a ship hull from the hero frame magnified three times with nearest-neighbour scaling, so every pixel is visible. The left half is rendered with `SPACE3D_POST_EFFECTS=none` and the right half with `SPACE3D_POST_EFFECTS=3`.

![A magnified crop of a grey ship hull: stair-stepped edges without FXAA on the left and smoothed edges with FXAA on the right](/img/blog/2026-12-16-fxaa-anti-aliasing-2.webp)

On the left the wing and hull edges step in whole pixels. On the right the steps are blended into the background. The second crop is the dark limb of the planet, an edge between two flat colors, where the effect is easiest to see.

![A magnified crop of the dark edge of the planet against the purple nebula: a pixel staircase on the left and a smooth curve with FXAA on the right](/img/blog/2026-12-16-fxaa-anti-aliasing-3.webp)

Notice what FXAA cannot do: it only sees the final pixels, so a one-pixel star or a thin laser bolt is blended, not recovered. That is the price of a cheap pass.

## Where does the pass sit in the frame?

FXAA runs after tonemapping. The composite writes an 8-bit intermediate (`Rgba8UnormSrgb`, the target's size) instead of the target, and one more full-screen pass reads it, finds edges using the square root of the Rec. 601 luma of the display-linear color, blends along them and writes the target. Film grain, dither and the output encoding are applied in that last pass, so FXAA never smears the grain. In the frame diagram of the graphics guide the chain reads auto exposure, bloom chain, composite, then optionally FXAA, then the display. The [frame guide](/docs/graphics/frame/) describes the stages around it.

Every tap is clamped to the post group's rectangle, so split screens never bleed into each other, and the pass uses only explicit-LOD sampling so it also runs on WebGL2. The cost the guide states is one pass plus the intermediate, 8.3 MB at 1080p. Because that intermediate has only 8 bits, the composite dithers what it writes there; the guide explains that without this a smooth dark gradient would show bands, and the [dither article](https://en.wikipedia.org/wiki/Dither) on Wikipedia is a good primer on why.

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine in motion, and the [SpaceCorps game blog](https://play.spacecorps.tech/blog/) follows the game built on it. The engine renders through [wgpu](https://wgpu.rs), so the same FXAA shader runs on Metal, Vulkan, DX12 and in the browser.

## Questions developers ask

### Should I use FXAA or MSAA?

The guide's own answer is MSAA on the primary target where you can afford it and FXAA where you cannot, mainly WebGL2. The tiers follow that: High and Ultra use 4 samples, Low uses FXAA Low. You can combine them, but the post guide documents FXAA as the replacement path for the low tiers.

### Does FXAA blur film grain or the UI?

Grain no: it is added in the same pass after the anti-aliasing. For overlays, the default `OverlayStage::AfterTonemap` draws after every post group and after FXAA, so egui text stays sharp.

### Does it work with split screens and render targets?

Yes. Taps are clamped to the post group's rectangle, and render targets with a transparent clear keep their alpha, because FXAA filters premultiplied colors and alpha together.

## Try it

Clone the engine from [GitHub](https://github.com/SpaceCorps/Space3d), run `cargo run -p post_processing --release` and press `3` to compare the edges live. Capture your own frame headless with:

```bash
SPACE3D_HEADLESS=1920x1080 SPACE3D_POST_EFFECTS=3 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=60 cargo run -p post_processing --release
```

The references are the [graphics docs](/docs/graphics/), the [post-processing guide](/docs/graphics/post/) and the [color grading post](/blog/color-grading-3d-lut-rust-game-engine/), which runs before this pass; the engine is written in [Rust](https://www.rust-lang.org).
