---
title: Auto Exposure in Rust: Eye Adaptation in Space3d
description: How auto exposure works in Space3d: AutoExposure::on(), EV limits, metering, adaptation rates and a histogram pass, with a before and after frame of a space scene.
date: 2026-12-18
slug: auto-exposure-eye-adaptation-in-space3d
tags: [daily, rendering, auto-exposure, post-processing, examples]
image: /img/blog/2026-12-18-auto-exposure-eye-adaptation.webp
image_width: 1920
image_height: 1080
alt: A top-down space scene with three grey ships, two laser bolts and a copper planet over a purple nebula, rendered with auto exposure only
---

Auto exposure in a Rust game engine means the renderer measures how bright the frame is and scales it to a target, the way a camera or an eye adapts. The picture above is a frame of the [`post_processing` example](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/post_processing/src/main.rs) from Space3d, rendered headless by the engine with `SPACE3D_POST_EFFECTS=2`: only auto exposure is on, so the nebula, the planet and the three ships are exposed by the metered value and nothing else.

This post covers what the pass measures, the settings you can change, how it adapts over time, and what it looks like next to the same scene with every effect off. The [post-processing overview](/blog/post-processing-bloom-agx-film-grain-rust/) lists all the effects; this one is only about exposure.

## What does auto exposure actually do?

[Exposure](https://en.wikipedia.org/wiki/Exposure_(photography)) is how much light reaches the film or sensor. In an HDR renderer the scene holds values far above 1.0, and something has to decide which of them end up as white on the display. With a manual exposure that is a number you pick. With auto exposure the engine picks it every frame.

The [post-processing guide](/docs/graphics/post/) describes the rule: the metered value maps the scene's log-average luminance to middle grey (0.18) and is clamped to a range of stops. Each post group meters its own rect of the scene color and writes the camera's exposure into a 1 by 1 texture. The bloom prefilter and the composite then multiply by 2 to the power of that exposure plus `PostProcess::exposure`, so even [bloom's threshold](/blog/bloom-rust-game-engine-hdr-glow/) follows the metered value.

Stops are the unit here, the same idea as [exposure value](https://en.wikipedia.org/wiki/Exposure_value): one stop doubles or halves the light. That is why the limits are called `min_ev` and `max_ev`.

## How does the example turn it on?

The example keeps nine effect toggles and rebuilds the camera's `PostProcess` from them. The auto exposure branch is this, copied from [`main.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/post_processing/src/main.rs):

```rust
if ae {
    // A darker key than middle grey suits space: the lit hulls, not the void, set it.
    p = p.with_auto_exposure(AutoExposure::on()).with_exposure(-1.5);
}
```

Key `2` toggles it at run time. `SPACE3D_POST_EFFECTS=2` starts with only auto exposure, `SPACE3D_POST_EFFECTS=none` starts with everything off. The `-1.5` is a compensation in stops: the example wants a darker key than middle grey because the scene is mostly space.

## Which settings can I change?

The guide gives this snippet for the main knobs:

```rust
use space3d::prelude::*; // PostProcess
use space3d::render::{AutoExposure, Metering};

PostProcess::default()
    .with_auto_exposure(AutoExposure {
        min_ev: -4.0,               // darken a bright scene by 4 stops at most
        max_ev: 4.0,                // brighten a dark one by 4 at most
        metering: Metering::CenterWeighted,
        ..AutoExposure::on()
    })
    .with_exposure(-1.0);           // compensation: a darker key for space
```

`Metering::CenterWeighted` is the default and weighs the center four times the corners, linearly in the distance. `Metering::Average` weighs every pixel alike. The other settings in the guide are `low_percentile` and `high_percentile` (10 percent cut at each end), `adapt_to_bright` (3 per second) and `adapt_to_dark` (1 per second). `AutoExposure::instant()` sets the rates to infinity so the value converges in one frame.

## What does it look like with and without?

Left is `SPACE3D_POST_EFFECTS=none`, right is `SPACE3D_POST_EFFECTS=2`, both at frame 60 of the headless run and scaled to half size.

![Two space scenes side by side: the left one darker with a dim nebula, the right one brighter with a lighter purple nebula and a lighter planet](/img/blog/2026-12-18-auto-exposure-eye-adaptation-2.webp)

On these two captures the mean luma of the 1920 by 1080 frame is 42.7 without auto exposure and 62.1 with it, measured on the greyscale-converted images. The metered exposure brightened the frame, even after the example's `-1.5` compensation. The next crop shows the planet at full resolution.

![A magnified crop of the planet and one ship: darker on the left, brighter with a lighter night side on the right](/img/blog/2026-12-18-auto-exposure-eye-adaptation-3.webp)

The planet's lit side moves from a mid brown to a light tan, and the night side lifts from nearly black to a dark brown. Nothing was changed in the scene; only one multiplier moved.

## What does the pass ignore?

The guide lists the rules that matter for a space scene:

* **Black is not metered.** Luminance below 2 to the power of minus 16 is skipped, so a starfield on black is exposed for its ships, planets and nebulae and not brightened for the void. A frame with nothing metered holds the exposure.
* **A skybox is metered.** Only black is skipped. The guide warns that a dim HDR nebula that covers most of the frame sets the exposure, and for sky scenes recommends a negative compensation or a low `max_ev`. `AutoExposure` has no sky weight in this version.
* **A percentile window** (compute path) cuts the darkest and brightest 10 percent of the metered weight, so a small very bright light or a deep shadow does not swing the result.

This is also why the example uses `-1.5`: the nebula is exposed like any other scene luminance, so a darker key keeps the picture from washing out.

## How does it adapt, and what about cuts?

Each frame closes `1 - 2^(-dt * rate)` of the gap to the target. When the scene got brighter the rate is `adapt_to_bright`, which closes 7/8 of the gap in a second; when it got darker it is `adapt_to_dark`, which closes half the gap in a second. `dt` is `FrameInfo::delta`, and it is 0 when `Time::frame` did not advance, so the exposure is a pure function of the frames rendered and stays deterministic under `App::step_ticks`. The [headless capture post](/blog/headless-rendering-rust-render-to-png/) explains the capture path the frames above came from.

A camera's first metered frame snaps straight to the target, so a one-shot capture is exposed correctly. For a cut or teleport call `renderer.reset_post_history(camera)` and the next frame snaps again. With `FrameSettings::read_exposure`, `Renderer::camera_exposure(camera)` returns the applied exposure in stops, one to three frames late and without waiting for the GPU.

## How is the brightness measured on the GPU?

There are two paths. Where the device reports `GraphicsCaps::compute_histogram` (Metal, Vulkan, DX12, WebGPU and GLES 3.1 or newer) the engine runs one compute pass of two dispatches over a 255-bin log2 luminance histogram covering minus 16 to 16 stops, 1/8 stop per bin, and uses integer atomics, so the result is bit-for-bit deterministic. Everywhere else, such as WebGL2, four render passes compute a plain weighted log-average without the percentile window. Both stay within [the tolerances the guide lists](/docs/graphics/post/): 0.01 stops for the compute path against a reference and 0.2 for the render-pass path. The engine renders through [wgpu](https://wgpu.rs) and the shaders are written in [WGSL](https://www.w3.org/TR/WGSL/), so one set of passes covers the desktop and the browser.

The cost figure in the guide, on an Apple M4 Max with a 1080p rect, is 0.008 ms of GPU time for the compute path and 0.14 ms for the render passes. Auto exposure needs Hdr mode; in the Ldr fallback it is off and the manual exposure applies. The [performance guide](/docs/performance/) covers the wider frame budget, and the [tonemappers post](/blog/tonemapping-rust-game-engine-agx-aces-reinhard/) shows the curve that runs after the exposure.

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine in motion, and the [SpaceCorps game blog](https://play.spacecorps.tech/blog/) follows the game built on it. Press `2` in the example while the ships orbit to watch the exposure adapt live.

## Questions developers ask

### Is auto exposure on by default?

No. You opt in with `with_auto_exposure(AutoExposure::on())`, and the example does it from key `2` and `SPACE3D_POST_EFFECTS`; otherwise the manual exposure applies.

### Why is my dark scene too bright?

Auto exposure maps the log-average luminance to middle grey, so a dim scene is lifted. Use a negative compensation with `with_exposure`, as the example does with `-1.5`, or lower `max_ev` so the pass cannot brighten past the look you authored.

### Does it work in the browser?

Yes. Without compute histogram support the engine uses the four render passes, which need only texel loads. The guide notes that path has no percentile window. The [web size post](/blog/web-size-in-space3d/) covers shipping to the browser.

## Try it

Clone the engine from [GitHub](https://github.com/SpaceCorps/Space3d), run `cargo run -p post_processing --release` and press `2` to compare. Capture your own frame headless with:

```bash
SPACE3D_HEADLESS=1920x1080 SPACE3D_POST_EFFECTS=2 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=60 cargo run -p post_processing --release
```

The references are the [graphics docs](/docs/graphics/), the [post-processing guide](/docs/graphics/post/), the [color grading post](/blog/color-grading-3d-lut-rust-game-engine/) and [Rust](https://www.rust-lang.org) itself.
