---
title: Procedural vegetation in Rust: an instanced jungle
description: Procedural vegetation in Rust: scatter a jungle with jittered grids, clearance rules, noise patches and instancing in the Space3d engine.
date: 2026-12-26
slug: procedural-vegetation-in-space3d
tags: [daily, procedural, vegetation, instancing, examples]
image: /img/blog/2026-12-26-procedural-vegetation.webp
image_width: 1920
image_height: 1080
alt: A jungle trail lined with ferns, red heliconia flowers, palms and tall trunks leading to a ruin, rendered by the Space3d jungle_shooter example
---

Procedural vegetation is how you fill a forest without placing every plant by hand: build a handful of meshes once, then scatter thousands of copies with rules. The trail above is from [`jungle_shooter`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/main.rs), an example of the [Space3d](https://github.com/SpaceCorps/Space3d) engine in Rust. Its ferns, palms, broad leaves and trunks are all placed by code.

This post reads [`flora.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/flora.rs), the file that grows the forest. The game around it has its own [overview post](/blog/procedural-jungle-shooter-rust-engine-overgrowth/), and the light between the trunks is covered in the [volumetric light shafts post](/blog/volumetric-light-shafts-in-space3d/).

## How does procedural vegetation get placed?

Every layer uses the same function: a grid with each point pushed off its cell by a random amount, limited to a ring around the middle of the map.

```rust
fn scatter(rng: &mut Rng, inner: f32, outer: f32, spacing: f32, mut f: impl FnMut(&mut Rng, f32, f32)) {
    let n = (outer / spacing).ceil() as i32;
    for j in -n..=n {
        for i in -n..=n {
            let x = (i as f32 + rng.range(-0.45, 0.45)) * spacing;
            let z = (j as f32 + rng.range(-0.45, 0.45)) * spacing;
            let r = (x * x + z * z).sqrt();
            if r >= inner && r < outer {
                f(rng, x, z);
            }
        }
    }
}
```

The [jitter](https://en.wikipedia.org/wiki/Jitter) breaks up the rows while the grid keeps the coverage even, so you get neither an orchard nor bare patches. The closure decides what grows at each point, or whether anything does.

Spacing sets the character of a layer. Giant trees use 21 metres, mid-storey trees 8.6, palms 9.5, boulders 6.5, shrubs 4.6, ferns 2.35 and grass 1.25. The last three are divided by the square root of a density factor, along with the other small plants.

## What keeps plants off the paths?

Each closure starts with a list of reasons to skip a point: too close to a flattened pad, the stream, the trail or a ruin. Larger plants also ask a list of standing trunks whether there is room:

```rust
struct Taken(Vec<(Vec2, f32)>);

impl Taken {
    fn free(&self, p: Vec2, r: f32) -> bool {
        self.0.iter().all(|&(q, s)| p.distance_squared(q) > (r + s) * (r + s))
    }
}
```

The order matters. Giants are placed first and claim the most room, then trees, palms, logs and boulders. The understory comes after and fills what is left.

Some plants have preferences. Palms are likely near the stream and around the plaza and rare elsewhere. Calathea, shrubs, ferns and grass read a [fractal noise](https://en.wikipedia.org/wiki/Fractal_noise) value and only grow where it passes a threshold, which gives clumps and clearings. Ferns and grass shrink towards the trail, and boulders, ferns, grass and mushrooms lean with the slope of the ground.

![A large buttressed tree trunk with broad-leaved plants and ferns on reddish soil, palms and hazy forest behind, rendered by the Space3d jungle_shooter example](/img/blog/2026-12-26-procedural-vegetation-2.webp)

## Why does the trail edge look so dense?

A uniform scatter leaves thin margins exactly where the player looks. Two extra passes fix that. The first adds small clusters of ferns and grass around the foot of each nearby trunk. The second runs a fine grid, 0.76 metres apart, along the trail and the waterline, mixing calathea, ferns and grass, with smaller plants nearest the path.

The floor gets its own layer too: windrows of folded leaves and twigs beside the trails, plus red heliconia flowers. These are built as meshes that follow the terrain triangles, because sampling the continuous height field left small debris hanging in the air.

The plant shapes come from two places. Trees, palms, logs, boulders and mushrooms are generated in code. Grass, ferns, shrubs and calathea load embedded [glTF](https://registry.khronos.org/glTF/) meshes, and a tuft of grass is assembled from five of the blade shapes.

## How are thousands of plants drawn?

The forest does not spawn an entity per plant. In [`world.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/world.rs) the placements of each kind are grouped into squares 56 metres on a side. Each square gets one static instance buffer, and every mesh part of that kind draws from it as an `InstancedMesh`. Each square is culled on its own, so forest behind the camera can be skipped.

This is [geometry instancing](https://en.wikipedia.org/wiki/Geometry_instancing): one mesh, many transforms and tints. Ferns, grass, mushrooms and the far wall of trees receive shadows but do not cast them. A run of the example at the Medium tier on an Apple M6 printed 18210 plants. The [instancing post](/blog/instancing-million-cubes-rust-wgpu/) covers the technique on its own, and the [graphics guide](/docs/graphics/) lists the draw paths.

![The jungle canopy seen from above with tall overgrown tower frames rising through the leaves to the horizon, rendered by the Space3d jungle_shooter example](/img/blog/2026-12-26-procedural-vegetation-3.webp)

## Is the forest the same every time?

It is. The generator is a [seeded pseudorandom](https://en.wikipedia.org/wiki/Pseudorandom_number_generator) one, and the main pass starts from a fixed value. A test grows the forest twice and compares the instance counts.

Density changes with the quality tier: 0.35 on Low, 0.65 on Medium, 1.0 on High and 1.15 above that. It thins or thickens the small plants only. Trunks, and therefore collisions, stay where they are, and another test checks that the number of solids matches between densities. A player on a slow machine hides behind the same tree as a player on a fast one. See [quality tiers](/blog/graphics-quality-tiers-rust-low-medium-high-ultra/) for how the tiers work, and the [procedural city](/blog/procedural-city-generation-in-space3d/) for the same seeded approach applied to buildings.

To run the jungle:

```bash
cargo run -p jungle_shooter --release
```

To capture one frame without a window:

```bash
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=900 cargo run -p jungle_shooter --release
```

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine in motion, and you can [walk the jungle in your browser](/play/jungle_shooter/). The game built on the engine is covered on the [SpaceCorps blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### Why a jittered grid instead of pure random points?

Independent random points cluster and leave holes. A jittered grid keeps about one candidate per cell, so spacing is a setting you can reason about, and the rules then thin it where plants should not be.

### Where do the collisions come from?

The same pass that places a trunk, log or large boulder near the play area adds a solid for it. Ferns and grass add none, so the player walks through them.

### Can I reuse this for another biome?

The pattern carries over: meshes per kind, a `scatter` call with a spacing and a set of skip rules, then instance buffers per square. The kinds, noise thresholds and clearances are specific to this jungle and are the parts to change.

## Try it

The code is on [GitHub](https://github.com/SpaceCorps/Space3d), and the [getting started guide](/docs/getting-started/) sets up a project. Open [`flora.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/flora.rs), change one spacing value and run it again to see what that layer contributes.
