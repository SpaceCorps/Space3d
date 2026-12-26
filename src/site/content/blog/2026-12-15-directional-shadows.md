---
title: Directional Shadows in a Rust Game Engine
description: How the Space3d pbr_showcase example casts the sun's shadow in Rust: one DirectionalShadow component, a top-down fit, a filter, and an S key that removes it.
date: 2026-12-15
slug: directional-shadows-rust-game-engine
tags: [daily, rendering, shadows, examples]
image: /img/blog/2026-12-15-directional-shadows.webp
image_width: 1920
image_height: 1080
alt: Three riveted grey test ships over an asteroid field in the Space3d pbr_showcase example, with long black sun shadows on the rocks and the ground
---

Directional shadows in a Rust game engine come down to one component: a `DirectionalShadow` placed next to the sun's `DirectionalLight`. The picture above is a frame from the [`pbr_showcase` example](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/pbr_showcase/src/main.rs) in Space3d, rendered headless by the engine itself. The sun is the only light that casts, and its shadows fall on asteroids and a rocky ground below three test ships.

This post follows that shadow from the component to the pixels: how the sun is set up, how the shadow map is fitted to a top-down camera, what the filter and biases do, which materials cast, and what the same frame looks like with the shadow removed. The [PBR post](/blog/pbr-materials-shadows-rust-game-engine/) covers the whole scene and the [skybox post](/blog/skybox-image-based-lighting-rust-game-engine/) covers the sky; this one stays with the sun.

## How do you add a shadow-casting sun?

The example spawns one entity with a transform that looks along the light, a `DirectionalLight`, and the shadow. The sun's `Transform` and its `DirectionalLight` are ordinary engine components; the shadow is the extra one.

```rust
let sun = ctx.world.spawn((
    Name("sun".into()),
    Transform::IDENTITY.looking_at(Vec3::new(-0.55, -0.75, -0.4), Vec3::Y),
    DirectionalLight {
        color: Vec3::new(1.0, 0.95, 0.88),
        intensity: 2.8,
    },
    sun_shadow(web),
));
```

The [materials guide](/docs/graphics/materials/) states the rule: one directional light casts, the one that carries a `DirectionalShadow`. With several, the lowest entity casts and a warning is logged once. Only that light is shadowed; the other lights, the ambient light and the image-based light are not.

## How is the shadow map fitted to the camera?

The shadow is a depth texture drawn from the light before the camera views. A fixed map over a whole world would waste almost all of its texels, so the engine refits it every frame. The example does it in one small function:

```rust
fn sun_shadow(web: bool) -> DirectionalShadow {
    DirectionalShadow::new()
        .with_map_size(if web { 1024 } else { 2048 })
        .with_fit(ShadowFit::top_down(0.0, 8.0, 200.0))
}
```

`ShadowFit::top_down(plane_y, half_thickness, max_distance)` is the fit for a camera that looks down at a playfield, like this one at `(0, 26, 12)`. It covers the camera's view of the slab `|y - 0| <= 8`, up to 200 units, so the map is just over the footprint of what you see, whatever the far plane is. The docs list the other fits: `ShadowFit::Camera` for a frustum fit, and `ShadowFit::Bounds(aabb)` for a fixed box such as an arena or a preview.

The map size is 2048 on desktop and 1024 on the web, matching the docs' advice. The map's center snaps to whole texels and its size changes in steps, so panning does not make the edges shimmer. Receivers outside the map are lit, and shadows fade out over its outer 10 percent. For the technique in general, see [shadow mapping](https://en.wikipedia.org/wiki/Shadow_mapping) on Wikipedia.

## What do the filter and the biases do?

The example keeps the defaults, which the docs list. `ShadowFilter` is `Hard`, `Pcf4`, `Pcf9` (the default) or `Pcf16`, smooth kernels built from bilinear comparisons. A wider kernel gives a softer edge, and the texel size sets the scale: a 1024 map with `Pcf9` looks like a 2048 map with `Pcf16`. The filter is a pipeline constant, so it costs only what it uses.

The three biases are set with `with_bias(depth, normal, slope)`. `depth_bias` defaults to 0.02 world units, `normal_bias` to 1.0 texel and `slope_bias` to 1.5. The guide's advice is to raise `slope_bias` for acne on steep surfaces and to lower the depth and normal biases when a thin caster detaches from its shadow, a defect known as peter-panning. `strength` scales the shadow, and 0 skips the depth pass entirely.

## Which materials cast and which receive?

The scene mixes opaque hulls, an alpha-blended shield, additive beacons, haze and an alpha-masked solar grate, and the shadow treats each differently through `Material::shadows`, whose default `ShadowMode::Auto` follows three rules from the docs:

- Lit opaque and alpha-masked materials cast and receive. A masked material casts its cut-out shape, which is why the example includes a grate.
- Lit transparent materials receive shadows but cast none. The blue shield around the lead ship is one: it does not darken the ground.
- Unlit materials neither cast nor receive: sky quads, glows and particles.

`CastAndReceive`, `CastOnly`, `ReceiveOnly` and `None` override that. The example's source comment says the same thing at the point where it builds the shield: transparent materials receive shadows but cast none.

## What does the frame look like without the shadow?

The example reads `SPACE3D_PBR_OFF` at startup, a comma-separated list of `shadow` and `env`. The first image in this post has the environment light off (`SPACE3D_PBR_OFF=env`) so the shadow stands out. This one switches the shadow off as well, so only the sun, the ambient term and nothing else lights the ships:

![The pbr_showcase scene with both the sun shadow and the environment light off: ships and rocks lit on their sun side, with no cast shadows on the ground](/img/blog/2026-12-15-directional-shadows-2.webp)

Rocks and hulls keep their sun-facing sides, but nothing falls on the ground and the objects float. Now the opposite: shadow off, environment light on.

![The pbr_showcase scene with the sun shadow off and the nebula environment light on, soft fill on the ships and no cast shadows](/img/blog/2026-12-15-directional-shadows-3.webp)

The environment's fill makes the ships look less flat, but without a cast shadow the depth cue is still missing. In the running example, `S` toggles the shadow by inserting or removing the component on the sun, and `E` toggles the environment light.

## What does it cost?

The docs publish numbers for a gate called `shadow_map_gate`: a 2048 map with 100,000 instanced casters measured 0.276 ms on the `shadow` GPU scope on the best draw path, against a 0.30 ms budget. One 2048 map adds 0.024 ms of GPU time in the performance guide's frame table. On the CPU the docs list +0.40 ms on `CpuDirect` and +0.10 ms on the best path, `GpuMultiDraw`. Treat those as the docs' measurements on their hardware, not as a promise for yours. The [frame budget post](/blog/frame-budget-in-space3d/) shows how to read your own, and the [quality tiers post](/blog/graphics-quality-tiers-rust-low-medium-high-ultra/) lists the shadow map and filter each tier uses: 1024 with `Pcf4` on low, 2048 with `Pcf9` on medium.

## Run it and capture the frame

```text
cargo run -p pbr_showcase --release
SPACE3D_PBR_OFF=shadow,env cargo run -p pbr_showcase --release
SPACE3D_PBR_OFF=env SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=150 cargo run -p pbr_showcase --release --features space3d/test
```

The first command opens the window, the second starts without shadow and environment light, and the third writes the hero frame of this post without opening a window. The [headless rendering post](/blog/headless-rendering-rust-render-to-png/) explains the capture plugin.

## Questions developers ask

### Do I need a shadow for every light?

No. One `DirectionalLight` casts, the one with the `DirectionalShadow`. Point lights and the environment light are not shadowed. That is a deliberate limit of the current renderer, so plan the sun as the key light and the others as fill.

### Does it work in the browser?

Yes. The feature table in the [graphics guide](/docs/graphics/) lists the directional shadow on all four paths, with CPU culling on the plain direct path, and the docs state that the shadow is pixel for pixel the same on every draw path and under the WebGL2 downlevel override. The example uses a 1024 map on the web. See the [browser post](/blog/rust-game-in-the-browser-wasm-webgpu-webgl2/).

### What if I see acne or detached shadows?

Adjust the biases described above: `slope_bias` up for acne, the depth and normal biases down for peter-panning.

## Watch it

Victor Gordan's [OpenGL Tutorial 25, Shadow Maps (Directional Lights)](https://www.youtube.com/watch?v=9g-4aJhCnyY) explains the depth pass and the comparison in general terms; the engine adds the fit, the filter and the culling on top. The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine in motion, and the [SpaceCorps game blog](https://play.spacecorps.tech/blog/) follows the game built on it. The renderer talks to the GPU through [wgpu](https://wgpu.rs).

## Try it

Clone the engine from [GitHub](https://github.com/SpaceCorps/Space3d), run `pbr_showcase` and press `S` to remove the sun's shadow and put it back. The references are the [graphics docs](/docs/graphics/), the [materials guide](/docs/graphics/materials/), the [performance guide](/docs/performance/) and [getting started](/docs/getting-started/). The storybook has a story, Engine/Lights/Directional Shadow, with knobs for map size, filter, fit and biases; the [storybook post](/blog/storybook-stories-rust-game-engine/) explains how to run it.
