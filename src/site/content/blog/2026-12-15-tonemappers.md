---
title: Tonemapping in Rust: AgX, ACES and Reinhard
description: Compare the Tonemapper choices of the Space3d post_processing example in Rust: AgX, AcesFitted, Reinhard and the rest, on one HDR space frame and one PostProcess.
date: 2026-12-15
slug: tonemapping-rust-game-engine-agx-aces-reinhard
tags: [daily, rendering, tonemapping, post-processing, examples]
image: /img/blog/2026-12-15-tonemappers.webp
image_width: 1920
image_height: 1080
alt: Three grey ships, a copper planet and two white laser bolts over a purple nebula in the Space3d post_processing example, tonemapped with AgX and no other effect
---

Tonemapping in a Rust game engine is one field on the camera: the `Tonemapper` of a `PostProcess`. The picture above is a frame from the [`post_processing` example](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/post_processing/src/main.rs) in Space3d, rendered headless by the engine itself with every other effect off, so what you see is the default AgX curve and nothing else: a copper planet, three ships and two laser bolts over a purple nebula.

This post shows how the example picks a tonemapper, what the five choices in its list are, and how the same frame changes when you switch between them. The [post-processing post](/blog/post-processing-bloom-agx-film-grain-rust/) covers the whole stack and the [color grading post](/blog/color-grading-3d-lut-rust-game-engine/) covers what comes after the curve; this one is only about the curve.

## What does a tonemapper do?

The scene is rendered into an HDR texture (`Rgba16Float`), where lighting, emissive materials and clear colors keep values above 1. A display cannot show that, so the composite pass applies the exposure and then a [tonemapper](https://en.wikipedia.org/wiki/Tone_mapping) that compresses radiance into 0 to 1. The [frame guide](/docs/graphics/frame/) puts it plainly: radiance 1.0 is diffuse white at exposure 0, and clear colors are radiance too, so they are exposed and tonemapped like everything else. The choice decides how bright lights roll off, whether saturated colors keep their hue, and how dark the mid tones are.

The default for `PostProcess` is `AgX`. Turning it on takes the components the [graphics docs](/docs/graphics/frame/) show:

```rust
PostProcess::default()            // AgX, exposure 0, Bloom::glow(), dither on
    .with_exposure(0.5)           // stops: radiance x 2^0.5
    .with_tonemapper(Tonemapper::AcesFitted)
```

## Which tonemappers does the example offer?

The example keeps its choices in one array and cycles through it with the `T` key:

```rust
const TONEMAPPERS: [Tonemapper; 5] = [
    Tonemapper::AgX,
    Tonemapper::AcesFitted,
    Tonemapper::KhronosPbrNeutral,
    Tonemapper::Reinhard,
    Tonemapper::None,
];

let mut p = PostProcess::default().with_tonemapper(TONEMAPPERS[self.tonemapper]);
```

The frame guide describes each one. `AgX` is the default and saturated lights go to white without hue skew. `AcesFitted` is Stephen Hill's filmic [ACES](https://en.wikipedia.org/wiki/Academy_Color_Encoding_System) fit, contrasty. `KhronosPbrNeutral` keeps base colors faithful for UI and product previews and rolls highlights off from 0.76, with a toe that crushes dim saturated colors; the [Khronos PBR Neutral](https://github.com/KhronosGroup/ToneMapping/tree/main/PBR_Neutral) page describes the operator. `Reinhard` is a luminance Reinhard: hue-preserving, and it never reaches white. `None` clamps to 0..1. The engine has two more that the example does not cycle: `AgXPunchy` and `KhronosPbrNeutralNoToe`. For AgX itself see Troy Sobotka's [AgX repository](https://github.com/sobotka/AgX).

## What does the same frame look like under ACES?

All frames here are the same scene and the same frame number, with `SPACE3D_POST_EFFECTS=none`, and only `SPACE3D_POST_TONEMAPPER` changes. Index 1 is `AcesFitted`:

![The post_processing scene tonemapped with AcesFitted: a darker nebula and planet, higher contrast, laser bolts still white](/img/blog/2026-12-15-tonemappers-2.webp)

Compared with the AgX frame at the top, the nebula is darker and more contrasted, the planet's lit side is deeper, and the dark side of the planet drops to black. The lasers are still white. That matches the docs' one-word descriptions, contrasty for ACES against a gentler AgX.

## What does Reinhard do to the lasers?

Index 3 is `Reinhard`:

![The post_processing scene tonemapped with Reinhard: the laser bolts keep their red and green hue instead of going white](/img/blog/2026-12-15-tonemappers-3.webp)

The difference to look at is the lasers. Under AgX and ACES the bright bolts go to white; under Reinhard one is salmon red and the other green, as authored. That is the hue-preserving property in the table, and the price is that nothing ever reaches pure white. The docs make the same trade-off for the engine's own look: in an effect-heavy battle, AgX turns a red exhaust into a near-white peach core, and `AgXPunchy` was added to keep such hues at the cost of darker mid tones. Their numbers: the red exhaust core comes out as (243, 177, 158) with Punchy instead of (234, 197, 186) with AgX, and a half stop of exposure restores most of the brightness lost.

## Which one should you choose?

The docs say to choose explicitly. `AgX` is the default because it is safe for any content: dim scenes keep their brightness and nothing clips. For a dark space scene with saturated effects, the recommended look is `AgXPunchy` with `.with_exposure(0.5)`; for dim atmospheric scenes and menus, keep `AgX`. `KhronosPbrNeutral` suits art where base colors must read faithfully, with `KhronosPbrNeutralNoToe` for art authored for the display, which passes unchanged below 0.8. A dim saturated sky such as this nebula is the awkward case: the docs measured a dim teal of (21, 47, 65) coming out as (1, 36, 69) with Punchy and (1, 40, 60) with Neutral, and offer three fixes, among them `AgX` with `ColorGrading::vivid()`. Read the [frame guide](/docs/graphics/frame/) before settling on one, and compare candidates on your own scene.

## Run it and capture the frames

```text
cargo run -p post_processing --release
SPACE3D_POST_EFFECTS=none SPACE3D_POST_TONEMAPPER=3 cargo run -p post_processing --release
SPACE3D_POST_EFFECTS=none SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=60 cargo run -p post_processing --release --features space3d/test
```

The first command opens the window, where `T` cycles the tonemapper and the digits `1` to `9` toggle the effects. The second starts with Reinhard and no effects, and the third writes a frame without a window. The [headless rendering post](/blog/headless-rendering-rust-render-to-png/) explains the capture plugin.

## Questions developers ask

### Is there a CPU version of the curves?

Yes. `Tonemapper::apply` is the CPU mirror of every curve, meant for tests and UI previews, according to the frame guide.

### Does tonemapping work in the browser?

Yes, with a caveat. On WebGL2-class devices without float rendering, the scene texture is 8-bit and every fragment and clear color is exposed and tonemapped with the camera's operator as it is written; bloom and auto exposure are off there. The [browser post](/blog/rust-game-in-the-browser-wasm-webgpu-webgl2/) covers the web build.

### Does exposure belong before or after the curve?

Before. Exposure is applied before the bloom threshold and the tonemapper, so changing it changes how the curve behaves. Grading steps such as `gain`, `lift` and `gamma` run after the tonemapper on display colors.

## Watch it

OGLDEV's [HDR and tone mapping using OpenGL](https://www.youtube.com/watch?v=xGArZnotM8k) introduces the idea with the Reinhard operator; the engine's curves are more elaborate, but the problem is the same. The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine in motion, and the [SpaceCorps game blog](https://play.spacecorps.tech/blog/) follows the game built on it. For a broader survey see [high-dynamic-range rendering](https://en.wikipedia.org/wiki/High-dynamic-range_rendering) and, for rendering code, [wgpu](https://wgpu.rs).

## Try it

Clone the engine from [GitHub](https://github.com/SpaceCorps/Space3d), run `post_processing` and press `T` to cycle the curves while you watch the lasers. The references are the [graphics docs](/docs/graphics/), the [post-processing guide](/docs/graphics/post/), the [frame guide](/docs/graphics/frame/) and [getting started](/docs/getting-started/); the [quality tiers post](/blog/graphics-quality-tiers-rust-low-medium-high-ultra/) shows how post settings change per tier.
