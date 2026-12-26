---
title: GPU Particles in Rust: 200,000 to 1,000,000 Glows
description: A GPU particle system in Rust: the Space3d particles_stress example streams 200,000 additive glows from four spiral emitters, with PARTICLES for up to a million.
date: 2026-12-05
slug: gpu-particles-rust-stress-test
tags: [daily, particles, performance, examples]
image: /img/blog/2026-12-05-particles-stress.webp
image_width: 1920
image_height: 1080
alt: A glowing white and lavender spiral galaxy of about a hundred thousand tiny particles with four curved arms swirling around a dark center on a near-black background in the Space3d particles_stress example
---

If you want to know how far a GPU particle system in Rust can go, the `particles_stress` example is the engine's answer: 200,000 additive glows by default, up to about a million with one environment variable. The picture above is frame 150 of the default run, rendered headless by the engine itself: four emitters sweeping round and a vortex turning their particles into a four-armed spiral. The example's own stats line at that frame reported `95832 alive of 200000`, on the GPU backend, in one draw call.

This post shows how the example builds the spiral from one `ParticleLayer`, what the stats line means, what happens when you ask for more than the pool allows, and how to capture frames of your own.

## What does the stress test do?

Four emitters, one effect, one layer. Each emitter streams particles along a ring arc, a vortex force turns them as they fly, and each particle lives 4 seconds and fades through a gradient from warm orange to deep blue. The example header summarizes the GPU work: one `simulate` and one `emit` dispatch per tick, `mark` and `scatter` per frame, and an indirect draw. The rate is computed so that the number of live particles settles near the count you asked for:

```rust
// Four arms, each `count / 4` alive: a rate of that over the 4 s life.
let arm = ParticleLayer {
    lod: false,
    shape: EmitShape::Ring { radius: 6.0, width: 4.0, arc: 0.9 },
    flatten: 1.0,
    spread: 0.15,
    speed: FloatRange::new(9.0, 16.0),
    forces: vec![Force::Vortex { axis: Vec3::Y, strength: 1.6, pull: 0.0 }],
    drag: 0.1,
    size: FloatRange::new(0.6, 1.2),
    render: SpriteRender::additive(SpriteShape::Glow { core: 0.2, hardness: 0.0 }),
    ..ParticleLayer::continuous(count as f32 / 4.0 / 4.0, 4.0)
};
```

`ParticleLayer::continuous(rate, life)` takes a per-second rate: `count / 4 / 4` is a quarter of the particles per arm, spread over the 4 second life. Setting `lod: false` keeps the engine's level-of-detail thinning from removing particles, so the count stays honest. The source is [`src/examples/particles_stress/src/main.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/particles_stress/src/main.rs), about 160 lines including a test.

## Why additive glows?

Because the overlapping glows add up. `SpriteRender::additive(SpriteShape::Glow { .. })` draws each particle as a soft round glow that adds its color to what is behind it, which is why the center of the spiral, where the arms are dense, burns toward white and the thin edges stay lavender. The camera carries a default `PostProcess`, so bloom is on and the brightest parts glow past their edges. Blend modes for meshes are covered in the [PBR materials post](/blog/pbr-materials-shadows-rust-game-engine/), and bloom in the [post-processing post](/blog/post-processing-bloom-agx-film-grain-rust/).

![GPU particles in Rust: 20,000 glows from the Space3d particles_stress example forming a thin four-armed spiral, each particle visible](/img/blog/2026-12-05-particles-stress-2.webp)

The picture above is the same scene with `PARTICLES=20000` at frame 400: every particle is a visible dot, and the stats line reads `19752 alive of 20000`.

## How do the emitters sweep?

A fixed-tick system rotates each emitter entity around Y. Because the emitters turn while the vortex turns the particles, the arms curve:

```rust
fn sweep(ctx: &mut SystemCtx) {
    let a = ctx.time().tick as f32 * 0.03;
    let arms = ctx.resources.expect::<Stress>().arms.clone();
    for (i, e) in arms.into_iter().enumerate() {
        if let Ok(mut t) = ctx.world.get::<&mut Transform>(e) {
            t.rotation = Quat::from_rotation_y(a + i as f32 * std::f32::consts::FRAC_PI_2);
        }
    }
}
```

The four emitters are spawned with `ctx.spawn_effect(fx, EffectSpawn::at(Vec3::ZERO).seed(i).keep())`: the `seed` gives each arm its own random stream and `keep()` stops the entity being despawned when the effect finishes. Running on the tick, not the frame, makes the picture reproducible: frame 150 is the same spiral on every run, as with the battle in the [particle effects post](/blog/particle-effects-rust-space-battle/) and the lockstep ideas in [deterministic simulation and golden screenshot tests](/blog/deterministic-simulation-and-golden-screenshot-tests/).

## How many particles can the GPU backend hold?

The [particles guide](/docs/graphics/particles/) lists the budgets: `ParticleSettings::max_particles` is 262,144 on the GPU backend (65,536 on Android and iOS), within the device's storage binding and buffer limits, and `max_particles_cpu` is 16,384 native and 8,192 on the web. The example sizes its pool from the count it wants:

```rust
app.add_plugin(ParticlesPlugin::with_settings(ParticleSettings {
    max_particles: (count + count / 4).next_power_of_two(),
    ..ParticleSettings::default()
}));
```

For 200,000 that asks for 250,000 rounded up to 262,144, and the stats line shows `pool 210004 of 262144`: reserved slots against the capacity. `PARTICLES` is clamped between 1,000 and 2,000,000.

![Space3d particles_stress with PARTICLES=1000000: a dense white spiral with a soft glow, 262144 alive of 1000000 requested on the GPU backend](/img/blog/2026-12-05-particles-stress-3.webp)

With `PARTICLES=1000000` the same run printed `262144 alive of 1000000 (Some(Gpu) backend, pool 262144 of 2097152)` and `0 refused`: on this machine the live count topped out at the 262,144 budget quoted in the guide, and the spiral is dense enough to saturate to white. Treat the "up to about 1,000,000" in the header as the requested count, and read the `alive` figure to see what your device actually holds. The guide explains that over budget the engine shrinks rings and then refuses layer instances, counted in `ParticleStats::shrunk` and `refused`.

## What does the stats line tell you?

The example prints `ParticleStats` every two seconds. The fields it uses are the ones to watch in any particle-heavy game:

- `alive`: live particles right now, compared with the count you wanted.
- `backend`: `Some(Gpu)` or `Some(Cpu)`; `None` until the renderer has a device, which is why the first line of an unpaced headless run reads `0 alive of 200000 (None backend)`.
- `pool_reserved` and `pool_capacity`: slots reserved by layer instances against the pool size.
- `dispatches` and `draw_calls`: 4 dispatches and 1 draw in the runs here.
- `bytes_uploaded`: about 54 KB in the default run, a tiny amount for 200,000 particles, because the simulation lives on the GPU.
- `refused`: layer instances turned away over budget, 0 in every run above.

For the other half of the story, where the scene is full of ships and not just particles, see the [graphics showcase post](/blog/graphics-showcase-300-ships-100k-particles-rust/), which keeps 100,000 particles alive in a battle.

## Run it and capture the frame

```text
cargo run --release -p particles_stress
PARTICLES=1000000 cargo run --release -p particles_stress
```

`Esc` quits. Without compute shaders (WebGL2) the CPU backend's budget refuses most of the count, per the example header. To render the hero without a window:

```text
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=stress.png SPACE3D_SCREENSHOT_AT_FRAME=150 \
  cargo run --release -p particles_stress --features space3d/test
```

Pick a later frame, like 400, when you want the pool full: the first seconds are the pool filling.

## Watch it

[Advanced Visual Effects with DirectX 11: Compute-Based GPU Particle Systems](https://www.youtube.com/watch?v=fduKhsm3ID8) is a talk on the compute-based design this example uses, in a different API, and [Beyond Emitters](https://www.youtube.com/watch?v=yG4ChOPyC-4) from GDC covers what teams build on GPU particles. The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows this engine, and the game built on it is followed on the [SpaceCorps blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### How do I run more than 262,144 particles?

You request them with `max_particles`, but the guide documents 262,144 as the GPU budget, within the device's buffer limits, and the run here stayed at that figure. Plan for the budget, and use priorities so important effects win; the guide describes `EffectPriority` levels.

### Does a particle system need compute shaders?

For this scale, yes. The GPU backend uses compute; without it the engine picks the CPU backend, with a 16,384 particle budget natively and 8,192 on the web. See the [examples that run in your browser](/blog/examples-run-in-your-browser/).

### Why is the center white?

Additive blending. Particles overlap near the emitters, their colors add, and the sum clips toward white. The tint gradient only shows at the thin edges.

## Try it

Space3d is open source. Read [`src/examples/particles_stress`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/particles_stress/src/main.rs), the [particles guide](/docs/graphics/particles/) and the [graphics guide](/docs/graphics/), see the [wgpu project](https://wgpu.rs) the compute backend runs on, and read about [particle systems](https://en.wikipedia.org/wiki/Particle_system) in general. Questions go to [GitHub](https://github.com/SpaceCorps/Space3d).
