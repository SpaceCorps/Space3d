---
title: Clear coat and parallax mapping in Rust with Space3d
description: Add clear coat paint and parallax mapping to Rust materials in Space3d, with real frames from the surface_study example and the code that drew them.
date: 2026-12-30
slug: clear-coat-parallax-mapping-in-space3d
tags: [daily, rendering, materials, examples]
image: /img/blog/2026-12-30-clear-coat-parallax-mapping.webp
image_width: 1920
image_height: 1080
alt: Clear coat on a blue sphere in Space3d, showing a sharp highlight inside a softer one above a tiled floor
---

Clear coat and parallax mapping are two small material controls that change how a surface reads without adding triangles. The frame above comes from the [`surface_study`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-render/examples/surface_study.rs) example of the [Space3d](https://github.com/SpaceCorps/Space3d) engine, written in Rust on [wgpu](https://wgpu.rs/). The blue sphere has a clear coat: look for the small bright [highlight](https://en.wikipedia.org/wiki/Specular_highlight) inside the wider, softer one.

Both controls are off by default. According to the [materials documentation](/docs/graphics/materials/), they were suggested by Moel Saka, a Space3d contributor.

## What does clear coat add to a material?

Here is the same scene without the coat:

![Space3d surface study without clear coat: the blue sphere has one soft highlight](/img/blog/2026-12-30-clear-coat-parallax-mapping-2.webp)

The paint underneath is a fairly rough surface, so its highlight is broad. A clear coat adds a second, glossy layer on top, which is how car paint or lacquered wood behaves. In the example the whole change is one call:

```rust
let paint = Material::srgb(0.15, 0.37, 0.67).with_metallic_roughness(0.34, 0.56);
```

```rust
if on("coat") {
    finish = finish.with_clear_coat(1., 0.19);
}
```

The first argument of [`with_clear_coat`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-render-data/src/components.rs) is the weight and the second is the perceptual roughness of the coat, both from 0 to 1. Here the coat is at full weight with roughness 0.19, over a base of roughness 0.56. The base keeps its own roughness, so you see both highlights at once.

## How does the clear coat shader share the light?

The coat is a dielectric layer using the GGX model, with an index of refraction of 1.5. In the [forward shader](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-render-pipeline/src/shaders/forward.wgsl), written in [WGSL](https://www.w3.org/TR/WGSL/), the direct light ends like this:

```wgsl
return substrate * (1.0 - coat * f) + coat * gloss;
```

`f` is the [Schlick approximation](https://en.wikipedia.org/wiki/Schlick%27s_approximation) of [Fresnel reflection](https://en.wikipedia.org/wiki/Fresnel_equations), starting at 0.04. What the coat reflects is taken away from the layer below, so adding the coat does not simply pile light on top. The coat responds to directional and point lights, and to the environment map when there is one. This example has no environment map, so the effect you see comes from its single directional light.

If one mesh needs both glossy and matte parts, `with_vertex_coat_mask()` lets vertex alpha control the coverage. The city demo uses it so that a car body can be coated while its wheels are not.

## How does parallax mapping fake depth?

A [normal map](https://en.wikipedia.org/wiki/Normal_mapping) changes how light falls on a flat surface, but the pattern does not shift as you look across it. [Parallax mapping](https://en.wikipedia.org/wiki/Parallax_mapping) does shift it. This frame turns it on for the floor:

![Space3d parallax mapping on a tiled floor: the joints look recessed between raised slabs](/img/blog/2026-12-30-clear-coat-parallax-mapping-3.webp)

Compare the near joints with the previous picture. They now look like grooves with sides, because the shader traces the view ray through a height field and samples the textures where the ray first hits it. This is the technique usually called [parallax occlusion mapping](https://en.wikipedia.org/wiki/Parallax_occlusion_mapping).

Space3d reads the height from the alpha channel of the normal map, where white is the top and black the bottom:

```rust
normal.set(x, y, [bevel(u), bevel(63 - v), 240, h]);
```

```rust
if on("relief") {
    surface = surface.with_parallax(0.026);
}
```

The depth is a fraction of one texture tile, capped at 0.15. The example generates a 256 by 256 paving texture in code, with bevelled edges, and repeats it four times in each direction.

## When should you use parallax mapping?

The documented limits tell you where it works:

- The trace uses 8 to 24 steps plus an initial sample, and fades at grazing angles and with distance.
- Silhouettes and shadow geometry stay unchanged, so the edge of the floor is still a straight line.
- Unlit and alpha-tested surfaces skip it, and turning normal maps off turns the trace off too.
- Use repeating textures with mipmaps, and avoid texture atlases without gutters.

That makes it a fit for paving, brick joints and panel seams seen on large flat areas. It is a poor fit when the relief has to stick out against the sky, where real geometry is needed. High depth values can make narrow seams look ridged at ground level.

## How do I run the clear coat example?

The example renders without a window and takes an output folder, a width and a height:

```sh
cargo run --locked -p space3d-render --example surface_study -- out/surfaces 1920 1080
```

It writes `base.png`, `coat.png`, `relief.png`, `bounce.png`, `focus.png`, `motion.png` and `all.png`. The pictures in this post are the first three.

You can also try both controls in the city demo and capture a frame headless:

```sh
CITY_COAT=0.8 CITY_PROCEDURAL_PAVING=1 CITY_PARALLAX=0.008 SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=120 cargo run -p city_demo --release
```

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine in motion. The [city demo runs in your browser](/play/city_demo/), and the game built on the engine is covered on the [SpaceCorps blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### Is this the glTF clear coat extension?

This example sets the coat from code. The idea is the same as in [KHR_materials_clearcoat](https://github.com/KhronosGroup/glTF/blob/main/extensions/2.0/Khronos/KHR_materials_clearcoat/README.md), which describes a coating layer for glTF materials, but the post makes no claim about importing that extension.

### Do clear coat and parallax work together?

Yes. They are separate settings on a material, and the example's `all` frame turns on both, together with its lightmap and camera effects. In that frame the coat is on the sphere and the parallax is on the floor.

### How is this different from the PBR basics?

Metallic and roughness describe the base surface, covered in [the PBR materials post](/blog/pbr-materials-shadows-rust-game-engine/) and [the materials guide](/blog/materials-guide-in-space3d/). Clear coat is an extra layer on top of that base. For making textures in code, see [the procedural textures post](/blog/procedural-textures-in-space3d/).

## Try it

Read the [example source](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-render/examples/surface_study.rs) on GitHub and the [materials documentation](/docs/graphics/materials/). If you are new to the engine, start with the [getting started guide](/docs/getting-started/), then change the coat roughness and compare the highlights.
