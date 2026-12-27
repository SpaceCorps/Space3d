---
title: Procedural terrain in Rust: one height function
description: Procedural terrain in Rust from one height function: noise layers, flattened building pads, a stream bed, chunked meshes and vertex colours.
date: 2026-12-27
slug: procedural-terrain-in-space3d
tags: [daily, procedural, terrain, mesh, examples]
image: /img/blog/2026-12-27-procedural-terrain.webp
image_width: 1920
image_height: 1080
alt: Rolling forest floor of procedural terrain between buttressed trunks, ferns and palms, rendered by the Space3d jungle_shooter example
---

Procedural terrain in Rust can start with a single function: give it an x and a z, get back a height. The frame above comes from [`jungle_shooter`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/main.rs), an example built with the [Space3d](https://github.com/SpaceCorps/Space3d) engine, where the forest floor, a temple plaza, a stream and a rim of hills all come out of one function.

This post reads [`terrain.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/terrain.rs). What grows on the ground has its own [procedural vegetation post](/blog/procedural-vegetation-in-space3d/), and the game is introduced in the [jungle shooter overview](/blog/procedural-jungle-shooter-rust-engine-overgrowth/).

## How do I generate a heightfield from noise?

The base shape is three layers of [value noise](https://en.wikipedia.org/wiki/Value_noise) at different scales, then a clamp:

```rust
pub fn height(x: f32, z: f32) -> f32 {
    let mut h = fbm(x * 0.021 + 5.0, z * 0.021 + 9.0, 4, 1301) * 6.4 - 3.0;
    h += fbm(x * 0.085, z * 0.085, 3, 1303) * 1.1 - 0.55;
    h += fbm(x * 0.41, z * 0.41, 2, 1307) * 0.16 - 0.08;
    h = h.max(-0.25);
    for (px, pz, r, blend, y) in PADS {
        let d = ((x - px).powi(2) + (z - pz).powi(2)).sqrt();
        h = lerp(y, h, smoothstep(r, r + blend, d));
    }
```

The first layer makes the broad rolls, the second the bumps you walk over, the third the grain under your feet. The `fbm` function in [`math.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/math.rs) sums octaves, halving the amplitude and roughly doubling the frequency each time, then normalises the result to between 0 and 1. It is the usual [fractal](https://en.wikipedia.org/wiki/Fractal) recipe with fixed seeds, so the map is the same on every run.

## How do I flatten ground for buildings?

Noise alone would bury a temple in a hillside. The `PADS` table lists eight places with a centre, an inner radius, a blend width and a height. Inside the radius the ground takes the pad height exactly; across the blend width a [smoothstep](https://en.wikipedia.org/wiki/Smoothstep) eases back to the noise. The plaza, the towers and the landing site are all entries in that table.

The stream works the same way in reverse. Its centre line is two sine waves, and within a few metres of it the height is pulled down to a bed below the water level, with a little noise so the bottom is not flat. Finally, ground beyond the play radius of 104 metres rises by up to 17 metres over the next 90, a rim of hills that closes the horizon.

![Procedural terrain flattened into a paved plaza in front of a stepped temple and stone pillars, rendered by the Space3d jungle_shooter example](/img/blog/2026-12-27-procedural-terrain-2.webp)

## How is the terrain turned into meshes?

The ground covers 528 metres on a side and is cut into chunks of 48 metres, so parts outside the view can be culled. Chunks whose centre lies within 150 metres get a vertex every metre; the far ones every four. Where the coarse chunks meet others, their border vertices sag by 0.35 metres so no gap shows at the seam.

[Vertex normals](https://en.wikipedia.org/wiki/Vertex_normal) are not averaged from triangles. They come from the height function itself, sampled 0.35 metres to each side:

```rust
pub fn normal(x: f32, z: f32) -> Vec3 {
    let e = 0.35;
    Vec3::new(
        height(x - e, z) - height(x + e, z),
        2.0 * e,
        height(x, z - e) - height(x, z + e),
    )
    .normalize()
}
```

Because neighbouring chunks ask the same function, their lighting agrees at the edges.

## Where does the ground get its colour?

Each vertex carries a tint. Noise patches blend between bare earth and lush green, trodden soil follows the trails, and ground near the water line turns to dark mud. A second noise breaks up the brightness. Trunks and rocks darken the vertices around their feet, a baked contact shade that needs no extra pass. The ground material multiplies its texture by these colours; [custom shaders](/blog/custom-wgsl-shaders-in-space3d/) add the moss.

The water is a separate strip that follows the stream's centre line, 11 metres wide, laid flat below the banks.

![Sloping ground of earth and green patches beside plants, a rock and a tree trunk near the stream in the jungle_shooter procedural terrain](/img/blog/2026-12-27-procedural-terrain-3.webp)

## Why keep one height function?

The meshes are only one reader. The same function places plants and ruins, finds the floor under the player, decides whether a footstep is in water and stops shots that reach the ground, in [`collide.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/collide.rs). There is no second copy of the terrain to drift out of step with what is drawn.

Two tests in the file protect the shape: the stream bed must lie below its banks, and ground triangles must face up. The content is built off the frame and spawned together, as [`world.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/world.rs) shows.

Run the jungle, or its terrain tests:

```bash
cargo run -p jungle_shooter --release
cargo test -p jungle_shooter --release terrain
```

To capture a frame without a window:

```bash
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=900 cargo run -p jungle_shooter --release
```

The pictures in this post come from the example's own named viewpoints:

```bash
SPACE3D_HEADLESS=1920x1080 JUNGLE_SHOTS=jungle,plaza,stream JUNGLE_SHOT_DIR=out cargo run -p jungle_shooter --release
```

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine in motion, and you can [walk the jungle in your browser](/play/jungle_shooter/). The game built on the engine is covered on the [SpaceCorps blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### Is this a heightmap?

Not a stored one. A [heightmap](https://en.wikipedia.org/wiki/Heightmap) is usually an image or grid of samples; here the grid exists only as mesh vertices, and everything else calls the function.

### Can the terrain have caves or overhangs?

No. One height per point rules them out. In this example, stairs, ledges and walls are separate solids placed on top of the ground.

### How do I change the landscape?

Edit the noise scales and amplitudes for the overall shape, or add a row to `PADS` for a new clearing. The planting reads the same data, so plants follow the new ground.

## Try it

The code is on [GitHub](https://github.com/SpaceCorps/Space3d), and the [getting started guide](/docs/getting-started/) sets up a project. The [graphics guide](/docs/graphics/) covers meshes and materials, the [frame guide](/docs/graphics/frame/) the render passes and the [testing guide](/docs/testing/) headless captures. Change one amplitude in `height` and run it again.
