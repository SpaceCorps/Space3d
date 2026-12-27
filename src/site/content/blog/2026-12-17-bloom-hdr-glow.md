---
title: Bloom in a Rust Game Engine: HDR Glow in Space3d
description: How bloom works in Space3d: the Bloom threshold, intensity and scatter, the prefilter and mip chain, and a before and after crop of lasers and engine glow.
date: 2026-12-17
slug: bloom-rust-game-engine-hdr-glow
tags: [daily, rendering, bloom, post-processing, examples]
image: /img/blog/2026-12-17-bloom-hdr-glow.webp
image_width: 1920
image_height: 1080
alt: Three grey ships with glowing engines, a red and a green laser bolt and a copper planet over a purple nebula in the Space3d post_processing example, rendered with bloom only
---

Bloom in a Rust game engine is a few fields on a struct in Space3d: `PostProcess` carries a `Bloom`, and anything brighter than its threshold gets a halo. The picture above is a frame of the [`post_processing` example](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/post_processing/src/main.rs), rendered headless by the engine with every effect off except bloom, so the green and red halos around the laser bolts and the warm glow at the engine nozzles are the only thing the pass adds.

This post covers what blooms and why, the settings the engine exposes, how the pass is built from a mip chain, and what it looks like next to the same frame without it. The [post-processing overview](/blog/post-processing-bloom-agx-film-grain-rust/) lists every effect; here we only look at the glow.

## What makes a pixel bloom?

Bloom is the soft halo a camera or an eye produces around something very bright; the [Wikipedia article on bloom](https://en.wikipedia.org/wiki/Bloom_(shader_effect)) gives the history. In a renderer the rule is simple: only values above a threshold spread. The [post-processing guide](/docs/graphics/post/) says what blooms is exposed radiance above the threshold: emissive materials, bright lights on shiny surfaces, unlit colors above 1, particles and `HdrScene` overlays.

That depends on the scene being [high dynamic range](https://en.wikipedia.org/wiki/High-dynamic-range_rendering), meaning a pixel can hold 8.0 and not just 1.0. The example uses exactly that. Its laser bolts are unlit materials whose color is far above 1, and its engine nozzles are unlit spheres with a color such as `(4.0, 10.0, 24.0)`. The guide gives the same kind of example: a material `emissive` of 8 at exposure 0 glows, while the same at `with_exposure(-3.0)`, which exposes it to 1.0, does not.

## How does the example turn bloom on?

Bloom is on by default, because `PostProcess::default()` carries `Bloom::glow()`. The example keeps nine effect toggles and rebuilds the camera's `PostProcess` from them; the bloom line is the first one:

```rust
let mut p = PostProcess::default().with_tonemapper(TONEMAPPERS[self.tonemapper]);
p.bloom.enabled = bloom;
```

Key `1` toggles it at run time. `SPACE3D_POST_EFFECTS=1` starts the example with only bloom on, and `SPACE3D_POST_EFFECTS=none` starts with every effect off, which is how the "without" frames below were captured. With no tuning at all you get the defaults, so the glow you see in the hero image is the stock `Bloom::glow()`.

## Which Bloom settings can I change?

The guide lists every field with its default for `Bloom::glow()`:

| `Bloom` field | default | meaning |
|---|---|---|
| `intensity` | 0.35 | additive: bloom times intensity is added |
| `threshold` | 1.0 | exposed radiance where bloom starts; 0 means everything blooms |
| `soft_knee` | 0.5 | knee width as a fraction of the threshold, 0 is a hard cut |
| `scatter` | 0.7 | how much the coarse levels weigh: tight glow to wide haze |
| `composite` | `Additive` | `Additive` adds light, `EnergyConserving` mixes it as a veil |
| `mip_count` | 6 | levels of the reference chain, 1 to 8 |

You change them with builder calls. This is the guide's own snippet:

```rust
PostProcess::default().with_bloom(
    Bloom::glow()
        .with_intensity(0.5)       // additive gain
        .with_threshold(1.0, 0.5)  // exposed radiance where bloom starts, knee fraction
        .with_scatter(0.8),        // 0 tight glow ... 1 wide haze
)
```

There are two presets. `Bloom::glow()` is for game emissives and is the default. `Bloom::natural()` uses threshold 0, energy-conserving composite at 0.15 and scatter 0.85, a photographic veil that keeps the mean brightness of the image. `PostProcess::without_bloom()` turns the pass off, and `with_quality(GraphicsQuality)` picks `mip_count` and `max_mip_height` per tier (Low 4 and 270, Medium 6 and 540, High 7 and 720); the [quality tiers post](/blog/graphics-quality-tiers-rust-low-medium-high-ultra/) has the whole table.

## What does bloom do to a laser bolt?

The first crop is the green laser and the nozzles of the ship above it, magnified three times with nearest-neighbour scaling so every pixel is visible. Left is `SPACE3D_POST_EFFECTS=none`, right is `SPACE3D_POST_EFFECTS=1`.

![A magnified crop of a green laser bolt and a ship's nozzles: hard-edged on the left, with a green halo and blue-white glow on the right](/img/blog/2026-12-17-bloom-hdr-glow-2.webp)

Without bloom the bolt is a thin line whose color is clipped to near white by the tonemapper. With bloom its own hue spreads into the space around it. That is the practical use: a color that is above the displayable range still reads as green or red because its halo carries the hue. The second crop is a hull with two engine nozzles in front of the planet.

![A magnified crop of a grey ship beside the dark side of a planet: white nozzles on the left, orange glowing nozzles on the right](/img/blog/2026-12-17-bloom-hdr-glow-3.webp)

Notice that the grey hull and the blue canopy are unchanged. They sit below the threshold, so the pass leaves them alone, which is the point of thresholding.

## How is the pass built?

Bloom runs per post group (camera rect) after the scene and before the composite. The guide describes four steps:

1. **Prefilter.** The scene is scaled to half its size, each pixel is multiplied by the camera exposure, soft-thresholded on its brightest channel and softly limited. A stray specular spike of 1000 glows like a pixel of about 63, which the guide calls the firefly guard. A small tent filter follows.
2. **Downsample.** Each level is made from the previous one with 13 bilinear taps, following [Jimenez 2014](https://www.iryoku.com/next-generation-post-processing-in-call-of-duty-advanced-warfare).
3. **Upsample.** Each level is blended into the one above, weighted by `scatter`.
4. **Composite.** Level 0 is added after exposure and before vignette, grading and the tonemapper.

Because bloom is added before the tonemapper, the halo is tonemapped together with the scene; the [tonemappers post](/blog/tonemapping-rust-game-engine-agx-aces-reinhard/) shows how the curves treat highlights. Every pass is a full-screen triangle with explicit-LOD sampling only, which the guide notes is portable to WebGL2, and pixels outside the post group's rect weigh nothing, so split screens do not bleed into each other.

The guide documents a specific property here: the prefilter's only non-linear steps act on each pixel alone, so every pixel has the same total weight wherever it sits. A small bright source moving over the pixel grid adds the same light at every position; the guide measures a spread of 0.02 to 0.1 percent at 720p, 1080p and 1440p for sources of 1 to 4 pixels, against a 0.3 percent limit in the test. The older prefilter let a 2 px source vary by 11 percent as it moved, so stars and bolts pulsed while the camera panned.

A second consequence is that glow is proportional to the energy above the threshold, whatever the source's size. The guide adds a practical warning: if a dense starfield veils the image, keep the stars below the threshold rather than lowering `intensity`, which would also dim the engines and lasers.

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine in motion, and the [SpaceCorps game blog](https://play.spacecorps.tech/blog/) follows the game built on it. The engine renders through [wgpu](https://wgpu.rs), so the same bloom shaders run on Metal, Vulkan, DX12 and in the browser.

## Questions developers ask

### Is bloom on by default?

Yes. `PostProcess::default()` carries `Bloom::glow()`. Use `without_bloom()` or `Bloom { enabled: false, .. }` to turn it off. The example sets `bloom.enabled` from key `1` and `SPACE3D_POST_EFFECTS`.

### Why does my bright object not glow?

Bloom works on exposed radiance. If the object is below the threshold after exposure, nothing spreads. Raise the material's emissive or color above 1, or lower the threshold. The guide's example: emissive 8 glows at exposure 0 but not at `with_exposure(-3.0)`.

### What does bloom cost?

The guide states a spec of 0.20 ms for 6 mips at 1080p on the dev machine and reports 0.14 to 0.17 ms measured there, with the test `bloom_gate_1080p` behind the figure. For small preview rects it suggests turning bloom off or setting `Bloom::min_rect_height`. The [performance guide](/docs/performance/) covers the wider budget.

## Try it

Clone the engine from [GitHub](https://github.com/SpaceCorps/Space3d), run `cargo run -p post_processing --release` and press `1` to compare the glow live. Capture your own frame headless with:

```bash
SPACE3D_HEADLESS=1920x1080 SPACE3D_POST_EFFECTS=1 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=60 cargo run -p post_processing --release
```

The references are the [graphics docs](/docs/graphics/), the [post-processing guide](/docs/graphics/post/) and the [FXAA post](/blog/fxaa-anti-aliasing-rust-game-engine/), whose pass runs after the tonemapper; the engine is written in [Rust](https://www.rust-lang.org).
