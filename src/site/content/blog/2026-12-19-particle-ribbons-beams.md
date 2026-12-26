---
title: Particle ribbons and beams in Rust: trails and lasers
description: How Space3d draws trails and lasers: RibbonLayer history strips, BeamLayer beams, and the held laser, repair beam and missile smoke of the particles example.
date: 2026-12-19
slug: particle-ribbons-beams-in-space3d
tags: [daily, particles, ribbons, beams, examples]
image: /img/blog/2026-12-19-particle-ribbons-beams.webp
image_width: 1920
image_height: 1080
alt: Dark space with blue and red ships trailing glowing exhaust ribbons, a green repair beam, two crossing red lasers and an orange explosion
---

Particle ribbons and beams are the two effect layers that draw a line instead of a cloud of sprites: a ribbon follows where an emitter has been, a beam runs from an emitter to a target. The picture above is a frame of the [`particles` example](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/particles/src/main.rs) from Space3d, rendered headless by the engine: two crossing red lasers, a green repair beam, glowing engine trails and a grey missile smoke trail, all of them strips built by the particle system.

This post explains how the two layers work in Rust, which built-in effects use them, how the example spawns a held laser and a hitscan shot, and what they cost. The facts come from the example's code and the [particles guide](/docs/graphics/particles/).

## What is a ribbon layer?

A `RibbonLayer` draws a trail behind its emitter. The guide describes it as a history of the emitter's positions: a new point is added once the emitter has moved `min_distance` (times the effect scale) from the newest one, or after `max_interval` seconds, with at most `max_points` kept. Each point lives for `lifetime` seconds and is stamped with the emitter's tint of that moment.

The render node draws the live points as one triangle strip, up to a head at the emitter's render pose, with a round end there. Because the head uses the emitter's `GlobalTransform`, the trail reaches the emitter whichever stage moved it and at any frame rate. The strip is [watertight](https://en.wikipedia.org/wiki/Triangle_strip) at bends because neighbouring segments share each point's position, tangent, width and side vector, so there are no gaps and no doubled overlaps. The oldest segment is clipped where its age reaches the lifetime, so a trail shortens smoothly instead of losing a point at a time.

![Blue and red ships over a dark background with curved glowing exhaust ribbons, a green wavering beam, a red laser and a thin grey missile trail](/img/blog/2026-12-19-particle-ribbons-beams-2.webp)

## What is a beam layer?

A `BeamLayer` draws a beam from its emitter, plus an `offset`, to the end stored in the entity's `ParticleBeam` component. The end is `BeamEnd::World(p)`, `BeamEnd::Local(p)` in the emitter's frame, or `BeamEnd::Entity(e)`, which follows that entity's `GlobalTransform`. Without an end the beam has a `length` along the emitter's minus Z axis. It is rebuilt every frame from the render poses.

The beam has `segments` points along it, from 1 to 64. `jitter` moves the inner ones sideways a given number of times a second, which gives lightning or a wavering filament. The `color` is a gradient along the beam, `flicker` pulses its brightness, and `noise` breaks it up with value noise that scrolls toward the end. There are round glows at both ends, for a muzzle and an impact. The green repair beam in the frames shows the jitter: its line visibly wavers where the red lasers are straight.

## Which built-in effects use them?

The guide lists the built-ins, registered when `ParticlesPlugin::builtins` is on. The ones that draw strips:

- `LASER_TRAIL`: a white-hot head plus a ribbon of glow along a bolt's path, 0.15 s long.
- `LASER_BEAM`: a looping continuous laser to its `ParticleBeam` end, with a wide glow around a white-hot core, flowing noise and a slight flicker.
- `LASER_SHOT`: a hitscan shot, the same beam from muzzle to hit for 0.12 s, fading as it thins.
- `MISSILE_TRAIL`: a smoke ribbon along the missile's path that widens, breaks up and fades over 1.1 s.
- `REPAIR_BEAM`: a looping green beam with a wavering bright filament.
- `ENGINE_AFTERBURNER`: a long plume that includes a ribbon trail along the path.

Their data is RON in `src/crates/space3d-particles/assets/particles/`, so a layer is configured in data, not built by hand in code.

## How does the example spawn a held laser?

A held beam needs a gun, a target and a way to keep both alive. The example does it with `spawn_effect`, copied here from [`main.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/particles/src/main.rs):

```rust
ctx.spawn_effect(
    builtin::LASER_BEAM,
    EffectSpawn::from_transform(Transform::from_xyz(0.0, 3.0, -21.0))
        .follow(battle.red[0])
        .beam_to(BeamEnd::Entity(battle.blue[0]))
        .tint(RED)
        .keep(),
);
```

`follow` parents the emitter to the red flagship so the gun travels with it, `beam_to(BeamEnd::Entity(..))` ends the beam on the blue flagship, `tint` sets the colour, and `keep` stops the effect from being despawned when it finishes. The repair beam in the blue wing is the same call with `builtin::REPAIR_BEAM`.

## How does a hitscan shot differ?

A shot is a one-shot beam with a fixed end. In the example's battle loop, every few ticks a ship fires at another: the muzzle is placed 22 units along the line to the target and the hit is placed short of the hull, from the code:

```rust
ctx.spawn_effect(
    builtin::LASER_SHOT,
    EffectSpawn::at(muzzle).beam_to(BeamEnd::World(hit)).tint(tint),
);
ctx.spawn_effect(builtin::HIT_SPARK, EffectSpawn::at(hit).facing(-dir).tint(tint));
```

Every third shot ends 30 units in front of the target and plays `SHIELD_RIPPLE` on the ship instead of a spark, which is how the example shows a shield stopping a bolt. The guide's advice for hitting beams is the same: end a beam on the hit point, or on an entity placed on the hull's side, not on the target's centre, because the target's depth hides what is inside it.

![Red and blue ships with a red laser to an orange explosion, a violet warp ring at the top and a grey missile smoke ribbon curving across the middle](/img/blog/2026-12-19-particle-ribbons-beams-3.webp)

## What do ribbons and beams cost?

Ribbons are built on the CPU at render time on both particle backends, at about 20 ns a point according to the guide. `ParticleSettings::max_ribbon_segments`, 65,536 by default, bounds the history points reserved and the points drawn per frame. The example prints a stats line every two seconds; in the capture command below the line for this frame reads 34 effects, 2,706 particles alive on the GPU backend and 220 ribbon and beam segments in 38 draws. Additive ribbons of a layer share one draw, while alpha and premultiplied ones draw one each. For the broader picture of particle budgets see the [GPU particle stress test](/blog/gpu-particles-rust-stress-test/) and the [frame budget guide](/blog/frame-budget-in-space3d/).

## Run it and capture the frame

```bash
cargo run -p particles --release
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=150 cargo run -p particles --release
```

The first command opens the battle. The second renders frame 150 without a window and writes `out.png`; frames 90 and 220 gave the other two images. The [first particles post](/blog/particle-effects-rust-space-battle/) walks through the rest of the battle, and [screen-space distortion](/blog/screen-space-distortion-rust-shockwave-heat-haze/) covers the shockwaves and heat haze drawn behind these effects.

## Watch it

[The Elementary Particles](https://www.youtube.com/watch?v=o7wFPkGmWdI) is a GDC talk on particle effects, a companion to the strip layers here. The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine running, and the game it was built for has a development log on the [SpaceCorps blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### Do ribbons work in the browser?

Yes, with limits. WebGL2 has no compute shaders, so particles run on the CPU backend there, and the guide says the sprite and strip shaders translate to GLSL ES 3.00 in every variant. Read the WebGL2 notes in the [particles guide](/docs/graphics/particles/) before shipping a web build.

### How do I make a beam end on a moving target?

Use `BeamEnd::Entity(e)`: the beam follows that entity's `GlobalTransform`. If the target is a hull, spawn a small child entity on its side and point the beam at that, as the guide recommends.

### Can I make my own ribbon?

Yes. A ribbon is one layer of an effect, with `width`, `width_over_life`, `color_over_life`, `uv` mode and `profile` settings. Start from a built-in's RON file and change it; the guide has the full layer reference.

## Try it

The source is in the [Space3d repository](https://github.com/SpaceCorps/Space3d), and the layer reference is the [particles guide](/docs/graphics/particles/). The [performance guide](/docs/performance/) explains how the frame is budgeted.
