---
title: Volumetric light shafts in Rust: a WGSL ray march
description: Volumetric light shafts in Rust and WGSL: a render node marches each pixel ray against the sun shadow map, with a canopy fallback and a quality-tier step count.
date: 2026-12-25
slug: volumetric-light-shafts-in-space3d
tags: [daily, rendering, lighting, wgsl, examples]
image: /img/blog/2026-12-25-volumetric-light-shafts.webp
image_width: 1920
image_height: 1080
alt: Shafts of sunlight falling through jungle haze onto a ruined plaza and a stepped temple, rendered by the Space3d jungle_shooter example
---

Volumetric light shafts are the beams you see when sunlight passes through humid air and something blocks part of it. The picture above is the plaza of [`jungle_shooter`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/main.rs), an example of the [Space3d](https://github.com/SpaceCorps/Space3d) engine in Rust, rendered headless. The beams come from one file of about 200 lines, [`volumetric.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/volumetric.rs), and this post reads it from top to bottom.

If you want the rest of the scene first, the [OVERGROWTH post](/blog/procedural-jungle-shooter-rust-engine-overgrowth/) covers the plants, enemies and browser build. Here the subject is only the light.

## How do volumetric light shafts work?

The technique is a [ray march](https://en.wikipedia.org/wiki/Ray_marching). For every pixel, the shader walks from the camera toward whatever the pixel shows. At each step it asks two questions: how thick is the air here, and does the sun reach this point. The answers are added up, and the result is light scattered toward the eye. The effect is also called [crepuscular rays](https://en.wikipedia.org/wiki/Crepuscular_rays) when you see it in the sky, and [volumetric lighting](https://en.wikipedia.org/wiki/Volumetric_lighting) in games.

The second question is answered by the sun's [shadow map](https://en.wikipedia.org/wiki/Shadow_mapping), which the engine already renders for surface shadows. The pictures below are the same viewpoint, first with the shafts above and then with `JUNGLE_SHAFTS=0`. Without them the pillars and the temple keep their shadows, but the air is clear and the shadows stop at surfaces.

![The same jungle plaza with the light shafts switched off, the temple and pillars under a clear sky with no beams in the air, rendered by the Space3d jungle_shooter example](/img/blog/2026-12-25-volumetric-light-shafts-2.webp)

## What does one step of the march look like?

This is the loop, copied from the example:

```wgsl
let dt = reach / f32(steps);
let jitter = fract(52.9829189 * fract(dot(in.pos.xy, vec2<f32>(0.06711056, 0.00583715))));
let drift = vec3<f32>(view.globals.x * 0.35, -view.globals.x * 0.12, view.globals.x * 0.2);
var t = dt * jitter;
var through = 1.0;
var sum = 0.0;
for (var i = 0u; i < steps; i++) {
    let p = view.camera_pos.xyz + dir * t;
    // Thickest near the ground, in slow drifting wisps.
    let height = exp(-max(p.y - 1.0, 0.0) * 0.045);
    let wisp = 0.15 + 1.7 * my_noise((p + drift) * vec3<f32>(0.11, 0.2, 0.11));
    let density = 0.017 * height * wisp;
    sum += through * density * my_light(p, l) * dt;
    through *= exp(-density * dt);
    t += dt;
}
```

Three details make it look like air and not like a flat overlay. The density falls off with height. A value noise, moved by the game clock in `view.globals.x`, breaks the haze into wisps that drift. And `through` shrinks as the ray travels, so light added far away counts for less. The `jitter` offsets the first sample by a different amount per pixel, which trades visible bands between steps for fine noise. The shader language is [WGSL](https://www.w3.org/TR/WGSL/).

The ray length is the distance to the surface in the depth buffer, capped by `MY_REACH` at 90 m.

## How does it know where the sun is blocked?

`my_light` projects the sample point with `view.shadow_view_proj` and compares its depth with the shadow map using `textureSampleCompareLevel`. A shadow map only covers a limited area around the camera, so the function needs an answer outside it. It uses `my_canopy`: it follows the sun ray up to a height of 32 m and reads two octaves of noise there to decide whether there is a gap in the leaves. Near the edge of the shadow map, past 0.8 of its half-width, the two are blended so there is no visible seam. If there is no shadow map at all, the canopy is used everywhere.

Brightness also depends on the angle. A Henyey-Greenstein phase function with `g = 0.62` makes the air brighter when you look toward the sun, while a constant term keeps the beams visible from the side.

![A large tree trunk with buttress roots and palms in soft haze, with light falling across the forest floor, rendered by the Space3d jungle_shooter example](/img/blog/2026-12-25-volumetric-light-shafts-3.webp)

## How do you add volumetric light shafts to the frame?

The effect is a `RenderNode`, registered by name in the `RenderNodes` resource:

```rust
nodes.insert("jungle/shafts", volumetric::Shafts::default());
```

It declares one slot, `PhaseSlot::new(RenderPhase::Transparent, 50).reading(SceneReads::DEPTH)`. That means it draws in the transparent phase and can sample the scene depth, which is how the march stops at walls. It draws one fullscreen triangle, and its pipeline uses additive blending, so the node only ever adds light. Pipelines are built per `PassTarget` and built ahead in `prewarm`, so a new target does not stall the first frame that uses it. The [frame documentation](https://github.com/SpaceCorps/Space3d/blob/main/src/docs/graphics/frame.md) describes the hooks, and the [custom render nodes post](/blog/custom-render-nodes-rust-wgpu-depth-tint/) walks through a smaller node that tints by depth. The underlying pipeline type is [wgpu's `RenderPipeline`](https://docs.rs/wgpu/latest/wgpu/struct.RenderPipeline.html) from [wgpu](https://wgpu.rs).

## What does it cost, and how do you control it?

The cost follows the number of steps per pixel, and the example ties that to the quality tier in [`main.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/main.rs): 0 steps at Low, so no shafts at all, 20 at Medium, 36 at High and 56 at Ultra. The count travels to the shader in the fourth component of the `ShaderGlobals` value, next to the clock, the wind strength and a shaft strength that `JUNGLE_SHAFTS` scales. The [quality tiers post](/blog/graphics-quality-tiers-rust-low-medium-high-ultra/) explains the tiers, and the [performance guide](/docs/performance/) explains how to measure. Set `JUNGLE_REPORT=1` to print frame rate, GPU time and draw calls on your own machine. This post quotes no timings, because they depend on the GPU.

Run the example, or capture it without a window:

```bash
cargo run -p jungle_shooter --release
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=900 cargo run -p jungle_shooter --release
```

The second command shows the title menu over the scene. The clean views in this post came from the example's own capture mode, `JUNGLE_SHOTS=plaza,jungle` with `SPACE3D_QUALITY=high`. Headless rendering is covered in the [render to PNG post](/blog/headless-rendering-rust-render-to-png/).

## Watch it

The [OVERGROWTH gameplay video](https://space3d.dev/video/overgrowth-gameplay.mp4) shows the jungle and its haze while moving through it, and the [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine at large. You can also [play it in the browser](/play/jungle_shooter/).

## Questions developers ask

### Does this need compute shaders?

No. The node is a fullscreen fragment shader that reads scene depth and the shadow map. It writes no storage buffers or textures.

### Why not a screen-space radial blur instead?

This example marches in world space against the shadow map, so a point can be lit or shadowed by geometry that is not on screen, and the canopy fallback keeps beams outside the map. A screen-space blur only knows what the image contains.

### Can I reuse it outside the jungle?

The node reads the first directional light and the view's depth, so it is a reasonable starting point. You would change the density, the reach and the canopy function, which is specific to a forest with gaps 32 m up.

## Try it

Space3d is open source on [GitHub](https://github.com/SpaceCorps/Space3d). Read [`volumetric.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/volumetric.rs), then the [graphics guide](/docs/graphics/) and [getting started](/docs/getting-started/). The same engine runs the game at [SpaceCorps](https://play.spacecorps.tech/blog/).
