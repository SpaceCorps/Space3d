---
title: Particle Effects in Rust: A Space Battle Demo
description: Particle effects in Rust with Space3d: engine exhausts, lasers, missiles with smoke trails, explosions and warps, each one a single spawn_effect call.
date: 2026-12-05
slug: particle-effects-rust-space-battle
tags: [daily, particles, effects, examples]
image: /img/blog/2026-12-05-particles.webp
image_width: 1920
image_height: 1080
alt: Top-down view of two wings of blocky ships over a dark void with glowing blue and red engine trails, a green repair beam, two red lasers, a fiery explosion with sparks and a faint blue shockwave ring in the Space3d particles example
---

If you want particle effects in Rust that look like a real space game, the `particles` example is the shortest path to see them. The picture above is one frame rendered headless by the engine itself: two wings of ships with glowing engine plumes, red laser beams, a green repair beam, a shield ripple, a missile smoke trail ending in an orange explosion, and a faint blue ring where a shockwave bends the space behind it.

The whole battle is made of boxes and built-in effects. This post shows how the example drives them, what the controls do, and how to capture the same frames yourself.

## How do you spawn a particle effect in Rust?

One call per effect. Every effect in the battle is either `spawn_effect` with a built-in from `builtin::*`, or a `ParticleEmitter` component on an entity. A warp, an EMP and an explosion are single calls with a position and a scale:

```rust
if tick % 360 == 200 {
    ctx.spawn_effect(builtin::WARP_OUT, EffectSpawn::at(Vec3::new(0.0, 0.0, -230.0)));
}
if tick % 360 == 290 {
    ctx.spawn_effect(builtin::WARP_IN, EffectSpawn::at(Vec3::new(0.0, 0.0, 230.0)));
}
if tick % 360 == 120 {
    ctx.spawn_effect(builtin::EMP, EffectSpawn::at(Vec3::new(0.0, 0.0, 0.0)).scale(1.2));
}
```

The entity that `spawn_effect` creates is despawned when the effect has played, unless you ask for `keep()`. The full list of `EffectSpawn` builders (`at`, `facing`, `follow`, `tint`, `scale`, `beam_to` and more) is in the [particles guide](/docs/graphics/particles/). The whole example is one file, [`src/examples/particles/src/main.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/particles/src/main.rs).

## How do you attach engine exhaust to a ship?

Spawn the effect with `follow(ship)`, so the emitter becomes the ship's child and moves with it. The example puts one exhaust on each nozzle and adds an afterburner on the fast ships:

```rust
for x in [-6.0, 6.0] {
    let at = Transform::from_xyz(x, 0.0, 21.0);
    ctx.spawn_effect(
        builtin::ENGINE_EXHAUST,
        EffectSpawn::from_transform(at).follow(ship).tint(flame).keep(),
    );
    if boost > 0.0 {
        let e = ctx.spawn_effect(
            builtin::ENGINE_AFTERBURNER,
            EffectSpawn::from_transform(at).follow(ship).tint(flame).keep(),
        );
        if let Ok(mut em) = ctx.world.get::<&mut ParticleEmitter>(e) {
            em.rate_scale = boost;
        }
    }
}
```

With `follow`, the transform you pass is local to the followed entity, which is why the nozzle sits at `z = 21.0` behind a 40-unit hull that faces −Z. `rate_scale` is the throttle: it multiplies the continuous rates, and the guide notes that the plume stays dense and gets shorter and dimmer at partial throttle instead of puffing. The tint is linear and may exceed 1: the example multiplies the blue or red wing color by 2 for a white-hot core.

## How do lasers, shields and missiles work?

A hitscan shot is a `LASER_SHOT` that ends at a world point with `beam_to(BeamEnd::World(hit))`. When the shot is stopped by a shield, the example adds a `SHIELD_RIPPLE` that follows the target ship and faces back along the shot, otherwise it adds `HIT_SPARK` at the hull:

```rust
ctx.spawn_effect(
    builtin::LASER_SHOT,
    EffectSpawn::at(muzzle).beam_to(BeamEnd::World(hit)).tint(tint),
);
ctx.spawn_effect(
    builtin::SHIELD_RIPPLE,
    EffectSpawn::at(Vec3::ZERO).facing(-dir).scale(1.5).follow(to),
);
```

A shot is fired every 7 ticks, alternating sides. The long red and green lines in the frame are not shots but held beams: a `LASER_BEAM` from the red flagship to the blue one, and a `REPAIR_BEAM` inside the blue wing, both with `beam_to(BeamEnd::Entity(..))` so they track moving ships. Missiles are plain entities that fly toward a target at 380 units per second with a `MISSILE_TRAIL` attached; on arrival the example despawns the missile and spawns `EXPLOSION` and `DEBRIS_SPARKS`.

![Particle effects in Rust: a held green repair beam, a red laser with hit sparks and engine plumes in the Space3d particles example](/img/blog/2026-12-05-particles-2.webp)

The picture above is an earlier frame (frame 60) with a repair beam, a laser and a hit spark on a red ship.

## Why is everything driven by the fixed tick?

Determinism. The battle schedule (`fly` and `fight`) runs in `Stage::FixedUpdate` and reads `ctx.time().tick`, so the same tick always fires the same shot, missile, warp and EMP. That is what makes the capture reproducible: frame 150 is the same picture on every run. The particle runtime simulates on the fixed tick too, and the guide covers how moving emitters are measured so trails stay even at 30, 45 or 60 frames per second. The same idea powers the golden-screenshot tests in [deterministic simulation and golden screenshot tests](/blog/deterministic-simulation-and-golden-screenshot-tests/).

## How do distortion and the camera look fit in?

The explosions, warps, EMP and engines bend the space behind them. These are distortion layers drawn into the post-processing group's distortion buffer, so only a camera with a `PostProcess` whose distortion is enabled shows them (press `D` to toggle it). The camera in this example uses the recommended battle look:

```rust
PostProcess::default()
    .with_tonemapper(Tonemapper::AgXPunchy)
    .with_exposure(0.5),
```

Bloom is part of `PostProcess::default()`, and the glow on the beams comes from particle colors above 1. The whole effect chain is explained in [post-processing: bloom, AgX and film grain](/blog/post-processing-bloom-agx-film-grain-rust/). Smoke is sorted per particle so overlapping puffs blend in the right order. The next frame shows a warp vortex twisting the space around its portal.

![A blue and red warp vortex, a laser, a shield ripple and an explosion in the Space3d particles battle at frame 240](/img/blog/2026-12-05-particles-3.webp)

## What does it cost, and can it scale down?

The particle runtime has two backends. `ParticleBackend::Auto` picks the GPU compute backend when the device supports it and the CPU backend otherwise. The budgets are `ParticleSettings::max_particles` (262,144 on the GPU backend, 65,536 on Android and iOS) and `max_particles_cpu` (16,384 native, 8,192 on the web). In the headless run for this post the example printed `34 effects, 2714 alive (Some(Gpu) backend), 4872 reserved of 262144` at frame 150.

Press `Q` to cycle `ParticleSettings::for_quality` through High, Medium and Low, and the example prints the stats every two seconds. For the same engine under stress, see the 100k-particle scene in the [graphics showcase post](/blog/graphics-showcase-300-ships-100k-particles-rust/), and for materials and shadows the [PBR post](/blog/pbr-materials-shadows-rust-game-engine/).

## Run it and capture the frame

```text
cargo run -p particles --release
```

The keys are `Space` for an explosion at the center, `E` for an EMP, `Q` for the quality tier, `D` for distortion and `Esc` to quit. To render the hero picture without a window, use the screenshot plugin:

```text
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=particles.png SPACE3D_SCREENSHOT_AT_FRAME=150 \
  cargo run -p particles --release --features space3d/test
```

## Watch it

Space3d runs this kind of effect work on the GPU. If you want to see why, the GDC talk [Beyond Emitters: Shader and Surface Driven GPU Particle FX Techniques](https://www.youtube.com/watch?v=yG4ChOPyC-4) shows what production teams do with GPU particles, and the [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine running. The engine is built for the SpaceCorps game, whose development log is on the [SpaceCorps blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### Do particles work in the browser?

Yes. The particle runtime has a CPU backend that is used on WebGL2 and a smaller budget on the web (8,192 particles instead of 16,384 on native). The engine's [examples run in your browser](/blog/examples-run-in-your-browser/) with WebGPU and a WebGL2 fallback.

### Can I make my own effects?

Yes. An effect is data (`ParticleEffect`, serde, RON) with sprite layers, ribbons, beams and an optional light flash, up to 16 layers in all. The guide shows the RON format and the built-in library the example uses.

### Does the example need a GPU?

The headless capture needs a graphics adapter, since the engine renders the frame for real. Without compute support the particles fall back to the CPU backend.

## Try it

Space3d is open source. Read [`src/examples/particles`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/particles/src/main.rs), start with the [graphics guide](/docs/graphics/) and the [particles guide](/docs/graphics/particles/), look at the [rendering primitives in wgpu](https://wgpu.rs) the engine builds on, and open an issue on [GitHub](https://github.com/SpaceCorps/Space3d) if an effect does not look right. For the general idea of the technique, see [particle systems on Wikipedia](https://en.wikipedia.org/wiki/Particle_system).
