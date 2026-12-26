---
title: Graphics Quality Tiers in Rust: Low, Medium, High, Ultra
description: How Space3d's GraphicsQuality presets scale one battle scene from WebGL2 to discrete GPUs: render scale, MSAA, bloom, shadows, IBL and particles, per tier.
date: 2026-12-07
slug: graphics-quality-tiers-rust-low-medium-high-ultra
tags: [daily, rendering, quality, performance, examples]
image: /img/blog/2026-12-07-quality-tiers.webp
image_width: 1920
image_height: 1080
alt: A top-down space battle at the High quality tier with green and orange ships, blue engine trails, lasers and orange explosions over a purple nebula, with two ship previews in the corner and a Graphics overlay at top left, rendered by the Space3d graphics_showcase example
---

Graphics quality tiers solve a practical problem: one game has to run on a WebGL2 laptop tab and on a discrete GPU, and nobody wants to maintain four sets of settings. Space3d's answer is `GraphicsQuality`, an enum with `Low`, `Medium`, `High` and `Ultra` that sets the performance knobs of every area together. The picture above is the `graphics_showcase` battle at High, rendered headless by the engine, and the pictures below show the same scene at the other tiers, with the example's own overlay in each frame.

This post covers what each tier changes, how a tier is picked for a device, what the overlay numbers in the captures say, and how to force a tier yourself.

## What does a quality tier change?

Everything that costs time, and nothing that decides the look. The [graphics guide](/docs/graphics/) states the rule: a tier never changes tonemapper, exposure, grading, bloom intensity or materials. It changes how much work the same look takes:

- Render scale of the primary target: 0.75 at Low, 1 elsewhere.
- Anti-aliasing: Low uses no MSAA with FXAA Low; Medium uses 4x MSAA on tile-based GPUs and otherwise 1 sample with FXAA Medium; High and Ultra use 4x.
- Bloom: 4, 6, 7 and 8 mip levels from Low to Ultra, with a maximum mip height of 270, 540, 720 and 720.
- Auto exposure, chromatic aberration and film grain: off at Low, as authored above it.
- Shadow map and filter: 1024 with Pcf4 at Low, 2048 with Pcf9 at Medium, 2048 with Pcf16 at High, 4096 with Pcf16 at Ultra.
- Image-based lighting bake: specular size 128, 256, 512, 512 and 32, 64, 128, 256 samples.
- Shading model: Classic at Low, Standard above it.
- Particles: the CPU backend with a 16k budget (8k on the web) at Low, the GPU backend with 262k (65k on mobile) from Medium up.

Ultra is never recommended. It is High plus a 4096 pixel shadow map, one wider bloom level and a finer environment bake, an explicit menu choice for big GPUs.

## How is a tier picked for a device?

By `GraphicsQuality::recommended_for(renderer)`. It returns Low on the GL backend, without float render targets or without compute (the GPU particle backend needs compute), High on a discrete GPU and Medium for everything else: integrated, Apple, mobile and software adapters. That function is tested in [`quality.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-render-backend/src/quality.rs) with one case per rule, and `GraphicsQuality::default()` is Medium. The showcase picks like this once a renderer exists:

```rust
let q = quality_from_env().unwrap_or_else(|| GraphicsQuality::recommended_for(renderer));
println!(
    "graphics_showcase: {} on {} ({:?}); keys: Q tier, 1 bloom, 2 shadows, 3 IBL, 4 distortion, 5 post, C follow, G timings",
    q,
    renderer.capabilities().adapter.name,
    renderer.capabilities().adapter.backend
);
set_quality(ctx, q);
```

`SPACE3D_QUALITY=low|medium|high|ultra` forces a tier on native builds, and `Q` cycles through them at runtime. The source is [`src/examples/graphics_showcase/src/main.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/graphics_showcase/src/main.rs).

## How do you apply a tier?

Two calls. `q.apply(world, resources)` sets the frame settings, lighting settings, MSAA, every `PostProcess` and the sun's `DirectionalShadow`, and the particles get their own settings for the device:

```rust
fn set_quality(ctx: &mut SystemCtx, q: GraphicsQuality) {
    q.apply(ctx.world, ctx.resources);
    let particles = match ctx.resources.get::<Renderer>() {
        Some(r) => ParticleSettings::for_quality_on(q, r.graphics_caps()),
        None => ParticleSettings::for_quality(q),
    };
    *ctx.resources.expect_mut::<ParticleSettings>() = particles;
    // ...
}
```

`apply` is lossless: the post settings a camera had before the first call are remembered, so switching from Low back to High restores the chromatic aberration Low turned off. Cameras and lights spawned later take the tier with `q.post_for(post, msaa)` and `q.shadow(shadow)`. A game with its own setting names maps them to tiers, as the [migration guide](/docs/graphics/migration/) describes for SpaceCorps2027.

## What do the captures show?

The same battle, frame 600, 1920 by 1080, on the Apple M6 Metal GPU of the capture machine. The frames are not pixel-matched pairs, because the battle simulates while it renders and ships and explosions are not in the same places in each capture, but the overlay in the top left says what the tier did. These are the four overlays side by side, cropped from the real frames:

![The Graphics overlay of the Space3d graphics_showcase example at Low, Medium, High and Ultra, showing particles, draw calls, render passes and target memory for each tier](/img/blog/2026-12-07-quality-tiers-3.webp)

| tier | particles | draw calls | render passes | targets |
|---|---|---|---|---|
| Low | 4,607 (Cpu) | 32 + 58 particles | 13 | 38 MB |
| Medium | 61,092 (Gpu) | 32 + 90 particles | 16 | 154 MB |
| High | 101,983 (Gpu) | 32 + 90 particles | 18 | 154 MB |
| Ultra | 102,000 (Gpu) | 32 + 94 particles | 20 | 205 MB |

Read the table as one machine's counters in one frame, not as a benchmark. The pattern follows the preset table: Low runs particles on the CPU and keeps targets small, Medium switches to the GPU backend, High and Ultra add passes, and Ultra shows the most target memory and the most passes. The 300 ship, 100k particle scene itself is described in the [graphics showcase post](/blog/graphics-showcase-300-ships-100k-particles-rust/).

![The Space3d graphics_showcase battle at the Low quality tier: green and orange ships over a purple nebula with blue engine trails and lasers](/img/blog/2026-12-07-quality-tiers-2.webp)

![The Space3d graphics_showcase battle at the Ultra quality tier with the same ships, lasers and explosions over the nebula and a Graphics overlay at top left](/img/blog/2026-12-07-quality-tiers-4.webp)

## What happens on WebGL2?

Every feature has a path without compute shaders and without storage buffers in vertex shaders, so the same scene runs on WebGL2 at Low. The guide groups devices in four classes: A (native Vulkan, Metal, DX12 and WebGPU), B (WebGL2 with float color buffers), C (WebGL2 without them) and D (GLES 3.1 on Android). Bloom is off on class C, the particles use the CPU backend on B and C, and GPU timings are not available there. To test those paths on any GPU, `FrameSettings::downlevel` takes a `DownlevelOverride`, and `DownlevelOverride::webgl2()` forces no float targets, no compute and no read-only depth together; `recommended` then returns Low on any device. The [wasm post](/blog/rust-game-in-the-browser-wasm-webgpu-webgl2/) shows the web build side, and the [post-processing post](/blog/post-processing-bloom-agx-film-grain-rust/) covers the effects the tiers switch.

## What does it cost?

The guide records gates for the Battle on its dev machine (Apple M4 Max, Metal, 1080p, release): a GPU frame of 1.49 ms at High against a 3.0 ms budget, and frame and post targets of 133.5 MB against 220 MB. The [performance guide](/docs/performance/) keeps the per-tier history. The measured numbers there are the engine's own, from that machine, so treat them as a way to compare tiers, not as a promise for your hardware.

## Run it, and capture a tier

```text
cargo run -p graphics_showcase --release
SPACE3D_QUALITY=ultra cargo run -p graphics_showcase --release
SPACE3D_QUALITY=low SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=low.png SPACE3D_SCREENSHOT_AT_FRAME=600 \
  cargo run -p graphics_showcase --release --features space3d/test
```

Frame 600 gives the content task time to finish: at frame 120 the higher tiers still say "generating" in the overlay, because larger tiers generate larger maps and a larger sky off the frame. The capture plugin is the one used by the [golden screenshot tests](/blog/deterministic-simulation-and-golden-screenshot-tests/).

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the renderer at work. For background, [multisample anti-aliasing](https://en.wikipedia.org/wiki/Multisample_anti-aliasing) and [FXAA](https://en.wikipedia.org/wiki/Fast_approximate_anti-aliasing) explain the AA choices per tier, and [wgpu](https://wgpu.rs) is the graphics API layer. The [SpaceCorps blog](https://play.spacecorps.tech/blog/) follows the game that uses these presets.

## Questions developers ask

### Which tier should my game ship as the default?

The one `recommended_for` returns for the device, then let the player override it. Ultra is never recommended; it is for players who choose it.

### Does a lower tier change how my game looks?

It changes cost, not authored look: tonemapper, exposure, grading, bloom intensity and materials stay as you set them. What you do see is lower resolution at Low (render scale 0.75), softer shadows, fewer bloom levels and fewer particles.

### Can I test the WebGL2 path on my desktop GPU?

Yes. Set `FrameSettings::downlevel` to `DownlevelOverride::webgl2()`; the guide also lists showcase stories under it (`Engine/Showcase/WebGL2 Battle`).

## Try it

Space3d is open source. Read [`graphics_showcase`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/graphics_showcase/src/main.rs), the [graphics guide](/docs/graphics/) and the [performance guide](/docs/performance/), see the [platforms guide](/docs/platforms/) for the mobile side, and open an issue on [GitHub](https://github.com/SpaceCorps/Space3d) if a tier misbehaves on your device.
