---
title: Lightmap baking in Rust: one-bounce light with Space3d
description: How lightmap baking works in Space3d: a Rust baker that computes one diffuse bounce from a coloured wall onto a floor, shown with real engine frames.
date: 2026-12-30
slug: lightmap-baking-in-space3d
tags: [daily, rendering, lighting, examples]
image: /img/blog/2026-12-30-lightmap-baking.webp
image_width: 1920
image_height: 1080
alt: Lightmap baking in Space3d: a terracotta wall tints the tiled floor beside it with warm bounced light
---

Lightmap baking computes slow lighting once and stores it in a texture, so the frame only has to read it. In the picture above, the floor near the terracotta wall has a warm tint. That is light bounced off the wall, baked by the [Space3d](https://github.com/SpaceCorps/Space3d) engine's small Rust baker and applied by the [`surface_study`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-render/examples/surface_study.rs) example.

## What does the baked lightmap change?

This is the same camera and scene without the lightmap:

![Space3d scene without a lightmap: the floor beside the terracotta wall is neutral grey](/img/blog/2026-12-30-lightmap-baking-2.webp)

The wall is there in both frames, but without the bake it has no influence on the floor. Direct lighting only asks what each surface receives from the lamps. [Global illumination](https://en.wikipedia.org/wiki/Global_illumination) also asks what each surface receives from other surfaces.

And this is the texture that carries the difference, the 96 by 96 [lightmap](https://en.wikipedia.org/wiki/Lightmap) the example saves as `indirect.png`, enlarged here:

![The baked lightmap from Space3d: orange light that is brightest along the wall and fades across the floor](/img/blog/2026-12-30-lightmap-baking-3.webp)

The black band on the left is the floor behind the wall. The wall only radiates from its front side, so nothing reaches it. The dotted column next to the wall is most likely the sampling grid showing through, since those texels sit very close to the surface they integrate.

## How do you describe a scene for lightmap baking?

The [baker](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-render-backend/src/lightmap.rs) does not read meshes. You describe the scene as flat rectangles, each a `Patch` with an origin, two edges `u` and `v`, and a radiance. These are the floor and the wall of the example:

```rust
let receiver = Patch {
    origin: Vec3::new(-6., 0., 6.),
    u: Vec3::X * 12.,
    v: Vec3::NEG_Z * 12.,
    radiance: Vec3::ZERO,
};
let wall = Patch {
    origin: Vec3::new(-3., 0., -5.),
    u: Vec3::Y * 3.,
    v: Vec3::Z * 8.,
    radiance: Vec3::new(1.6, 0.24, 0.06),
};
let map = bake(receiver, &[wall], [96, 96], 16).unwrap();
```

The radiance is what the surface sends out after direct lighting: its colour times the incoming light divided by pi. You supply that number. A patch with zero radiance does not light anything, but it still blocks light, so it works as an occluder.

## How does the baker compute the bounce?

For every texel, the baker walks a grid of sample points on each source patch. The last argument, 16, means a 16 by 16 grid. For each sample it takes the cosine at both ends and the distance, the usual terms for [diffuse reflection](https://en.wikipedia.org/wiki/Lambertian_reflectance) between two surfaces, then tests whether another patch is in the way:

```rust
// Both cosines above include one power of distance.
let d2 = ray.length_squared();
light += source.radiance * (cosines / (PI * d2 * d2));
```

The result is clamped to the range 0 to 1 and stored as [sRGB](https://en.wikipedia.org/wiki/SRGB). Invalid geometry, a sample count outside 1 to 64 or a size outside 1 to 4096 returns `None`, not a broken image.

This is one bounce between rectangles, a small relative of [radiosity](https://en.wikipedia.org/wiki/Radiosity_(computer_graphics)). The cost grows quadratically with the number of patches, so it is meant for small scenes, run from a build tool or a compute task and never on the render thread.

## How do I put the lightmap on a mesh?

A lightmap needs [UV coordinates](https://en.wikipedia.org/wiki/UV_mapping) that do not repeat. The paving texture on the floor is tiled four times, so the example gives the plane a second UV set that matches the baked patch:

```rust
let plane = MeshData::plane(12.);
let uv1 = plane.uvs.iter().map(|[u, v]| [*u, 1. - v]).collect();
let mesh = assets.add_mesh_with(plane, MeshExtras::new().with_uvs1(uv1));
```

The texture is loaded with clamp addressing and linear filtering, then attached with a gain of 1:

```rust
surface = surface.with_lightmap(baked, 1.);
```

With a positive gain the map replaces ambient and diffuse environment light on that material. Direct light and specular reflections stay live. The map uses the same slot as the emissive map, so whichever of `with_emissive_map` and `with_lightmap` you call last wins. The [materials documentation](/docs/graphics/materials/) describes the rules.

## How do I run it and capture the frames?

The example renders headless. Give it an output folder and a size:

```sh
cargo run --locked -p space3d-render --example surface_study -- out/surfaces 1920 1080
```

It bakes the map, saves it, loads it back and renders its comparison frames, including `base.png` and `bounce.png` used here. To capture frames from your own app instead, the engine reads `SPACE3D_HEADLESS` and `SPACE3D_SCREENSHOT`, covered in [the headless capture post](/blog/headless-rendering-rust-render-to-png/) and the [testing documentation](/docs/testing/).

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine in motion. You can [run the city demo in your browser](/play/city_demo/), and read about the game built on the engine on the [SpaceCorps blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### Do moving objects get the bounce light?

Not from this map. The blue sphere moves during the capture and is left without a lightmap. The bake covers static surfaces, and the advice is to leave moving objects unlightmapped.

### What happens when a wall or a lamp changes?

The stored texture does not update itself. Bake again when static geometry or lighting changes.

### Can it unwrap a complex model for me?

No. It bakes one rectangular chart at a time and does not unwrap meshes. For light that follows the scene, look at [directional shadows](/blog/directional-shadows-rust-game-engine/), [point lights](/blog/point-lights-in-space3d/) or [image-based lighting](/blog/skybox-image-based-lighting-rust-game-engine/).

## Try it

Read the [baker](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-render-backend/src/lightmap.rs) and the [example](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-render/examples/surface_study.rs) on GitHub, then the [materials documentation](/docs/graphics/materials/) and the [getting started guide](/docs/getting-started/). Change the wall's radiance to another colour, run the example again and watch the floor follow.
