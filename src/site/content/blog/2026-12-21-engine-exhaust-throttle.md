---
title: Engine exhaust and throttle in a Rust particle system
description: How Space3d drives an engine flame with ParticleEmitter::rate_scale and ThrottleResponse, with the real exhaust RON, the afterburner and the particles example.
date: 2026-12-21
slug: engine-exhaust-throttle-in-space3d
tags: [daily, particles, effects, throttle, examples]
image: /img/blog/2026-12-21-engine-exhaust-throttle.webp
image_width: 1920
image_height: 1080
alt: Blue and red ships over a dark background with glowing twin exhaust plumes, a green beam, crossing lasers and an orange explosion
---

An engine exhaust in a Rust game has one hard job: it must read as a single flame at every throttle setting, not as a string of puffs once the player eases off. The picture above is a frame of the [`particles` example](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/particles/src/main.rs) from Space3d, rendered headless by the engine: two wings of ships circling, each with two nozzles, and the exhaust plumes are the glowing streaks behind the hulls.

This post explains how the engine exhaust works in the [particle system](/docs/graphics/particles/): what `ParticleEmitter::rate_scale` does, what a layer's `throttle` setting adds to it, how the afterburner layers on top, and which parts of the example you can copy. Every fact comes from the example, the built-in effect files and the particles guide.

## What is a throttle in a particle system?

On a real engine, [throttle](https://en.wikipedia.org/wiki/Throttle) sets how much fuel and air go in, and so how strong the flame is. In Space3d the same idea is one number on the emitter. `ParticleEmitter` plays an effect at its entity's transform, and its `rate_scale` field is the throttle: it multiplies every continuous spawn rate of the effect, clamped to each layer's `Spawn::max_rate_scale`. The guide gives the range for the exhaust as 0 to 2, and for the afterburner 0 to 1.5.

The simplest version scales only the number of particles. That is not enough for a flame, because a flame with half the particles shows gaps. The next section explains the fix.

![Blue and red ships with twin blue and red exhaust streaks and a green beam, with small blue shield ripples](/img/blog/2026-12-21-engine-exhaust-throttle-2.webp)

## Why does a flame not break into puffs at low throttle?

A layer can carry a `throttle` field of type `ThrottleResponse { rate, speed, size, intensity }`. With the emitter's throttle `t`, the guide says the rates scale by `t^rate` (default 1, which is linear), the initial speeds by `t^speed`, sprite sizes by `t^size` and brightness by `t^intensity`. The default for a field is no response, and `t = 0` emits nothing.

The point is to spread the response over four things instead of one. The built-in `ENGINE_EXHAUST` plume does it like this, copied from [`engine_exhaust.pfx.ron`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-particles/assets/particles/engine_exhaust.pfx.ron):

```ron
spawn: (rate: 160.0, rate_per_distance: 1.0, max_rate_scale: 2.0, max_speed: 75.0),
throttle: (rate: 0.25, speed: 0.6, size: 0.3, intensity: 0.5),
```

At half throttle the particle rate only falls to `0.5^0.25` of its full value, so the flame stays dense. What changes instead is the speed (`0.5^0.6`), the size (`0.5^0.3`) and the brightness (`0.5^0.5`): the flame gets shorter, narrower and dimmer. The file's own comment says the plume is dense enough to read as one flame at any throttle, and the test `exhaust_stays_continuous_at_partial_throttle` in [`tests/it/render.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-particles/tests/it/render.rs) renders four exhausts at throttles 0.3, 0.5, 1.0 and 2.0 to check it.

The nozzle glow layer has `throttle: (rate: 0.0, size: 0.4, intensity: 0.6)`: its rate does not respond at all, only its size and brightness do.

## How is the exhaust placed on a ship?

The effect file says how: a ship faces minus Z, so the emitter sits behind the hull as a child, and the flame runs along the emitter's plus Z. The example does this in its `engines` function, which puts one exhaust on each nozzle:

```rust
for x in [-6.0, 6.0] {
    let at = Transform::from_xyz(x, 0.0, 21.0);
    ctx.spawn_effect(
        builtin::ENGINE_EXHAUST,
        EffectSpawn::from_transform(at).follow(ship).tint(flame).keep(),
    );
```

`follow(ship)` makes the emitter a child of the hull, so the transform is local to the ship, and `keep()` stops the emitter from despawning when the effect has played, which matters for a looping effect. `tint(flame)` multiplies every layer marked `tinted`. The plume itself is near-neutral, white-hot and faintly cool, so the color of the flame comes from the tint. The example passes the faction color times 2 on the red, green and blue channels, which matches the file's advice that the largest component should be about 2.

![Two ships with long blue exhaust streaks, a green beam and a red laser over a dark background](/img/blog/2026-12-21-engine-exhaust-throttle-3.webp)

## What does the afterburner add?

`ENGINE_AFTERBURNER` is a second looping effect for the same nozzles. Its header comment describes a long white-hot plume with a blue-white core, three shock diamonds riding the nozzle, a glowing ribbon trail along the ship's path and heat sparks. You layer it over the exhaust while boosting and drive its `rate_scale` with the boost, which the file gives as 0 to 1.5: the plume keeps its density and grows longer and brighter.

In the example the fast ships get it. The `engines` function takes a `boost` argument, spawns the afterburner only when it is above zero and sets the scale on the emitter it gets back:

```rust
if let Ok(mut em) = ctx.world.get::<&mut ParticleEmitter>(e) {
    em.rate_scale = boost;
}
```

The setup passes 1.2 for the first blue ship and 1.0 for the second red ship, and 0.0, which means no afterburner, for the others. The example sets the value once at the start. A game would write the same field every frame from its input, which the guide shows as `world.get::<&mut ParticleEmitter>(exhaust)?.rate_scale = throttle`.

## What keeps the plume even when the ship moves unevenly?

Two more settings in the exhaust file matter for a networked game. `rate_per_distance: 1.0` lays a glow about every unit flown, so steady flight never beads at any frame rate or speed, and a time rate of 160 per second covers a ship at rest. `velocity_smoothing: 0.1` paces the time rate and the inherited velocity over 0.1 seconds, because a ship easing toward 20 Hz server positions moves in uneven steps. The guide measures it: the eased plume is as even and as long as a steady one.

The file also marks the effect `priority: Low`, so engines yield the particle budget to combat effects, and it gives the sparks and the heat haze a `min_quality` of 0.3, so low-quality tiers drop them. The [quality and budgets post](/blog/particle-quality-lod-budgets-in-space3d/) explains both.

## What is the heat haze layer?

The fourth layer of the exhaust is a distortion layer: `render: (shape: Glow(core: 0.0, hardness: 0.0), target: Distortion(strength: 0.004))`. It writes into the distortion buffer instead of drawing light, so the stars and hulls behind the plume shimmer. It needs a camera with `PostProcess`, and the example has one. See the [screen distortion post](/blog/screen-space-distortion-rust-shockwave-heat-haze/) for how that buffer works. The layer follows the throttle like the plume, so a low throttle gives a weaker shimmer.

## Run it and capture the frame

The example needs only Rust and a GPU. To play it:

```bash
cargo run -p particles --release
```

To render one frame headless, as this post did (the frame is the 130th):

```bash
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=130 cargo run -p particles --release
```

The [headless capture post](/blog/headless-rendering-rust-render-to-png/) explains the variables. The glow you see around the flames comes from the camera's bloom and AgX tonemapping, covered in the [bloom post](/blog/bloom-rust-game-engine-hdr-glow/).

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine running. For the craft behind effects like this one, [The Elementary Particles](https://www.youtube.com/watch?v=o7wFPkGmWdI) is a GDC talk on particle effects, and the game the engine was built for keeps a development log on the [SpaceCorps blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### What range should I give rate_scale?

The guide gives 0 to 2 for `ENGINE_EXHAUST` and 0 to 1.5 for `ENGINE_AFTERBURNER`, because each layer clamps the value to its own `max_rate_scale`. A value above the clamp has no extra effect.

### Do I have to write my own flame effect?

No. The built-ins are plain data and you tint them, so a faction color is one `tint` call. To change the response, copy the RON file and edit the `throttle` fields. The effect format is covered in the [particles guide](/docs/graphics/particles/) and in the [post on the particle battle](/blog/particle-effects-rust-space-battle/).

### Does it cost much?

The exhaust is `priority: Low` and its detail layers have a `min_quality`, so it is the first thing to shrink when the budget is tight. The guide does not give a separate cost for the throttle fields. Measure your own scene with the [performance guide](/docs/performance/).

## Try it

The source is in the [Space3d repository](https://github.com/SpaceCorps/Space3d), and the full emitter reference is the [particles guide](/docs/graphics/particles/). Related posts cover [ribbons and beams](/blog/particle-ribbons-beams-in-space3d/) and [soft particles and sorting](/blog/particle-soft-depth-sorting-in-space3d/).
