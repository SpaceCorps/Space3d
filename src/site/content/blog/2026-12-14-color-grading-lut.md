---
title: Color Grading with a 3D LUT in a Rust Game Engine
description: How the Space3d post_processing example grades a scene in Rust: ColorGrading for temperature, saturation and contrast, plus a ColorLut from a .cube file.
date: 2026-12-14
slug: color-grading-3d-lut-rust-game-engine
tags: [daily, rendering, post-processing, color-grading, examples]
image: /img/blog/2026-12-14-color-grading-lut.webp
image_width: 1920
image_height: 1080
alt: Four grey ships, a copper planet, laser bolts and a purple nebula in the Space3d post_processing example with a teal and orange color grade and bloom
---

Color grading in a Rust game engine means one component field on the camera, and a 3D LUT is the part that lets an artist's grade travel from an image editor into the game. The picture above is a frame from the [`post_processing` example](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/post_processing/src/main.rs) in Space3d, rendered headless by the engine itself, with bloom and a teal and orange color grade switched on.

This post shows the grading code from that example: the `ColorGrading` values, a look-up table the example generates in Rust, how both are turned on and off for a capture, and what the grade does to the same frame.

## What is color grading in a real-time engine?

[Color grading](https://en.wikipedia.org/wiki/Color_grading) changes the colors of a finished image to set a mood. In Space3d it is part of the `PostProcess` component on a camera, and the [post-processing guide](/docs/graphics/post/) places it inside the composite pass: grading is fused into the composite, adds no extra pass, and costs nothing while it is neutral.

The steps run in a fixed order. White balance (`temperature` and `tint`), `saturation` and `contrast` work in linear HDR before the [tonemapper](https://en.wikipedia.org/wiki/Tone_mapping). After it, `gain`, `lift` and `gamma` work on display colors, and the 3D LUT comes last, blended by a `contribution` factor. The earlier [post-processing post](/blog/post-processing-bloom-agx-film-grain-rust/) covers the rest of the stack: bloom, auto exposure, grain and distortion.

## How does the example grade the frame?

The grading code is a few lines in the example's `Effects::post` function:

```rust
if grading {
    p.color_grading = ColorGrading {
        temperature: 0.15,
        saturation: 1.15,
        contrast: 1.1,
        lut: self.lut.map(|t| ColorLut {
            contribution: 0.7,
            ..ColorLut::new(t, 17)
        }),
        ..ColorGrading::default()
    };
}
```

`temperature: 0.15` moves the white point warmer, `saturation: 1.15` adds color and `contrast: 1.1` pivots around middle grey. The LUT is optional (`self.lut` is an `Option`), and it only contributes 70 percent, so the grade is a tint over the scene rather than a replacement. `ColorLut::new(t, 17)` says the strip texture `t` was made for a 17 by 17 by 17 table. The docs list the valid `.cube` sizes as 2 to 64.

## What is a 3D LUT?

A [3D lookup table](https://en.wikipedia.org/wiki/3D_lookup_table) maps every input color to an output color. Instead of a formula, you store the answers on a grid and interpolate between them. In Space3d a `ColorLut` is a strip texture of size N² by N: blue slice `b` sits at x from `b·N` to `(b+1)·N`, red runs along x inside the slice and green along y. The composite indexes the strip with the encoded display color and blends two bilinear taps between neighbouring blue slices. A general introduction is the [Introduction to LUTs](https://www.youtube.com/watch?v=aN9jcVPSi8s) tutorial.

You can get a strip in three ways, according to the docs: `ColorLut::identity(n)` gives a neutral strip you export, grade in an image editor and load back; `ColorLut::from_cube(text)` parses Adobe and Resolve `.cube` files; or you build one yourself.

## Where does the example's LUT come from?

It writes its own `.cube` text. `teal_orange_cube(17)` loops over every blue, green and red step, computes the luma of the color, tints it from teal in the shadows toward orange in the highlights, and mixes 35 percent of that tint into the original:

```rust
fn teal_orange_cube(n: u32) -> String {
    let mut s = format!("TITLE \"teal orange\"\nLUT_3D_SIZE {n}\n");
    let last = (n - 1) as f32;
    for b in 0..n {
        for g in 0..n {
            for r in 0..n {
                let c = Vec3::new(r as f32, g as f32, b as f32) / last;
                let luma = c.dot(Vec3::new(0.2126, 0.7152, 0.0722));
                let tint = Vec3::new(0.0, 0.5, 0.55).lerp(Vec3::new(1.0, 0.62, 0.3), luma);
                let o = c.lerp(tint * (luma * 1.6), 0.35).clamp(Vec3::ZERO, Vec3::ONE);
                s += &format!("{} {} {}\n", o.x, o.y, o.z);
            }
        }
    }
    s
}
```

At startup the example feeds that text to `ColorLut::from_cube(&teal_orange_cube(17))` and uploads the resulting strip with `assets.add_texture(strip)`. Generating the file in code keeps the example self-contained, and the same path works for a file exported from DaVinci Resolve or Photoshop: read the text, call `from_cube`, upload the strip. A 1D LUT is rejected with a parse error.

## Before and after

The comparison below is the same frame with bloom only. Grading is off, so none of the temperature, saturation or LUT shifts apply.

![The post_processing example with only bloom enabled and no color grading](/img/blog/2026-12-14-color-grading-lut-2.webp)

Compare it with the first image: that one adds the warm temperature, the extra saturation, the extra contrast and the teal and orange LUT. The example can also stack effects. The next frame turns on bloom, auto exposure, vignette and the grade together:

![The post_processing example with bloom, auto exposure, vignette and color grading enabled together](/img/blog/2026-12-14-color-grading-lut-3.webp)

Because the grading is in the composite and the effects are separate bits, you can combine them freely. The `G` key prints GPU timings once a second with the active effects, so you can see what each combination costs on your own hardware.

## Run it and capture the frames

```text
cargo run -p post_processing --release
SPACE3D_POST_EFFECTS=1,7 SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=graded.png SPACE3D_SCREENSHOT_AT_FRAME=60 cargo run -p post_processing --release --features space3d/test
```

In the window, the keys `1` to `9` toggle bloom, auto exposure, FXAA, vignette, chromatic aberration, grain, color grading, distortion and dither, and `T` cycles the tonemapper. `SPACE3D_POST_EFFECTS` takes the same digits as a list (`1,7` is bloom plus grading, `none` starts with everything off) and `SPACE3D_POST_TONEMAPPER=<n>` picks the tonemapper. The [headless rendering post](/blog/headless-rendering-rust-render-to-png/) explains the capture variables.

## Questions developers ask

### Does color grading cost an extra render pass?

No. The guide says grading is fused into the composite and costs nothing while neutral, because each part has its own effect bit. The white balance and saturation are folded into one 3 by 3 matrix built on the CPU. See the [performance guide](/docs/performance/) for the budgets around the whole frame.

### Should I grade before or after the tonemapper?

Both exist. Temperature, tint, saturation and contrast act in linear HDR before it; lift, gamma, gain and the LUT act on the tonemapped display color after it. A `.cube` file exported from a grading tool is display-referred, so it belongs in the LUT slot and not before the tonemapper.

### Can I write my own grade in a shader?

Yes. `ColorGrading::shader` takes a WGSL hook, and the guide's example is a night-vision look with scanlines. A hook that fails to compile falls back to the plain grade. The [custom render nodes post](/blog/custom-render-nodes-rust-wgpu-depth-tint/) covers the other extension point, for passes in the frame.

## Watch it

The [Introduction to LUTs](https://www.youtube.com/watch?v=aN9jcVPSi8s) tutorial and [What are LUTs](https://www.youtube.com/watch?v=KsR-uQH5TiY) explain look-up tables from the editing side. The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine in motion, and the [SpaceCorps game blog](https://play.spacecorps.tech/blog/) follows the game built on it. The renderer talks to the GPU through [wgpu](https://wgpu.rs).

## Try it

Clone the engine from [GitHub](https://github.com/SpaceCorps/Space3d), run `post_processing` and press `7` to toggle the grade. The details are in the [graphics docs](/docs/graphics/), the [post-processing guide](/docs/graphics/post/) and [getting started](/docs/getting-started/).
