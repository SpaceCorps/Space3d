---
title: 300 Ships and 100k Particles in Rust: Space3d Battle
description: How Space3d renders 300 ships, asteroids, a nebula and up to 100k particles in Rust, and how GraphicsQuality tiers scale the scene from WebGL2 to desktop.
date: 2026-12-05
slug: graphics-showcase-300-ships-100k-particles-rust
tags: [daily, rendering, performance, examples]
image: /img/blog/2026-12-05-graphics-showcase.webp
image_width: 1920
image_height: 1080
alt: Top-down battle of blue, green and orange ships with glowing engine plumes over a purple and blue nebula, with explosions, laser bolts, asteroids, a stats window at top left and two ship preview panels at bottom right in the Space3d graphics_showcase example
---

A Rust game engine proves itself with a crowded scene, and the `graphics_showcase` example is Space3d's: 300 ships, 60 asteroids, a nebula, a shadow-casting sun and about 100,000 particles in a top-down battle. The picture above is one frame rendered headless by the engine on the Medium quality tier, and the stats window in its corner says `60948 (Gpu)` particles, 32 draw calls for the scene and 86 for particles.

This post covers what is in the scene, how one `GraphicsQuality` tier decides how heavy it gets, and what changes between Low and High in two more frames from the same example.

## What is in the Battle scene?

The example is the engine's reference scene, called Battle: 300 ships of three procedural hulls with base color, packed ORM, normal and emissive maps, asteroids, a nebula skybox that doubles as the image-based light, a shadow-casting sun, and the full particle load of engines, afterburner ribbons, held lasers and repair beams, bolts, missiles, explosions with light flashes and warp shockwaves. The look is bloom, AgX punchy and a vignette, and two render-target ship previews sit in the bottom corner (the two framed panels in the picture). The performance guide measures the same scene, and its notes list one material per faction, which makes 9 instanced batches for all the hulls.

The scene is built by the stories crate (`showcase::spawn_battle` and `dress_battle`) and the example wires it up in [`src/examples/graphics_showcase/src/main.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/graphics_showcase/src/main.rs). For the materials and shadows themselves, see the [PBR materials post](/blog/pbr-materials-shadows-rust-game-engine/).

## How does one quality tier control everything?

`GraphicsQuality` sets the performance knobs of every area coherently and, per the [graphics guide](/docs/graphics/), never changes a game's look otherwise: the tonemapper, exposure, grading, bloom intensity and materials stay as authored. The example applies it in one place:

```rust
fn set_quality(ctx: &mut SystemCtx, q: GraphicsQuality) {
    q.apply(ctx.world, ctx.resources);
    let particles = match ctx.resources.get::<Renderer>() {
        Some(r) => ParticleSettings::for_quality_on(q, r.graphics_caps()),
        None => ParticleSettings::for_quality(q),
    };
    *ctx.resources.expect_mut::<ParticleSettings>() = particles;
    let s = ctx.resources.expect_mut::<Showcase>();
    s.quality = Some(q);
    s.scene.quality = q;
    // Prewarm the tier's pipelines on the next frame.
    s.dressed_frames = s.dressed_frames.min(1);
}
```

`apply` writes the frame settings, lighting settings, MSAA, every `PostProcess` and every `DirectionalShadow`. It is lossless: the settings a camera had before the first `apply` are remembered, so switching from Low to High restores what Low turned off. The tier is chosen once a renderer exists, with `GraphicsQuality::recommended_for(renderer)` unless you force one with `SPACE3D_QUALITY`.

## What do Low, Medium, High and Ultra change?

The guide has the full table. The knobs that matter for this scene:

| knob | Low | Medium | High | Ultra |
|---|---|---|---|---|
| render scale | 0.75 | 1 | 1 | 1 |
| shadow map / filter | 1024 / Pcf4 | 2048 / Pcf9 | 2048 / Pcf16 | 4096 / Pcf16 |
| bloom mips / max mip height | 4 / 270 | 6 / 540 | 7 / 720 | 8 / 720 |
| particles | CPU 16k (8k web) | GPU 262k (65k mobile) | GPU 262k | GPU 262k |

Low also turns off auto exposure, chromatic aberration and film grain, and it uses the Classic shading model where the others use Standard. `recommended_for` picks Low on WebGL2 or GL, without float targets or without compute, High on discrete GPUs and Medium otherwise; Ultra is never recommended and is a menu choice for big GPUs. The hero frame ran on `Medium on Apple M6 (Metal)`, which is the line the example prints at startup.

![Graphics showcase on the Low tier: a nebula with blue, green and orange ships, 4196 CPU particles and the stats window showing 38 MB of render targets](/img/blog/2026-12-05-graphics-showcase-2.webp)

The picture above is `SPACE3D_QUALITY=low`: the stats window shows `4196 (Cpu)` particles, 13 render passes and 38 MB of targets, against 16 passes and 154 MB on Medium. Low renders at 0.75 scale, so the picture is softer.

![Graphics showcase on the High tier: 98819 GPU particles, 18 render passes and 154 MB of targets over a purple nebula with ships and explosions](/img/blog/2026-12-05-graphics-showcase-3.webp)

On `SPACE3D_QUALITY=high` the same battle has `98819 (Gpu)` particles and 18 render passes. That is where "100k particles" comes from, and the guide's measured table for the Battle puts High near 101,800 live particles.

## How does it avoid stalls while loading?

The content is generated off the frame with `spawn_compute`, once the tier is known: larger maps and sky for higher tiers. The battle simulates from the first frame and gets its hulls, rocks and sky when the task is done; after that the tier's pipelines are built ahead of use with `GraphicsQuality::prewarm_request`. The sky face is capped at 1024 in the example because, as its comment says, a 2048 HDR sky is 200 MB. The headless run renders two seconds of battle, writes the picture and exits, and the HUD shows `content: ready` once the task is done. This follows the engine's rule that heavy work belongs on the compute pool, not on a frame.

## What does the Battle cost?

The [performance guide](/docs/performance/) records a measurement of the Battle at 1920 by 1080 headless on an Apple M4 Max with Metal, 240 warm-up frames, medians of 60 frames: High 1.49 ms of GPU frame with 19 render passes and 133.5 MB of targets, Medium 1.39 ms, Low 0.71 to 0.75 ms. The gate for the scene is a total GPU time of 3.0 ms or less and a CPU `render_frame` of 1.5 ms or less. These numbers are the guide's, from a different machine than the one that made the pictures here, so treat them as a reference and not as a promise for your hardware. The same page explains how to draw many things with few draw calls, which is why 300 ships stay cheap. In the example's stats window, the scene itself is 32 draw calls.

## How do you run it and capture frames?

```text
cargo run -p graphics_showcase --release
SPACE3D_QUALITY=ultra cargo run -p graphics_showcase --release
```

The keys are `Q` for the next quality tier, `1` bloom, `2` shadows, `3` image-based lighting, `4` distortion, `5` post-processing, `C` follow a ship or battle view, arrows or `WASD` to pan, the mouse wheel or `+`/`-` to zoom, `G` for GPU timings and `Esc` to quit. To render the hero without a window:

```text
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=battle.png \
  cargo run -p graphics_showcase --release --features space3d/test
```

The example writes the capture after 120 frames of dressed battle. On the web the example takes the WebGL2 path (Low) or WebGPU (Medium or High), served with `cargo run -p space3d-cli -- serve`; see also [every example now runs in your browser](/blog/examples-run-in-your-browser/).

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine running, and the [SpaceCorps blog](https://play.spacecorps.tech/blog/) follows the game built on it. For the idea behind drawing hundreds of identical hulls cheaply, [GPU Instancing explained](https://www.youtube.com/watch?v=xarFKnATwVs) is a short walkthrough, and the [instancing post](/blog/instancing-million-cubes-rust-wgpu/) shows Space3d pushed to a million instances.

## Questions developers ask

### How many particles can the engine draw?

The GPU backend budget is `ParticleSettings::max_particles`, 262,144 on desktop and 65,536 on Android and iOS, per the [particles guide](/docs/graphics/particles/). The Battle itself peaks near 100,000 live particles on High. Read the [particle effects post](/blog/particle-effects-rust-space-battle/) for how each effect is spawned.

### Does it run on WebGL2?

Yes, on the Low tier with CPU particles (16k native, 8k on the web), as the example header says: WebGL2 picks Low and WebGPU picks Medium or High. You can test any path on any GPU with `FrameSettings::downlevel` per the guide.

### Which post-processing does the scene use?

Bloom, AgX punchy and a vignette. The [post-processing post](/blog/post-processing-bloom-agx-film-grain-rust/) explains each of them with before and after frames.

## Try it

Space3d is open source. Read [`src/examples/graphics_showcase`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/graphics_showcase/src/main.rs), the [graphics guide](/docs/graphics/) and the [performance guide](/docs/performance/), see the [wgpu project](https://wgpu.rs) behind the renderer, and report problems on [GitHub](https://github.com/SpaceCorps/Space3d).
