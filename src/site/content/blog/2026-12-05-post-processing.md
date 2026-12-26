---
title: Post-Processing in Rust: Bloom, AgX and Film Grain
description: A post-processing stack in Rust with Space3d: bloom, auto exposure, FXAA, vignette, chromatic aberration, 3D LUT grading and distortion under any tonemapper.
date: 2026-12-05
slug: post-processing-bloom-agx-film-grain-rust
tags: [daily, rendering, post-processing, examples]
image: /img/blog/2026-12-05-post-processing.webp
image_width: 1920
image_height: 1080
alt: A purple nebula with white stars, an orange planet and three small grey fighters with red and green laser bolts and an expanding shockwave ring, rendered with bloom, vignette, chromatic aberration and AgX tonemapping in the Space3d post_processing example
---

A post-processing stack in Rust is a handful of settings on one component. The picture above is a frame from the `post_processing` example, rendered headless by Space3d itself: a purple nebula, an orange planet, three small fighters with laser bolts, and a faint shockwave ring, with bloom, auto exposure, FXAA, vignette, chromatic aberration, color grading, distortion and dither all switched on under the AgX tonemapper.

This post explains what each effect does in that frame, how the example builds its `PostProcess` from nine toggles, and how to compare the same scene with every effect off.

## What is post-processing, and where does it run?

Post effects run in a camera's post group after its scene has been drawn, in exposed HDR units, and end in one composite pass that writes the display target. The [post-processing guide](/docs/graphics/post/) gives the order: distortion pass, auto-exposure metering and the bloom chain, then the composite (exposure, bloom, vignette, grading, tonemapper, LUT) and a last pass with grain, dither and the output encoding. You turn effects on by inserting a `PostProcess` next to a `Camera3d`, which is exactly what the example does:

```rust
let camera = ctx.world.spawn((
    Transform::from_xyz(0.0, 12.0, 0.0).looking_at(Vec3::ZERO, Vec3::NEG_Z),
    Camera3d::default().with_clear_color(Vec4::new(0.004, 0.005, 0.012, 1.0)),
    effects.post(),
));
```

The whole example is in [`src/examples/post_processing/src/main.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/post_processing/src/main.rs), and the camera looks straight down at the scene, the SpaceCorps view.

## How do you build a PostProcess from toggles?

The example keeps nine booleans, one per key `1` to `9`, and rebuilds the component whenever one changes. This is the core of it:

```rust
let mut p = PostProcess::default().with_tonemapper(TONEMAPPERS[self.tonemapper]);
p.bloom.enabled = bloom;
if ae {
    // A darker key than middle grey suits space: the lit hulls, not the void, set it.
    p = p.with_auto_exposure(AutoExposure::on()).with_exposure(-1.5);
}
if fxaa {
    p = p.with_fxaa(FxaaQuality::Medium);
}
p.vignette = Vignette {
    enabled: vignette,
    intensity: 0.35,
    ..Vignette::default()
};
p = p.with_chromatic_aberration(if ca { 0.25 } else { 0.0 });
```

Film grain is off by default in the example (`0.05` intensity when you press `6`), and the frame in this post has no grain. The keys are `1` bloom, `2` auto exposure, `3` FXAA, `4` vignette, `5` chromatic aberration, `6` film grain, `7` color grading, `8` distortion and `9` dither, and `T` cycles the tonemapper. Press `G` and the example prints the GPU time of each post pass once per second.

## Why does bloom make the lasers glow?

Bloom works on exposed radiance above a threshold: emissive materials, bright lights on shiny surfaces and unlit colors above 1. The lasers and engine nozzles in the example are emissive or unlit, so they bleed light into the dark nebula. Bloom is on by default (`PostProcess::default()` carries `Bloom::glow()`), with an intensity of 0.35, a threshold of 1.0 and a scatter of 0.7. The guide describes the chain as a prefilter, 13-tap downsampling (Jimenez 2014) and a tent upsample, and notes that a small bright source moving over the pixel grid adds the same light at every position, so stars and bolts do not shimmer. The general technique is described in [bloom (shader effect) on Wikipedia](https://en.wikipedia.org/wiki/Bloom_(shader_effect)).

![Post-processing in Rust: the same Space3d nebula scene with every effect off, flat white laser bolts and no star glow](/img/blog/2026-12-05-post-processing-2.webp)

The picture above is the same frame with `SPACE3D_POST_EFFECTS=none`. The lasers are plain white lines and the stars are dots; compare them with the red and green bolts and the glints in the hero image.

## Which tonemapper should a space game use?

It depends on the saturation you need. The [graphics guide](/docs/graphics/) says `AgX` is the default and gentler, `AgXPunchy` with `.with_exposure(0.5)` keeps faction colors, lasers and fire saturated in a dark space scene, `KhronosPbrNeutral` keeps base colors but its toe crushes dim saturated ones, and `AcesFitted` and `Reinhard` are there too. The example cycles through five in this order: `AgX`, `AcesFitted`, `KhronosPbrNeutral`, `Reinhard` and `None`. Tonemapping maps HDR values to a displayable range, as [tone mapping on Wikipedia](https://en.wikipedia.org/wiki/Tone_mapping) explains.

![The Space3d post-processing scene with the Khronos PBR Neutral tonemapper: brighter orange planet and more saturated nebula](/img/blog/2026-12-05-post-processing-3.webp)

This frame uses `KhronosPbrNeutral` (`SPACE3D_POST_TONEMAPPER=2`) with the other effects on: the planet is a warmer orange and the nebula more saturated than under AgX in the hero.

## What do FXAA, vignette, chromatic aberration and grain add?

- **FXAA** is FXAA 3.11 after tonemapping, selected with `FxaaQuality`. The example uses `Medium`. Background: [FXAA on Wikipedia](https://en.wikipedia.org/wiki/Fast_approximate_anti-aliasing).
- **Vignette** darkens the corners; the example uses an intensity of 0.35.
- **Chromatic aberration** splits the color channels toward the edges; the example uses 0.25, which is why the stars at the edges of the hero have colored fringes. See [chromatic aberration](https://en.wikipedia.org/wiki/Chromatic_aberration).
- **Film grain** adds noise as the last step, after FXAA so the anti-aliasing never smears it. See [film grain](https://en.wikipedia.org/wiki/Film_grain).
- **Color grading** uses temperature 0.15, saturation 1.15, contrast 1.1 and a 17-point 3D LUT (built in the example) at 0.7 contribution.
- **Distortion** bends the image under writers: the example has a shockwave ring that grows from a point and a heat-haze strip behind each engine, drawn with `DistortionMaterial`.

## What does post-processing cost?

The guide has a cost section for every effect and a GPU timing scope per pass: the example reads `post.exposure`, `post.bloom`, `post.composite`, `post.fxaa` and `distortion` when you press `G`. In the headless run the example prints the active effects, the number of post passes and the memory used by the render targets once per second. The distortion pass exists only while something draws into the distortion buffer, so the effect is free when nothing writes.

For a scene where post sits under a heavier load, see [fog, SSAO and screen-space reflections in city_demo](/blog/city-demo-fog-ssao-ssr/), and for how the effects pair with particles, the [particle effects post](/blog/particle-effects-rust-space-battle/). Lighting and materials are in the [PBR post](/blog/pbr-materials-shadows-rust-game-engine/).

## Run it and capture the frame

```text
cargo run -p post_processing --release
```

Headless, the example renders 30 frames, writes the PNG and exits. This is how the images in this post were made:

```text
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=post.png cargo run -p post_processing --release --features space3d/test
SPACE3D_POST_EFFECTS=none SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=post-off.png \
  cargo run -p post_processing --release --features space3d/test
```

`SPACE3D_POST_EFFECTS` takes `none` or a comma list of the key digits (`1,4,7`), and `SPACE3D_POST_TONEMAPPER` takes the index of the tonemapper.

## Watch it

Victor Gordan's [OpenGL tutorial on bloom](https://www.youtube.com/watch?v=um9iCPUGyU4) walks through the same threshold, blur and composite idea in code, and the [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine running. The game that uses this engine has its own [blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### Does post-processing work in the browser?

Yes, as far as the bloom chain goes: every pass is a full-screen triangle with explicit-LOD sampling only, which the guide calls portable to WebGL2. See the [examples that run in your browser](/blog/examples-run-in-your-browser/).

### Can I use my own color grade?

Yes. `ColorGrading` takes a `ColorLut` (a 3D LUT texture with a size and a contribution), and the guide also describes WGSL hooks for HDR and LDR stages. The example builds a 17-point LUT in code.

### Can I capture post-processed frames in tests?

Yes. The headless capture used here is the same mechanism the engine uses for golden screenshots, described in [deterministic simulation and golden screenshot tests](/blog/deterministic-simulation-and-golden-screenshot-tests/).

## Try it

Space3d is open source. Read [`src/examples/post_processing`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/post_processing/src/main.rs), the [post-processing guide](/docs/graphics/post/) and the [graphics guide](/docs/graphics/), see the [wgpu project](https://wgpu.rs) the renderer is built on, and open an issue on [GitHub](https://github.com/SpaceCorps/Space3d) if an effect misbehaves.
