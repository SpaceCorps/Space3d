---
title: Author particle effects as RON data in Rust
description: How Space3d defines a particle effect as RON data: layers, shapes, curves, .pfx.ron hot reload and the Rust builder, with the real hit_spark effect file.
date: 2026-12-21
slug: particle-effects-ron-authoring-in-space3d
tags: [daily, particles, ron, hot-reload, examples]
image: /img/blog/2026-12-21-particle-effects-ron-authoring.webp
image_width: 1920
image_height: 1080
alt: Blue and red ships over a dark background with twin exhaust streaks, a green beam, a red laser and a small orange explosion with debris sparks
---

Authoring particle effects as RON data means a spark, an explosion or a laser hit is a text file you can edit and reload while the game runs, instead of a block of Rust you recompile. The picture above is a frame of the [`particles` example](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/particles/src/main.rs) from Space3d, rendered headless by the engine: a small space battle in which every glow, beam, spark and smoke puff comes from an effect defined as data.

This post shows what such an effect file contains, walks through the real `hit_spark` effect that the example plays on every laser hit, and covers the three ways to load an effect: from a RON string, from a `.pfx.ron` asset with hot reload, and from the Rust builder. Every fact comes from the example, the built-in effect files and the [particles guide](/docs/graphics/particles/).

## What is a particle effect in Space3d?

An effect is the type `ParticleEffect`, and it derives [serde](https://serde.rs), so it reads from [RON](https://github.com/ron-rs/ron), the Rusty Object Notation. It has sprite `layers`, `ribbons` for trails, `beams` and an optional `light` flash, at most 16 layers in all (`MAX_LAYERS_PER_EFFECT` in [`effect.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-particle-data/src/effect.rs)). Every struct has defaults, so a file lists only what differs from them. That is why the built-in files are short, and it is the same idea as any [particle system](https://en.wikipedia.org/wiki/Particle_system): many small sprites whose properties are set by curves over their lifetime.

The game then plays an effect with one call, as the example does for the hit sparks:

```rust
ctx.spawn_effect(builtin::HIT_SPARK, EffectSpawn::at(hit).facing(-dir).tint(tint));
```

`facing(-dir)` points the effect back along the laser, and `tint` colors every layer marked `tinted` with the color of the shooter.

![Blue and red ships with exhaust streaks, a green beam, a red laser, a blue shield ripple and a small orange explosion with a grey smoke trail](/img/blog/2026-12-21-particle-effects-ron-authoring-2.webp)

## What does a real effect file look like?

This is the second layer of [`hit_spark.pfx.ron`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-particles/assets/particles/hit_spark.pfx.ron), the sparks thrown back from the hull, copied as it is:

```ron
(
    name: "sparks",
    spawn: (bursts: [(count: (8, 12))]),
    direction: Fixed((0.0, 0.0, -1.0)),
    spread: 0.7,
    flatten: 0.6,
    lifetime: (0.18, 0.4),
    speed: (180.0, 480.0),
    speed_scale_exponent: 0.5,
    drag: 5.0,
    size: 2.4,
    color_over_life: (keys: [(0.0, (12.0, 9.0, 6.0, 1.0)), (1.0, (3.0, 1.6, 0.8, 1.0))]),
    alpha_over_life: Preset(Linear),
    render: (
        shape: Streak(core: 0.5, taper: 1.0),
        facing: VelocityStretched(scale: 0.035, min: 1.0, max: 16.0),
    ),
),
```

Reading it from the top: one burst of 8 to 12 particles, thrown along the emitter's minus Z with a spread of 0.7 and flattened toward a plane, each living 0.18 to 0.4 seconds at a speed between 180 and 480 units per second, slowed by a drag of 5. The color runs from an HDR white-orange to a darker orange, and the values above 1.0 are what [bloom](/blog/bloom-rust-game-engine-hdr-glow/) turns into glow. The render block draws each particle as a streak stretched along its velocity. The guide says drag is exact exponential, in units of 1 per second.

The whole effect has four layers: a flash, these sparks, a soft ring and two puffs of smoke. It also has a `light` block, a short point light of the laser's color with a peak of 250, which the guide lists next to the other flashes: `EXPLOSION` 4000, `DEBRIS_SPARKS` 3500, `EMP` 60 000.

## How are curves and ranges written?

Random ranges read `1.0` or `(0.5, 1.0)`: a single number is a constant and a pair is a range per particle, as in `lifetime: (0.18, 0.4)`. Curves are `Constant`, `Linear(a, b)`, `Keys([...])`, `Smooth([...])`, which is a [Catmull-Rom spline](https://en.wikipedia.org/wiki/Catmull%E2%80%93Rom_spline), and `Preset(FadeCurve)`, where the presets are the fades `Linear`, `Out`, `Flash`, `InOut`, `Linger`, `Burn` and `Hold`. Gradients such as `color_over_life` are linear HDR.

The guide adds that curves and gradients are baked into a 128-sample table that the vertex shader reads, so the CPU never evaluates them per particle. Curve shapes are therefore free to be as detailed as the art needs. The rest of the fields are grouped in the guide's layer reference: emission, where, motion, life, look, quality, throttle and render. Motion alone has forces such as `Attractor`, `Vortex`, `Turbulence` and `Curl`, at most four per layer.

![A purple warp vortex, a red laser, a green beam and an orange explosion with sparks over a dark background](/img/blog/2026-12-21-particle-effects-ron-authoring-3.webp)

## How do I load an effect and hot reload it?

There are three ways. First, a RON string in memory:

```rust
let handle = app.resources.expect_mut::<ParticleEffects>().add(ParticleEffect::from_ron(src)?)?;
```

Second, a `.pfx.ron` file as an asset. With the crate's `assets` feature, which the facade's `particles` feature turns on, and an `AssetServer` (`AssetsPlugin` goes before `ParticlesPlugin`), the file loads like any other asset and follows its hot reload:

```rust
let asset: Handle<ParticleEffect> = server.load("effects/plasma.pfx.ron");
let plasma = effects.add_asset(asset); // an EffectHandle at once
ctx.spawn_effect(plasma, EffectSpawn::at(p)); // waits until the file has loaded
```

Editing the file calls `ParticleEffects::set`, which replaces the effect. Layers that keep their capacity update in place, and a changed structure restarts the running instances while their old particles drain. A file that fails to load plays nothing: its emitters finish and a warning is logged. This is the usual [hot reloading](https://en.wikipedia.org/wiki/Hot_swapping) workflow for art tuning, without leaving the running game.

Third, the same effect in Rust with the builder, from the guide:

```rust
let fx = ParticleEffect::new("sparks").layer(
    ParticleLayer::burst((20, 30), (0.3, 0.6)).speed((80.0, 200.0)).drag(2.5)
        .render(SpriteRender::additive(SpriteShape::Streak { core: 0.6, taper: 1.0 }).stretched(0.04)),
);
```

The built-in effects, such as the exhaust, are RON files in the crate, and they are covered by the [engine exhaust post](/blog/engine-exhaust-throttle-in-space3d/).

## Which fields should I learn first?

Start with `spawn`, `lifetime`, `speed`, `size`, `color_over_life` and `render`, which is all the sparks above use. Then add `drag` and `size_over_life` for motion, and `soft_distance` where a sprite meets geometry, covered in the [soft particles post](/blog/particle-soft-depth-sorting-in-space3d/). Trails and lasers are separate `ribbons` and `beams` lists, shown in the [ribbons and beams post](/blog/particle-ribbons-beams-in-space3d/). When the effect is too heavy, the [quality and budgets post](/blog/particle-quality-lod-budgets-in-space3d/) lists the `lod`, `min_quality` and `priority` fields.

## Run it and capture the frame

The example needs only Rust and a GPU. To play it:

```bash
cargo run -p particles --release
```

To render one frame headless, as this post did (the frame is the 75th):

```bash
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=75 cargo run -p particles --release
```

The [headless capture post](/blog/headless-rendering-rust-render-to-png/) explains the variables.

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine running, and the game the engine was built for keeps a development log on the [SpaceCorps blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### Why RON and not JSON?

The guide and the files use RON, and the effect type derives serde, so the format is the crate's choice. The comments you see in the built-in files, which explain why a number was picked, are valid RON, and the format writes Rust enums such as `Streak(core: 0.5, taper: 1.0)` directly.

### What happens to running effects when I edit a file?

The effect is replaced with `ParticleEffects::set` semantics. Layers that keep their capacity update in place, and a changed structure restarts running instances, whose old particles drain. A file that fails to load plays nothing.

### Is there a limit on layers?

Yes: at most 16 layers in one effect, counting sprite layers, ribbons and beams together, and at most 4 forces per layer. See the [particles guide](/docs/graphics/particles/) for the full reference.

## Try it

The source is in the [Space3d repository](https://github.com/SpaceCorps/Space3d), and the layer reference is the [particles guide](/docs/graphics/particles/). An earlier post covers [the whole particle battle](/blog/particle-effects-rust-space-battle/) and another [GPU particles at scale](/blog/gpu-particles-rust-stress-test/).
