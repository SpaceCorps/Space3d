---
title: Dithering in Rust: Fixing Color Banding in Space3d
description: How PostProcess::dither removes color banding from dark gradients in Space3d: triangular dither, the last pass, FXAA, and a stretched before and after crop of a nebula.
date: 2026-12-18
slug: dither-banding-in-space3d
tags: [daily, rendering, dither, post-processing, examples]
image: /img/blog/2026-12-18-dither-banding.webp
image_width: 1920
image_height: 1080
alt: A top-down space scene with three grey ships, two pinkish laser bolts and a copper planet over a dark purple nebula, rendered with dither only
---

Dithering in a Rust game engine is a single boolean on the post-processing settings, and it is what stops a smooth dark gradient from turning into visible steps. The picture above is a frame of the [`post_processing` example](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/post_processing/src/main.rs) from Space3d, rendered headless by the engine with `SPACE3D_POST_EFFECTS=9`: only dither is on, over the dark edges of a nebula that fades into black space.

On a full frame the effect is nearly invisible, which is the point of it. This post explains what [color banding](https://en.wikipedia.org/wiki/Colour_banding) is, where Space3d's dither runs, how it interacts with FXAA, and shows a crop of the nebula with the levels stretched so you can see what the pass does.

## What is color banding?

A display takes 8 bits per channel, so a dark gradient that should be smooth has only a few codes to work with. Between two neighbouring codes, a renderer that simply rounds produces a flat region, then a jump, then another flat region: bands. The effect is worst in the dark, where the eye is sensitive to small steps, which is why nebulae, vignettes and night skies show it first.

[Dithering](https://en.wikipedia.org/wiki/Dither) is the standard cure: add a little noise before the rounding so that the error is spread out instead of stacked into edges. The cost is noise of about one code, which the eye reads as a smooth ramp.

## What does Space3d's dither do?

The field is documented in the renderer's source as `pub dither: bool`: a plus or minus one LSB triangular dither before 8-bit quantization, and its default is true. So a plain `PostProcess::default()` already dithers; you only notice the switch when you turn it off, which is what the example does for its comparison frames.

The [post-processing guide](/docs/graphics/post/) gives the order of the passes in a post group. The last pass does grain, then dither, then the output encoding. The last pass is the composite, or the FXAA pass when FXAA is on. That placement matters: dither runs after every effect, so the noise is the final thing added to the picture and nothing downstream, such as grading or a tonemapper curve, can stretch it.

## How does the example toggle it?

The example keeps nine switches and rebuilds the camera's `PostProcess` from them. The dither line is the last one, copied from [`main.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/post_processing/src/main.rs):

```rust
p.distortion.enabled = distortion;
p.distortion.chromatic = 0.4;
p.dither = dither;
p
```

Key `9` toggles it at run time. `SPACE3D_POST_EFFECTS=9` starts with only dither on and `SPACE3D_POST_EFFECTS=none` starts with every switch off, dither included, even though the engine default is on. That is how the "without" frames were captured.

## What does it look like with the levels stretched?

On the unstretched crop below, from the dark right edge of the nebula, the two sides look alike. Left is `SPACE3D_POST_EFFECTS=none`, right is `SPACE3D_POST_EFFECTS=9`, magnified two times with nearest-neighbour scaling.

![A magnified crop of a dark nebula edge fading into black space with a few stars, the same on both sides](/img/blog/2026-12-18-dither-banding-2.webp)

The second image is the same crop with every channel multiplied by 6, which is how you check for banding in a dark ramp.

![The same crop with brightness multiplied by six: smooth hard-edged steps on the left, a finer gradient with a faint grain on the right](/img/blog/2026-12-18-dither-banding-3.webp)

On the left the transition from pink to violet to black is made of flat steps with clean edges. On the right the same transition carries a fine grain and its steps dissolve into the noise. I measured the two full 1920 by 1080 frames: dither changed the colour of 48 percent of the pixels, and in 0.1 percent of them by more than three codes in total over the three channels, so it is a one-code effect nearly everywhere.

## Why does FXAA need its own dither?

FXAA is the one place where dither had a bug, and the guide documents it. With FXAA on, the composite no longer writes the target. It writes an 8-bit intermediate `L` (`Rgba8UnormSrgb`) and the FXAA pass reads it, so the rounding to 8 bits happens before the last pass. The guide says that until 2026-11 the composite did not dither that intermediate: a smooth dark gradient was rounded into bands, and the dither of the last pass only added noise to values that were already whole codes. Every tier that uses FXAA, Low and Medium and the higher ones without 4 times MSAA, showed bands that the others did not.

The fix is that the composite dithers what it writes into `L`, with its own hash of the frame's seeds. Where FXAA finds no edge it copies the pixel, and leaves it as it is, because a second dither would add noise only. Where it blends, the pixel is fractional again and is dithered as before. The noise of one code is far under FXAA's edge thresholds, so the same edges are found. The [FXAA post](/blog/fxaa-anti-aliasing-rust-game-engine/) covers the anti-aliasing pass itself.

The guide pins this with a test, `fxaa_intermediate_is_dithered`: a ramp over 8 dark codes across 256 pixels, in 16-pixel column blocks. With the dither each block is within 0.023 codes of the ramp, and without it up to 0.19 codes away.

## How is it seeded, and does it flicker?

Like [film grain](/blog/vignette-chromatic-aberration-film-grain-rust/), dither is seeded. The guide says the seeds of animated grain and dither are uploaded for 64 frames at once, one aligned uniform slot per frame and post group, selected with a dynamic offset, and that the whole pipeline is deterministic: the same ticks give identical images, which is what [golden screenshot tests](/blog/headless-rendering-rust-render-to-png/) rely on. Grain and dither are also weighted by alpha, so render targets with a transparent clear keep their alpha.

One honest limit from the guide: pure black keeps the sparkle that any plus or minus one LSB dither gives it, one pixel in eight at code 1, with or without FXAA. If you see stars of noise in a black sky on a very dark monitor, that is the dither working as designed.

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine in motion, and the [SpaceCorps game blog](https://play.spacecorps.tech/blog/) follows the game built on it. The engine renders through [wgpu](https://wgpu.rs), so the same final pass runs on desktop and in the browser.

## Questions developers ask

### Is dither on by default?

Yes. The `dither` field of `PostProcess` defaults to true. The example turns it off with `SPACE3D_POST_EFFECTS=none` to show the difference.

### Does dither add visible noise?

It adds plus or minus one code of triangular noise in the encoded space, below what you can see at normal brightness. The stretched crop above exaggerates it by a factor of six on purpose. The [tonemappers post](/blog/tonemapping-rust-game-engine-agx-aces-reinhard/) covers the curve that decides which colours end up in the dark range in the first place.

### Does it cost anything?

It is part of the last pass, not a pass of its own. The composite listed alone in the guide's pass table is one pass for exposure, tonemapper and dither together. The [frame budget post](/blog/frame-budget-in-space3d/) shows how the engine budgets a frame.

## Try it

Clone the engine from [GitHub](https://github.com/SpaceCorps/Space3d), run `cargo run -p post_processing --release` and press `9` to toggle the dither. Capture your own frame headless with:

```bash
SPACE3D_HEADLESS=1920x1080 SPACE3D_POST_EFFECTS=9 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=60 cargo run -p post_processing --release
```

The references are the [graphics docs](/docs/graphics/), the [post-processing guide](/docs/graphics/post/), the [post-processing overview](/blog/post-processing-bloom-agx-film-grain-rust/) and [Rust](https://www.rust-lang.org) itself.
