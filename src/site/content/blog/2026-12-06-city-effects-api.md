---
title: Fog, SSAO and SSR API in a Rust Renderer: PostProcess Guide
description: Enable height fog, SSAO and screen-space reflections on one Space3d camera: the PostProcess builders, defaults, pass order and limits, shown on a wet street.
date: 2026-12-06
slug: fog-ssao-ssr-api-rust-renderer-postprocess
tags: [daily, rendering, post-processing, examples]
image: /img/blog/2026-12-06-city-effects-api.webp
image_width: 1280
image_height: 720
alt: A wet street between two rows of checkered buildings with glowing lamps, a red box and a metal sphere, with haze fog, ambient occlusion and reflections on the asphalt, from the Space3d city_effects example
---

Fog, ambient occlusion and reflections are the three effects that make a flat scene read as a place, and in Space3d they are three opt-in fields of one component. The `city_effects` example renders a small wet street twice over: once with every effect off, once with fog, SSAO and SSR together, which is the picture above. This post is the API tour: the builders, the defaults, the order the passes run in and what stops them from working.

It complements the [city_demo post](/blog/city-demo-fog-ssao-ssr/), which tells the story of adding these effects to a procedural city. Here the focus is how you use them in your own scene. The numbers and names below come from the engine's [city effects API page](/docs/graphics/city-effects-api/) and the example's source.

## How do I add fog, SSAO and SSR to a camera?

All three live on the camera's `PostProcess` component, next to bloom and vignette. The defaults are all `enabled: false`, and a camera that leaves them there renders pixel-identical to before. The builders chain:

```rust
use space3d_render::{Fog, Ssao, Ssr, PostProcess, GraphicsQuality};

let post = PostProcess::default()
    .with_fog(Fog::city_haze())          // or Fog { enabled: true, ..Fog::default() }
    .with_ssao(Ssao::on())               // Ssao::default() is disabled
    .with_ssr(Ssr::on());                // Ssr::default() is disabled
```

There are matching `without_fog`, `without_ssao` and `without_ssr` calls, and `PostProcess::screen_effects()` tells you whether any of the three is on. The example in [`city_effects.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-render/examples/city_effects.rs) builds five variants of the same camera and swaps the component between renders:

```rust
let fog = Fog::city_haze().with_density(0.012).with_height(0.0, 0.06);
let variants = [
    ("base", PostProcess::default()),
    ("fog", PostProcess::default().with_fog(fog)),
    ("ssao", PostProcess::default().with_ssao(Ssao::on().with_radius(1.5))),
    ("ssr", PostProcess::default().with_ssr(Ssr::on())),
    ("all", PostProcess::default()
        .with_fog(fog)
        .with_ssao(Ssao::on().with_radius(1.5))
        .with_ssr(Ssr::on())),
];
```

## Why is my fog or SSAO not showing?

Because all three need the scene depth. They run in the HDR post chain, on linear HDR radiance, before bloom and exposure, so they work only in `FrameMode::Hdr` on a camera with a `PostProcess`. In the LDR fallback and in Direct mode they are disabled, with a warning logged once. The [frame guide](/docs/graphics/frame/) explains those modes and the [post-processing guide](/docs/graphics/post/) the rest of the chain. SSR has one more requirement: it needs `GraphicsCaps::read_only_depth`, which GL and WebGL2 do not have, so it is off there. The web story is in [every example now runs in your browser](/blog/examples-run-in-your-browser/).

![The same wet street with no fog, SSAO or SSR: flat checkered facades and a dull asphalt without reflections](/img/blog/2026-12-06-city-effects-api-2.webp)

The picture above is the `base` variant. Compare the asphalt and the distance: the next sections say what changes.

## What does the fog actually compute?

An exponential height fog with distance falloff and optional sun in-scatter. The optical depth along the view ray uses a density of `density * exp(-height_falloff * (y - base_height))`, integrated analytically, with transmittance `T = exp(-tau)` and `opacity = min(1 - T, max_opacity)`. The result is `mix(scene, fog_color, opacity)`. Some defaults worth knowing:

- `density` 0.004 per world unit at `base_height` 0, `height_falloff` 0.05 (0 means uniform fog).
- `color` linear (0.60, 0.70, 0.82), `max_opacity` 1.0, `start_distance` 0.0.
- `sun_intensity` 0.0, so there is no sun in-scatter until you set it; `Fog::city_haze()` uses 0.6.
- `sky_amount` 1.0 and `sky_falloff` 3.0 fog the sky pixels toward the horizon.

Fog is applied last, so fogged distance hides SSR and SSAO as it should. Pair it with `Skybox::with_ground(color, blend_height)`, set to the fog colour times the sky's brightness, and a fogged ground plane meets the sky with no seam. All of it is Y-up.

## How does SSAO work here?

It is GTAO-style, at half resolution by default, with a bilateral blur. It reads the resolved scene depth and reconstructs view-space normals from it; the blurred occlusion multiplies the HDR scene colour, ambient and direct alike, scaled by `mix(1, ao, intensity)`. A forward renderer has no separate ambient buffer, which is why the effect is described this way rather than as ambient-only.

Defaults: `radius` 1.0 world unit, `intensity` 1.0, `power` 1.5, `bias` 0.05, `max_distance` 150, `slices` 2, `steps` 6 and `blur_radius` 3. The example widens the radius to 1.5 with `Ssao::on().with_radius(1.5)`. The effect is [ambient occlusion](https://en.wikipedia.org/wiki/Ambient_occlusion) computed in [screen space](https://en.wikipedia.org/wiki/Screen_space_ambient_occlusion), so it only knows what is on screen. For buildings, the example also bakes a darker vertex colour toward street level, which the docs confirm multiplies the diffuse and its ambient and image-based light.

## How do the reflections work, and what are the limits?

SSR marches a ray in view space against the scene depth with a thickness test and a binary refinement, and the hit colour is the scene colour of the same frame. The renderer writes a small `Rgba8Unorm` G-buffer (octahedral normal, roughness, F0) only for cameras with `ssr.enabled`, with an extra depth-tested pass over the opaque draws. Strength is Fresnel (Schlick, from the material F0) times a roughness fade times an edge fade; a miss leaves the pixel with the existing image-based specular reflection. See [screen-space reflection](https://en.wikipedia.org/wiki/Screen_space_reflection) for the general technique.

For a wet street the second round of the API adds `roughness_blur` (1.0), `stretch` (3.0, which smears lights into glare streaks), `hdr_boost` (1.0) and `denoise` (2 taps each side). Hit radiance is clamped at 64 before averaging to avoid fireflies. The documented limitation: alpha-blended glass is not supported, because the G-buffer and depth belong to the opaque surface behind it. Model glass as an opaque smooth dark metal, as the example does with `with_metallic_roughness(0.9, 0.04)` for its slab.

![Screen-space reflections only: lamp bulbs, a red box and a metal sphere mirrored in the dark smooth asphalt](/img/blog/2026-12-06-city-effects-api-3.webp)

## What do they cost in memory?

The docs state it at 1080p: fog needs no extra textures; SSAO needs a half-resolution R8 pair of 0.5 MB each; SSR adds an Rgba8 G-buffer of 8 MB and two Rgba16F reflection targets of 33 MB each, which are pooled and shared with other post users. The docs also note GPU times from an RTX-class adapter in a debug build, and say plainly that an easy scene's numbers scale with pixel count and, for SSR, with ray length and roughness, so measure on your own target: the example prints `GpuTimings` per pass when the device has timestamp queries. The related [performance guide](/docs/performance/) covers how to read those.

## How does quality tiering interact?

`GraphicsQuality::post(base)` and `post_for` fold the effects into the tier: this is the same selection that the [graphics showcase post](/blog/graphics-showcase-300-ships-100k-particles-rust/) uses. If your device has hardware ray queries, the [ray tracing post](/blog/hardware-ray-tracing-rust-wgpu-shadows-reflections-ao/) shows how `RayTracing` supersedes SSR and SSAO per camera, with these as the fallback. Keep `Bloom::threshold` above the fog-lit sky value, or the horizon haze will bloom, as the docs warn, and see the [post-processing post](/blog/post-processing-bloom-agx-film-grain-rust/) for bloom and the tonemappers.

![Haze fog only: the distant buildings and sky fade into a light blue haze while the near facades stay clear](/img/blog/2026-12-06-city-effects-api-4.webp)

## Run it and capture it

```text
cargo run -p space3d-render --example city_effects -- out_dir 1280 720
```

It writes `base.png`, `fog.png`, `ssao.png`, `ssr.png` and `all.png` into `out_dir`, and prints the pass counts per variant (`render_passes`, `screen_fx_passes`, `target_bytes`) from `RenderStats`. The renderer runs headless with `RenderPlugin::headless(width, height)`, the same path the [golden screenshot tests](/blog/deterministic-simulation-and-golden-screenshot-tests/) use.

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the effects in motion, and the [SpaceCorps blog](https://play.spacecorps.tech/blog/) covers the game that uses them. For the underlying graphics API, [wgpu](https://wgpu.rs) is the library under the renderer, and [distance fog](https://en.wikipedia.org/wiki/Distance_fog) has the background on the first effect.

## Questions developers ask

### Can I use these on a web build?

Fog and SSAO need HDR mode and scene depth; SSR also needs read-only depth, which GL and WebGL2 do not have. On the LDR fallback all three are disabled, with one warning.

### In what order do the passes run?

SSR, then SSAO, then fog, on linear HDR before bloom and exposure. This is why fogged distance hides the other two.

### Do these cost anything when they are off?

No: a camera whose `PostProcess` keeps the defaults renders pixel-identical to before, and the extra G-buffer is written only for cameras with `ssr.enabled`.

## Try it

Space3d is open source. Read [`city_effects.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-render/examples/city_effects.rs), the [city effects API page](/docs/graphics/city-effects-api/) and the [post-processing guide](/docs/graphics/post/), and open an issue on [GitHub](https://github.com/SpaceCorps/Space3d) if a camera setting does not behave as documented.
