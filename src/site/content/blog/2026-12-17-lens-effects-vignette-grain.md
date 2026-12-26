---
title: Vignette, Chromatic Aberration and Film Grain in Rust
description: Vignette, chromatic aberration and film grain in Space3d: the PostProcess builder calls, the settings the engine documents and crops of what each pass does to the pixels.
date: 2026-12-17
slug: vignette-chromatic-aberration-film-grain-rust
tags: [daily, rendering, vignette, film-grain, post-processing, examples]
image: /img/blog/2026-12-17-lens-effects-vignette-grain.webp
image_width: 1920
image_height: 1080
alt: Three grey ships, a copper planet and two white laser bolts over a purple nebula in the Space3d post_processing example, with vignette, chromatic aberration and film grain enabled
---

Vignette, chromatic aberration and film grain are the three lens effects of Space3d's post-processing stack, and each one is a field or a builder call on `PostProcess`. The picture above is a frame of the [`post_processing` example](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/post_processing/src/main.rs), rendered headless by the engine with only those three on: the corners are darker, the stars near the edges smear into small rainbows, and the nebula carries a fine noise.

This post explains what each effect computes, how the example configures it, what the documented settings are, and what the pixels look like with and without it. The [post-processing overview](/blog/post-processing-bloom-agx-film-grain-rust/) covers the full list; the [bloom post](/blog/bloom-rust-game-engine-hdr-glow/) of the same day covers the glow.

## What do the three effects do?

A real lens and sensor leave marks on a picture, and games add them back on purpose.

- [Vignetting](https://en.wikipedia.org/wiki/Vignetting) is the darkening toward the corners of an image.
- [Chromatic aberration](https://en.wikipedia.org/wiki/Chromatic_aberration) is a lens failing to focus all colors at the same place, so red and blue fringes appear on edges, more strongly away from the center.
- [Film grain](https://en.wikipedia.org/wiki/Film_grain) is the random texture of photographic film.

The [post-processing guide](/docs/graphics/post/) puts them in the group it calls the display-space effects, together with FXAA, and lists them in the frame order: chromatic aberration is applied when the scene is sampled in the composite, vignette comes after bloom and before the tonemapper, and grain is applied in the last pass, after dither is added and before the output encoding.

## How does the example configure them?

The example rebuilds the camera's `PostProcess` from nine toggles. The three lens effects are these lines:

```rust
p.vignette = Vignette {
    enabled: vignette,
    intensity: 0.35,
    ..Vignette::default()
};
p = p.with_chromatic_aberration(if ca { 0.25 } else { 0.0 });
p.film_grain = FilmGrain {
    enabled: grain,
    intensity: 0.05,
    ..FilmGrain::default()
};
```

Keys `4`, `5` and `6` toggle them at run time. `SPACE3D_POST_EFFECTS=4,5,6` starts the example with only these three on, and `SPACE3D_POST_EFFECTS=none` starts with all nine off. The guide shows the same effects as chained builder calls: `with_vignette(...)`, `with_chromatic_aberration(0.15)` and `with_film_grain(...)`.

## What are the vignette settings?

`Vignette` darkens, or tints, toward the corners, in HDR before the tonemapper: `color x mix(1, vignette.color, intensity x f)`. The factor `f` rises smoothly from 0 to 1 over the last `smoothness` of the distance to the corners. `roundness` 1 is circular whatever the aspect ratio, 0 follows the rect's shape, `center` moves the whole thing, and a black `color` darkens while another color tints. At the defaults, intensity 0.3, the corners are 30 percent darker. The example uses 0.35, a little stronger.

It runs before the tonemapper, so the curve sees the darkened values; the [tonemappers post](/blog/tonemapping-rust-game-engine-agx-aces-reinhard/) shows what the curve does with highlights.

## What does chromatic aberration do to a star?

`ChromaticAberration { enabled, intensity }`, or `with_chromatic_aberration(i)`, samples red and blue apart, radially from the center of the rect, growing with the square of the distance. At the corners the split is `intensity x 2 %` of the rect's width, which makes it independent of resolution. For the example's 0.25 that is 0.5 percent of the width, about 9.6 pixels on a 1920 pixel frame.

The next crop is the top-right corner, magnified three times with nearest-neighbour scaling. Left is `SPACE3D_POST_EFFECTS=none`, right is `SPACE3D_POST_EFFECTS=4,5,6`.

![A magnified crop of the top-right corner: small grey star dots on the left, rainbow-colored smears with a noisy background on the right](/img/blog/2026-12-17-lens-effects-vignette-grain-2.webp)

Each star has become a short rainbow streak. The guide explains why it is not three separate dots: up to 1.5 pixels from green, red and blue are one tap each, and a wider split is a spectrum of taps at most 1.5 pixels apart, at most 17 of them. A star smears into a small rainbow instead of three dots, and the cost stays bounded whatever the intensity. The guide gives the composite's time at 1080p on its dev machine as 0.091 ms without aberration, 0.137 ms at 0.25 and 0.202 ms at 1.0. The effect is off in `GraphicsQuality::Low`.

Near the center the split is small. The second crop is four times larger and sits right of the middle of the frame.

![A magnified crop of the nebula with a few white star pixels: clean on the left, with thin red and blue fringes and fine noise on the right](/img/blog/2026-12-17-lens-effects-vignette-grain-3.webp)

The stars here only get a thin red and blue edge, and the right half also shows the grain across the flat nebula.

## How does film grain work in Space3d?

`FilmGrain` is value noise in the encoded sRGB space, one value shared by the three channels, in cells of `size` pixels at 1080p. The cell size scales with the target's height and is at least one pixel. The amplitude is `intensity` (0.05 in the example), fading in the highlights with `luminance_response`: 1 means no grain on white.

The grain is seeded. With `animated` grain the pattern is `pcg(seed ^ Time::frame)`, a new pattern each frame but the same one for the same frame, so rendering an image twice gives identical output and capture replays repeat it. Still grain, `animated: false`, always uses `seed`, which the guide recommends for golden images. That is the property the [golden screenshot post](/blog/deterministic-simulation-and-golden-screenshot-tests/) relies on, and why the frames on this page are reproducible.

In the guide's frame order, the composite does the scene sampling with chromatic aberration, then exposure, bloom, vignette, white balance, saturation and contrast, the HDR hook, the tonemapper, lift/gamma/gain and the LUT, the LDR hook, and finally the last pass: grain, dither, output encoding. If FXAA is on, grain and dither still come after it, so [FXAA](/blog/fxaa-anti-aliasing-rust-game-engine/) does not smear the grain. The [frame guide](/docs/graphics/frame/) describes the stages around it, and the [color grading post](/blog/color-grading-3d-lut-rust-game-engine/) covers the grading step in the middle.

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine in motion, and the [SpaceCorps game blog](https://play.spacecorps.tech/blog/) follows the game built on it. The engine renders through [wgpu](https://wgpu.rs), so these passes run on Metal, Vulkan, DX12 and in the browser.

## Questions developers ask

### Are these effects on by default?

No. The guide says the display-space effects are opt-in, unlike bloom, which is on by default. You enable each one explicitly, as the example does.

### Does grain make golden screenshot tests flaky?

Not if you set the seed rule right. The pattern is deterministic: animated grain depends on the seed and the frame number, and still grain depends on the seed alone. For goldens the guide says to use still grain.

### Can I use them on a split screen?

Yes. The chromatic aberration taps are bilinear and clamped to the rect, and the vignette is computed relative to the rect and its center, so each post group gets its own effect. The [graphics docs](/docs/graphics/) describe post groups.

## Try it

Clone the engine from [GitHub](https://github.com/SpaceCorps/Space3d), run `cargo run -p post_processing --release` and press `4`, `5` and `6` to see each effect live. Capture your own frame headless with:

```bash
SPACE3D_HEADLESS=1920x1080 SPACE3D_POST_EFFECTS=4,5,6 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=60 cargo run -p post_processing --release
```

The references are the [post-processing guide](/docs/graphics/post/), the [performance guide](/docs/performance/) and the [screen distortion post](/blog/screen-space-distortion-rust-shockwave-heat-haze/), which shares the aberration taps; the engine is written in [Rust](https://www.rust-lang.org).
