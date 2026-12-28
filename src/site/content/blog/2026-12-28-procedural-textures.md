---
title: Procedural textures in Rust: PBR maps from code
description: Procedural textures in Rust: generate base colour, normal, ORM and emissive maps for lit windows and shop signs, from the Space3d city demo.
date: 2026-12-28
slug: procedural-textures-in-space3d
tags: [daily, procedural, textures, pbr, examples]
image: /img/blog/2026-12-28-procedural-textures.webp
image_width: 1920
image_height: 1080
alt: Lit windows and shop signs from procedural textures above a wet street with parked cars in the Space3d city_demo example
---

Procedural textures in Rust let a game build its surfaces at start-up, with every lit window and shop sign decided by code. The street above is the [`city_demo`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/src/main.rs) example of the [Space3d](https://github.com/SpaceCorps/Space3d) engine: the window patterns and the shopfronts with their signs come out of one Rust file.

That file is [`procgen.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/src/procgen.rs). The demo also uses scanned surfaces for walls and ground, listed in its [asset notes](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/ASSETS.md), so this post is careful about which pixels are generated and which are not.

## What does a generated PBR material contain?

A [physically based material](https://en.wikipedia.org/wiki/Physically_based_rendering) needs more than a colour picture. The demo's `TextureSet` holds four images: base colour, normal, ORM and emissive. ORM packs ambient occlusion, roughness and metalness into the red, green and blue channels, the layout the [glTF specification](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html) uses for roughness and metalness.

The generator does not paint those four images directly. A closure returns a `Texel` for each pixel, with base colour, height, roughness, metalness, occlusion and emission. `Layers::build` collects them and `Layers::finish` turns them into the maps. Each material is therefore one function from a pixel position to a description of the surface.

## How do I make a normal map from a height value?

Height is never uploaded. It exists only so that `finish` can derive a [normal map](https://en.wikipedia.org/wiki/Normal_mapping) from it, using the difference between neighbouring texels:

```rust
let sx = (at(x + 1, y) - at(x - 1, y)) * 0.5 * strength;
let sy = (at(x, y - 1) - at(x, y + 1)) * 0.5 * strength;
let n = Vec3::new(-sx, -sy, 1.0).normalize();
```

The `at` helper wraps coordinates with `rem_euclid`, so the normals at one edge of a tile agree with the other. A mortar line is just a lower height in the brick function; the shading follows without any extra work. The `strength` argument scales the relief, and brick facades ask for more than the others.

## How do I keep noise tileable?

Ordinary [value noise](https://en.wikipedia.org/wiki/Value_noise) does not repeat, so a tiled texture would show a seam. The demo's noise takes a period: the lattice coordinates are wrapped before they are hashed, and `fbm_t` doubles the period along with the frequency at each octave.

```rust
let c = |dx: i32, dy: i32| rnd((xi as i32 + dx).rem_euclid(px), (yi as i32 + dy).rem_euclid(py), seed);
```

The random values come from a small integer [hash function](https://en.wikipedia.org/wiki/Hash_function) with a seed, not from a generator with state. The same position and seed give the same texel on every run, in any order.

## How are facades and shop signs drawn?

A facade texture is 8 window bays wide and 16 floors tall, at 64 texels per bay and floor. There are four kinds: concrete, brick, glass and stone. Each has its own texel function with panel joints, mortar courses, mullions or cornices.

Windows are lit by chance. A hash of the window's cell decides whether it is on, picks one of five warm or cool tints, and sometimes lowers a blind over part of it. In the glass towers, occupancy is chosen per floor, so some storeys are busy and others nearly dark.

For concrete, brick and stone, scanned wall textures are tiled underneath at world scale, and the generated atlas is [alpha masked](https://en.wikipedia.org/wiki/Alpha_compositing) so that only its windows stay opaque. Glass towers use the atlas alone.

The shopfronts are fully generated: eight bays, each with a sign, an awning and either a lit window or a roller shutter. The letters are a [bitmap font](https://en.wikipedia.org/wiki/Computer_font#BITMAP) of 5 by 7 glyphs written as byte columns, spelling names such as CAFE, BOOKS and TEA.

![Procedural textures in a Rust city demo: generated windows and shopfront signs above a wet street with traffic and pedestrians](/img/blog/2026-12-28-procedural-textures-2.webp)

## Which textures need linear colour?

Colour images are stored in [sRGB](https://en.wikipedia.org/wiki/SRGB), while normals and ORM values are plain numbers that must not be converted. The upload in `main.rs` shows the split:

```rust
fn upload(assets: &mut RenderAssets, t: TextureSet) -> Maps {
    Maps {
        base: assets.add_image(t.base),
        normal: assets.add_image_linear(t.normal),
        orm: assets.add_image_linear(t.orm),
        emissive: assets.add_image(t.emissive),
    }
}
```

Using `add_image` for a normal map would bend every surface slightly wrong, a bug that is easy to miss by eye. The [materials guide](/docs/graphics/materials/) lists what each map does.

The demo has one more trick for props such as cars and lamps: a palette atlas of 16 flat material cells, sampled with nearest filtering and no mipmaps. A mesh picks its look by pointing its UVs at the middle of a cell.

The file also generates wet asphalt with cracks and puddles, paving slabs and a gravel roof. In the demo these are fallbacks: `main.rs` tries the scanned asphalt, paving and roof first and calls the generator only if the files are missing. Puddles in the generator are simply patches where roughness drops and the height is flattened.

Generation happens off the frame. The demo hands the facades, the sky and the other textures to `space3d::tasks::spawn_compute` and builds the materials when the tasks finish, so the window keeps drawing while pixels are computed.

To run the demo:

```bash
cargo run -p city_demo --release
```

To capture a frame without a window:

```bash
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=600 cargo run -p city_demo --release --features space3d/test
```

Set `CITY_CAM="x,y,z,tx,ty,tz"` to park the camera. The street pictures here use it, and the overview below is the demo's own flythrough.

![Evening overview of a procedurally built city with thousands of lit windows from generated facade textures](/img/blog/2026-12-28-procedural-textures-3.webp)

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine in motion, and the [city demo runs in your browser](/play/city_demo/). The game built on the engine is covered on the [SpaceCorps blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### Are procedural textures better than image files?

It depends on the surface. Windows and signs suit code, because every one can differ and nothing is downloaded for them. This demo uses scans for brick, concrete and road, where fine natural detail matters.

### Can I change which windows are lit?

Yes. Change the seed for a different pattern, or the probability passed to `lit_window` for a busier or quieter building. The result stays repeatable.

### Where do the buildings that use these textures come from?

They are generated too. The [procedural city post](/blog/procedural-city-generation-in-space3d/) follows the block grid and meshes, and the [custom WGSL shaders post](/blog/custom-wgsl-shaders-in-space3d/) covers the window and road shaders.

## Try it

The code is on [GitHub](https://github.com/SpaceCorps/Space3d). Read the [getting started guide](/docs/getting-started/), then the [graphics guide](/docs/graphics/). Add a ninth shop name to the signs and run the city again.
