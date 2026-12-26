---
title: Screen-Space Distortion in Rust: Shockwave and Haze
description: Screen-space distortion in Rust with Space3d: a DistortionMaterial ring for a warp shockwave and noise strips for engine heat haze, from the post_processing example.
date: 2026-12-16
slug: screen-space-distortion-rust-shockwave-heat-haze
tags: [daily, rendering, distortion, post-processing, examples]
image: /img/blog/2026-12-16-screen-distortion.webp
image_width: 1920
image_height: 1080
alt: A faint blue ring with colored fringes bending the purple nebula behind three grey ships and a copper planet in the Space3d post_processing example
---

Screen-space distortion in Rust takes one component in Space3d: a `DistortionMaterial` on a mesh. The picture above is a frame from the [`post_processing` example](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/post_processing/src/main.rs), rendered headless by the engine itself with bloom and distortion on. The faint ring right of the middle is a warp shockwave: the nebula and stars under it are pushed outward, and the colored fringes on the ring come from the chromatic split of the distortion.

This post shows how the example builds the shockwave and the heat haze behind the ship engines, what the buffer behind it is, and what it costs. It is the companion to the [post-processing overview](/blog/post-processing-bloom-agx-film-grain-rust/), which covers the whole stack; this one is only about the distortion pass.

## What is screen-space distortion?

A distortion effect does not draw a color. It draws an offset: how far the picture should be bent at that pixel. The [post-processing guide](/docs/graphics/post/) calls the things that draw offsets *writers*, and gives two typical ones: a heat haze behind an engine and a shockwave ring expanding from a warp arrival or an explosion. Writers draw into a distortion buffer, and the composite pass then shows, at each pixel, the scene from where the buffer points. It is not refraction of the scene color: the docs list that as a limitation.

Offsets are measured in view heights (1.0 is the height of the view), so an effect looks the same at 720p and 4K. Each axis holds up to plus or minus 0.0625 view heights, and overlapping writers saturate there instead of wrapping around.

## How does the example build the shockwave?

The ring is one plane with a `DistortionMaterial` in `Radial` mode. This is the real spawn from the example:

```rust
let center = Vec3::new(3.5, -1.0, -2.0);
ctx.world.spawn((
    Transform::from_xyz(center.x, center.y, center.z),
    Mesh3d(plane),
    DistortionMaterial {
        strength: 0.05,
        mode: DistortionMode::Radial { inner: 0.3, outer: 0.5 },
        ..DistortionMaterial::default()
    },
    Shockwave { center, period: 4.0 },
));
```

`Radial { inner, outer }` is a smooth ring between two radii in the mesh's UV space; pixels under it look toward the UV center, so the image is pushed outward by up to `strength` halfway between the radii. The animation is a system that grows the plane and fades the strength once every four seconds:

```rust
let progress = (t / wave.period).fract();
transform.translation = wave.center;
transform.scale = Vec3::splat(1.0 + 12.0 * progress);
material.strength = 0.05 * (1.0 - progress);
```

The plane starts at scale 1 and ends at scale 13 while the strength falls from 0.05 to 0. Nothing else is needed: no shader, no render target, no node.

![A cropped comparison of the shockwave ring: the same nebula without distortion on the left and with the ring bending it on the right](/img/blog/2026-12-16-screen-distortion-2.webp)

The crop above is the same spot rendered twice, with `SPACE3D_POST_EFFECTS=1` on the left and `1,8` on the right. Only the ring and its fringe differ; the stars outside it are where they were. The example comment says why the ring sits below the ships: "scene depth keeps them sharp".

## How is the engine heat haze made?

Behind each fighter the example spawns two thin strips, one per nozzle, as children of the ship:

```rust
DistortionMaterial {
    strength: 0.004,
    scroll: Vec2::new(0.0, -1.2),
    ..DistortionMaterial::default()
},
```

This is the `Normal` mode, the default. Without a texture the offset comes from the built-in value noise (two octaves, 3 and 7 cells per UV unit), and `scroll` moves it with render time. The guide keeps a rule of thumb for it: a shimmer is a few pixels, and 0.004 view heights is 4 px at 1080p, so keep haze at a `strength` of 0.003 to 0.005. There is also a size cap, because the strength is in view heights and a thin strip could otherwise bend the image by more than its own width: a `Normal` writer bends it by at most 0.12 of half the narrower on-screen extent of its UV square with the built-in noise.

Because `scroll` runs on `FrameInfo::time`, the haze is deterministic: a replay or two calls of `render_to_image` give the same picture. That is what lets the [headless capture post](/blog/headless-rendering-rust-render-to-png/) make comparison frames you can trust.

![A cropped comparison of a ship and a green laser bolt without distortion on the left and with the heat haze strips on the right](/img/blog/2026-12-16-screen-distortion-3.webp)

## How do I switch it on and off per camera?

Distortion is a setting of the camera's `PostProcess`. The example's `Effects::post` function sets two fields:

```rust
p.distortion.enabled = distortion;
p.distortion.chromatic = 0.4;
```

`Distortion::chromatic` splits the spectrum: red and blue are looked up at (1 - c) and (1 + c) times the offset, which gives the colored edge on the ring. `Distortion::strength` scales every offset of the camera. Key `8` in the example toggles `enabled` at run time. The feature is on by default and free while nothing writes: with no writer in view there is no Distortion pass and no extra composite tap, and the guide says the images are then bit-identical to a camera without it. The example prints this in its once-per-second report, with the number of distortion passes.

## What does distortion cost?

The docs give numbers measured on the development machine with the post benchmark at 1080p: three writers covering about a third of the frame, two shockwaves and a haze, add 27 microseconds of GPU throughput over bloom, and the pass's own timestamp reads 0.05 ms. The buffer is one `Rgba8Unorm` texture per post group at half resolution by default, 2.1 MB at 1080p and 8.3 MB at full resolution. These are the guide's figures for its test scene, not a promise for yours; the [frame budget post](/blog/frame-budget-in-space3d/) shows how to measure your own with the GPU timings (key `G` in the example).

Platforms matter in one place: on WebGL2 with MSAA a writer is not occluded by scene depth, because GLES 3.0 cannot sample multisampled depth. The [quality tiers post](/blog/graphics-quality-tiers-rust-low-medium-high-ultra/) explains which tiers run which settings.

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine in motion, and the [SpaceCorps game blog](https://play.spacecorps.tech/blog/) follows the game built on it, which uses warp shockwaves in its battles. For background on the physics being imitated, see [heat haze](https://en.wikipedia.org/wiki/Heat_haze) and [shock waves](https://en.wikipedia.org/wiki/Shock_wave); the chromatic fringe is explained in [chromatic aberration](https://en.wikipedia.org/wiki/Chromatic_aberration).

## Questions developers ask

### Can particles write distortion too?

Yes. The guide says particle layers with `SpriteTarget::Distortion` write into the same buffer, and any `RenderNode` can write distortion by registering a slot in the `Distortion` render phase. The [custom render nodes post](/blog/custom-render-nodes-rust-wgpu-depth-tint/) shows the node API, and the [particles post](/blog/particle-effects-rust-space-battle/) covers the particle side.

### Are transparent objects in front of a writer distorted?

Yes, by design of the limitation: transparent draws in front of a writer, such as particles and blended meshes, are part of the scene color, so they are distorted as well. Closer opaque geometry is not dragged over the background, because a foreground guard drops a writer fragment whose offset would look at closer depth.

### Is there a limit to how far it can bend the image?

Offsets are capped at 6.25 percent of the view height per axis, and a writer that needs more saturates. Keep heat haze at a few pixels and use `strength` around 0.05 for a ring, as the example does.

## Try it

Clone the engine from [GitHub](https://github.com/SpaceCorps/Space3d), run the example with `cargo run -p post_processing --release` and press `8` to toggle the distortion while the ring expands. Capture your own frame headless with:

```bash
SPACE3D_HEADLESS=1920x1080 SPACE3D_POST_EFFECTS=1,8 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=60 cargo run -p post_processing --release
```

The references are the [graphics docs](/docs/graphics/), the [post-processing guide](/docs/graphics/post/) and the [frame guide](/docs/graphics/frame/); the engine is written in [Rust](https://www.rust-lang.org) on [wgpu](https://wgpu.rs).
