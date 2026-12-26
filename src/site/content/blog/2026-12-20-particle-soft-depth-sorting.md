---
title: Soft particles and sorting in a Rust engine
description: How Space3d fades particles against scene depth and sorts smoke per particle, with the RON render line of the explosion and the particles example in Rust.
date: 2026-12-20
slug: particle-soft-depth-sorting-in-space3d
tags: [daily, particles, depth, sorting, examples]
image: /img/blog/2026-12-20-particle-soft-depth-sorting.webp
image_width: 1920
image_height: 1080
alt: Blue and red ships over a dark background with glowing exhaust trails, a green beam, two red lasers and a grey missile smoke trail
---

Soft particles and per-particle sorting are the two settings that decide whether smoke looks like smoke or like a stack of flat cards. The picture above is a frame of the [`particles` example](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/particles/src/main.rs) from Space3d, rendered headless by the engine: two wings of ships, crossing lasers and a grey missile smoke trail, all drawn by the particle system.

This post explains what soft particles are, how the engine fades sprites where they meet geometry, how `SortMode::ByDistance` orders overlapping smoke, and which built-in effects switch it on. Every fact comes from the example, the built-in effect files and the [particles guide](/docs/graphics/particles/).

## What is a soft particle?

A particle is a camera-facing sprite, a flat quad. Where that quad cuts into a solid object, the depth test makes a hard, straight seam, and the flatness of the sprite shows. A soft particle reads the scene depth behind it and fades out as the gap between the sprite and the surface shrinks, so the seam disappears. The idea is described on the [soft particles](https://en.wikipedia.org/wiki/Soft_particles) page of Wikipedia.

In Space3d the switch is `ParticleSettings::soft_particles`, on by default. The guide says that with it on, the node's Transparent slot reads scene depth, so it draws in the view's SceneRead pass, and a layer's `soft_distance` sets the fade length. With `soft_particles: false` the slot goes into the scene pass: a hard depth test only, and no extra pass.

![Blue and red ships with glowing exhaust ribbons, a green wavering beam and a red laser over a dark background](/img/blog/2026-12-20-particle-soft-depth-sorting-2.webp)

## How does the engine fade against depth on different GPUs?

The fade is not the same operation everywhere, because it depends on whether the GPU API lets a pass read depth while also testing against it. The guide lists four cases:

| pass | how particles test and fade |
|---|---|
| 1x, read-only depth (Metal, Vulkan, DX12, WebGPU) | hardware depth test plus `s3d_soft_fade` |
| MSAA, one view | the frame resolves depth (minimum of samples), then as 1x |
| no read-only depth (WebGL2 / GLES) | no depth attachment: a manual test (`s3d_scene_occluded`) plus the fade |
| MSAA on GL, or several views on one MSAA target | inside the MSAA pass: hardware test only, no fade |

In every mode, particles behind geometry are hidden. Only the fade is lost in the last row. The takeaway for a game that targets the browser is that the look is the same on the main path and degrades to a hard edge in one narrow case, instead of breaking.

## Why does smoke need sorting?

Additive layers, such as sparks and glows, need no order: adding light is commutative. Alpha and premultiplied layers are different, because the result depends on which sprite is drawn last. This is the [painter's algorithm](https://en.wikipedia.org/wiki/Painter%27s_algorithm) problem, and the usual escape, [order-independent transparency](https://en.wikipedia.org/wiki/Order-independent_transparency), is not what the engine does: the guide says weighted-blended OIT stays deferred.

What it does instead has two levels. By default alpha and premultiplied layers draw back to front per emitter (`ByEmitter`), which costs nothing because an emitter's particles come oldest first out of its ring. That fails where emitters interpenetrate: two explosions' smoke clouds drifting into each other, or a core inside a ring. Per-emitter order then draws one whole emitter over the other.

## What does SortMode::ByDistance do?

`SortMode::ByDistance` sorts every particle instead. The layer's emitters draw as one group whose particles each view draws farthest first, by view depth, with ties broken by instance order, so the result is deterministic. The guide splits the work by backend:

- On the CPU backend and for direct draws, the sort runs on the CPU into a per-view copy, rebuilt only when the particles or the views changed.
- On the GPU backend, a [bitonic sort](https://en.wikipedia.org/wiki/Bitonic_sorter) of `(depth, index)` keys runs per view and group in one compute pass, `particles.sort`. The group's capacity is rounded up to a power of two, with a limit of 65 536 keys: larger groups draw unsorted and warn once.
- The dispatch count grows with the group: 1 dispatch up to 512 particles, 3 at 1024, 6 at 2048, 10 at 4096 and 21 at 16 384. A frame whose compacted particles and views did not change sorts nothing.

![A red laser, a green beam and a thin white laser over a dark background, a grey missile trail and a small cloud of brown explosion smoke](/img/blog/2026-12-20-particle-soft-depth-sorting-3.webp)

## Which built-in effects use it?

Three built-ins sort their lingering smoke this way: `EXPLOSION`, `DEBRIS_SPARKS` and `MISSILE_TRAIL`. The fireball of the explosion keeps its age order on purpose, so the freshest, hottest billows stay on top. The effect data is RON, so the choice is one field of a layer's `render`. This is the explosion's dark smoke layer from [`explosion.pfx.ron`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-particles/assets/particles/explosion.pfx.ron), copied as it is:

```ron
// The dark smoke lingers and drifts into other blasts' smoke: sorted per particle, so
// overlapping clouds interleave in depth order (the fireball keeps its age order: the
// freshest, hottest billows on top).
render: (shape: Smoke(breakup: 0.9, hot_core: 0.0), blend: Premultiplied, soft_distance: 8.0, order: -1, sort: ByDistance),
```

The same line shows both topics of this post at once: `soft_distance: 8.0` fades the smoke against geometry and `sort: ByDistance` orders it. The missile trail in `missile_trail.pfx.ron` uses `sort: ByDistance` as well, with the comment that crossing trails interleave their puffs in depth order. The example then calls the effects without knowing any of this:

```rust
ctx.spawn_effect(builtin::MISSILE_TRAIL, EffectSpawn::at(Vec3::ZERO).follow(m));
```

The line is from the example's `fight` system, which launches a missile every 90 ticks from the blue wing's last ship. The explosion comes from `ctx.spawn_effect(builtin::EXPLOSION, EffectSpawn::at(Vec3::ZERO).scale(1.5))`, bound to the `Space` key.

## How is it tested?

The guide points to `tests/sorting.rs`: every checked pixel of 80 overlapping alpha discs seen from both sides shows the nearest one, with 2 of 8883 misordered at the disc rims, where spawn order misorders 4514. The test runs on both backends, and again with 3000 discs (4096 keys) through the global sort steps. Idle frames dispatch and upload nothing. There is also a story, `Engine/Particles/Features/Sorting`, with a core inside a ring, sorted per emitter and per particle, in the [storybook](/docs/storybook/).

## Run it and capture the frame

The example needs only Rust and a GPU. To play it:

```bash
cargo run -p particles --release
```

`Space` drops an explosion at the center, so you can watch two clouds of smoke interleave. To render one frame headless, as this post did (the frame is the 110th):

```bash
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=110 cargo run -p particles --release
```

The [headless capture post](/blog/headless-rendering-rust-render-to-png/) explains the variables, and the [post-processing guide](/docs/graphics/post/) covers the bloom and tonemapping that these frames go through.

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine running. For the wider field, [The Elementary Particles](https://www.youtube.com/watch?v=o7wFPkGmWdI) is a GDC talk on particle effects, and the game the engine was built for keeps a development log on the [SpaceCorps blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### Do soft particles cost extra?

On the main path the layer is read in the SceneRead pass instead of the scene pass, which is the "extra pass" the guide mentions: setting `soft_particles: false` puts the slot back in the scene pass with a hard test only. The guide does not give a separate number for the fade, so measure your own scene with the [performance guide](/docs/performance/) and the [frame budget post](/blog/frame-budget-in-space3d/).

### When should I use ByDistance and when the default?

Use the default for additive layers and for a single emitter whose oldest-first order already is the right order. Use `ByDistance` where different emitters overlap in view: smoke that lingers and drifts into other smoke. The sort is per particle and has a cost, listed above in dispatches, so it is not the default.

### Does it work in the browser?

Yes, on the CPU backend, which is what WebGL2 uses. The depth fade falls back to a manual test in the shader, and the sort runs on the CPU. See the [web size post](/blog/web-size-in-space3d/) and the WebGL2 notes in the guide.

## Try it

The source is in the [Space3d repository](https://github.com/SpaceCorps/Space3d), and the full layer reference is the [particles guide](/docs/graphics/particles/). Earlier posts cover [the particle battle](/blog/particle-effects-rust-space-battle/), [ribbons and beams](/blog/particle-ribbons-beams-in-space3d/) and [screen-space distortion](/blog/screen-space-distortion-rust-shockwave-heat-haze/).
