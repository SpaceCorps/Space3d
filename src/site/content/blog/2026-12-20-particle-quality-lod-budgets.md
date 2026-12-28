---
title: Particle quality, LOD and budgets in a Rust engine
description: How Space3d scales particles with quality tiers, distance LOD and a pool budget, and how the particles example switches High, Medium and Low in one Rust call.
date: 2026-12-20
slug: particle-quality-lod-budgets-in-space3d
tags: [daily, particles, performance, lod, examples]
image: /img/blog/2026-12-20-particle-quality-lod-budgets.webp
image_width: 1920
image_height: 1080
alt: Blue and red ships with glowing exhaust trails, a green repair beam, two red lasers and a small orange explosion over a dark background
---

Particle quality settings decide how many sprites a frame has to simulate and draw, and a game that runs on a desktop GPU, a phone and a browser needs different answers on each. The picture above is a frame of the [`particles` example](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/particles/src/main.rs) from Space3d, rendered headless by the engine: ships with engine exhausts, lasers, a repair beam and an explosion, all of it at the High tier.

This post explains the three knobs the particle system gives you, `quality`, a distance LOD and a pool budget, what each tier of `ParticleSettings::for_quality` sets, and how the example switches tiers while a battle plays. The facts come from the example's code, the settings in `space3d-particles` and the [particles guide](/docs/graphics/particles/).

## What are the quality tiers?

`ParticleSettings::for_quality(GraphicsQuality)` returns the settings for a tier. The guide gives the table, calibrated with the Battle scene:

| | Low (WebGL2 / C-class) | Medium (iGPU, Apple, mobile) | High (dGPU) |
|---|---|---|---|
| backend, budget | CPU, 16 384 (8 192 on the web) | GPU, 262 144 (65 536 on Android / iOS) | GPU, 262 144 |
| `quality` | 0.25 (0.1 on the web) | 1 (0.75 on mobile) | 1 |
| `lod` (distance from the primary camera) | 1000 to 2500, x 0.25 | 1200 to 3000, x 0.5 | off |
| `offscreen_scale` | 0 (off-screen engines emit nothing) | 0.5 (0.125 on mobile) | 1 |
| `max_ribbon_segments` | 16 384 | 65 536 | 65 536 |
| `max_screen_size` | 0.6 | 1 | 1 |

Low uses the CPU backend, the path WebGL2 needs because it has no compute shaders. Medium and High use the GPU backend. There is also `for_quality_web(q)`, which gives the web column on any target, so you can test the web settings on a desktop.

![Ships circling with exhaust trails, a green beam, a red laser and a white laser over a dark background](/img/blog/2026-12-20-particle-quality-lod-budgets-2.webp)

## What does quality actually scale?

Three things multiply the spawn counts of layers that opt in with `lod`: `quality`, the distance LOD (`ParticleLod`) and `offscreen_scale`. An emitter outside the primary camera's view, at the renderer's aspect ratio and grown by a quarter on each side, counts as off screen. Bursts keep at least one particle, so an explosion never disappears completely.

The distances are set for a top-down camera 400 to 1000 units above the flight plane, the battle view of the game the engine was built for, so everything on screen stays at full rate. A thinned layer also draws its fewer particles bigger and brighter, by `(1/level)^0.25`, so a sparse exhaust plume stays continuous. The guide says that at quality 0.25 an exhaust looks close to full, and at 0.125 it just starts to bead.

## How does the engine keep the budget under control?

Each layer instance reserves a ring of pool slots sized from its rates, bursts and life. A `lod` layer reserves for its level, so thinned emitters cost less of the budget too. When the pool is full, the guide describes this order:

- rings shrink to 1/8 before a layer instance is refused, and the counts appear in `ParticleStats::shrunk` and `refused`;
- `EffectPriority::Low` stops at 75 % of the pool, `Normal` at 90 % and `High` may use it all;
- the engines are `Low` effects, explosions and EMPs are `High`, and a layer's own `priority` overrides its effect's, so an engine's flame is `Normal` while an explosion's lingering smoke is `Low`.

The result, in the guide's words, is that under a full budget the leftovers of combat are refused before a ship's flame. A layer with `min_quality` is left out of instances whose level is below it: the engines' sparks and heat haze have 0.3, so on Low the share is spent on the flame. New emitters in a tick start the most visible first, so a full budget refuses what is least seen.

## What does the Battle scene say?

The guide measures a stress scene, `testing::battle`: 300 ships flying circles, three engine exhausts each, ribbons, beams, explosions and hits, with the game's battle camera at 640 x 360. Five seconds in:

| tier | alive | reserved / budget | engines burning | explosions playing |
|---|---|---|---|---|
| High | 101 863 | 175 953 / 262 144 | 118 of 118 | 188 of 188 |
| Medium | 61 456 | 113 173 / 262 144 | 118 of 118 | 188 of 188 |
| Medium (mobile) | 22 039 | 43 706 / 65 536 | 118 of 118 | 188 of 188 |
| Low | 4 512 | 9 012 / 16 384 | 118 of 118 | 188 of 188 |
| Low (web) | 1 973 | 4 353 / 8 192 | 118 of 118 | 188 of 188 |

Nothing was refused or shrunk in these runs, and every engine in view still burns on every tier. Only the amount of detail around them changes, from about 102 thousand live particles to about 2 thousand. The guide also records that over 20 seconds the web at Low needed extra care, and the details-first rule and quality 0.1 came from that test. See the [particles stress post](/blog/gpu-particles-rust-stress-test/) for the same engine at 100 000 particles.

![A bright orange explosion with sparks beside a red ship, a blue warp swirl, a green beam and two lasers over a dark background](/img/blog/2026-12-20-particle-quality-lod-budgets-3.webp)

## How does the example switch tiers?

In the example, `Q` cycles the tiers while the battle plays. This is the real code from [`main.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/particles/src/main.rs):

```rust
if tier {
    let battle = ctx.resources.expect_mut::<Battle>();
    battle.tier = (battle.tier + 1) % TIERS.len();
    let (q, name) = TIERS[battle.tier];
    *ctx.resources.expect_mut::<ParticleSettings>() = ParticleSettings::for_quality(q);
    println!("particle quality: {name}");
}
```

`ParticleSettings` is a resource, so a graphics menu only has to write one. The guide covers the case where the budget is lowered after the pool has grown: new rings are reserved under the lowered budget, rings reserved before keep their slots and drain, and the pool's free tail beyond the budget is given back. The example also prints `ParticleStats` every two seconds: effects, live particles, backend, reserved slots, ribbon and beam segments, draw calls and dispatches. Its test presses `Q` twice and checks that Low selects `ParticleBackend::Cpu` with `max_particles_cpu` of 16 384.

## Run it and capture the frame

To play the example and press `Q` yourself:

```bash
cargo run -p particles --release
```

To render a frame headless, as this post did (the frame is the 180th), at the default High tier:

```bash
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=180 cargo run -p particles --release
```

The [headless capture post](/blog/headless-rendering-rust-render-to-png/) lists the variables. How the same tiers apply to the whole renderer is in the [quality tiers post](/blog/graphics-quality-tiers-rust-low-medium-high-ultra/).

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine running. [The Elementary Particles](https://www.youtube.com/watch?v=o7wFPkGmWdI) is a GDC talk on particle effects. The game the engine was built for keeps a development log on the [SpaceCorps blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### Does the quality tier change the look?

Both backends run the same tick log, ring slots, random streams and render pipeline, so switching the backend changes performance, not the look. Lower `quality` does thin the sprites, which is the point: the guide's rule is that the engines and explosions stay and the sparks, haze and lingering smoke go first.

### What is the budget on the web?

8 192 particles on the CPU backend, 16 384 on native Low, and `quality` 0.1 on the web at Low. Read the WebGL2 notes in the guide and the [web size post](/blog/web-size-in-space3d/) before shipping a browser build.

### How do I know what the system is doing?

Read the `ParticleStats` resource: alive particles, reserved slots against `pool_capacity`, how many layer instances were `shrunk` or `refused`, draw calls and dispatches. The example prints them for you. For the whole frame, see the [frame budget post](/blog/frame-budget-in-space3d/) and the [performance guide](/docs/performance/).

## Try it

The source is in the [Space3d repository](https://github.com/SpaceCorps/Space3d), and the numbers above are in the [particles guide](/docs/graphics/particles/). Related posts: [the particle battle](/blog/particle-effects-rust-space-battle/) and [soft particles and sorting](/blog/particle-soft-depth-sorting-in-space3d/).
