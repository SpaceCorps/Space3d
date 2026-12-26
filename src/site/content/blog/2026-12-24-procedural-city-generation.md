---
title: Procedural city generation in Rust: blocks to meshes
description: Procedural city generation in Rust with Space3d: a seeded block grid, lot splitting, building massing and merged meshes built off the main thread.
date: 2026-12-24
slug: procedural-city-generation-in-space3d
tags: [daily, procedural, city, mesh, examples]
image: /img/blog/2026-12-24-procedural-city-generation.webp
image_width: 1920
image_height: 1080
alt: An aerial view of a generated city at dusk, with tall lit towers in the centre and low blocks spreading into haze
---

Procedural city generation in Rust comes down to a grid, a random number generator you control and a plan for turning thousands of details into few meshes. The Space3d [city demo](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/src/city.rs) does all three. The picture above is its city from the air at dusk: towers in the middle, low blocks around them and a distant skyline fading into haze.

## How is the street grid laid out?

The city is 16 by 16 blocks on a 75 metre pitch. A block's curb sits 30 metres from its centre, and what is left between blocks is road and pavement. Blocks are grouped into chunks of 4 by 4, so the generator works with 16 chunk builders and each one collects its own facades, roofs, paving, road paint and props.

Randomness is a small hash-based [generator](https://en.wikipedia.org/wiki/Pseudorandom_number_generator) called `Rng`, seeded from the block coordinates. No global state and no clock are involved, so the layout is the same on every run. That matters for captures and tests, a theme of the [deterministic simulation post](/blog/deterministic-simulation-and-golden-screenshot-tests/).

## How is a block split into lots?

Each block is a square of 13 by 13 bays, a bay being 3.6 metres. It is cut recursively, a form of [binary space partitioning](https://en.wikipedia.org/wiki/Binary_space_partitioning). This is the heart of [buildings.rs](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/src/city/buildings.rs):

```rust
fn split(lot: Lot, depth: u32, rng: &mut Rng, out: &mut Vec<Lot>) {
    let (w, d) = (lot.bx1 - lot.bx0, lot.bz1 - lot.bz0);
    let p = if depth == 0 { 0.8 } else { 0.5 };
    if depth < 3 && (w >= 7 || d >= 7) && rng.chance(p) {
```

A lot is cut across its longer side when that side is at least 7 bays, and the cut leaves at least 3 bays on each half. The first cut happens with probability 0.8, later ones with 0.5, to a depth of three. Some blocks therefore stay as one large lot, which keeps the grid from looking uniform.

## How do buildings get their height and shape?

Height depends on distance from the centre. The code computes `downtown = (-(dist / 300.0).powi(2)).exp()`, a bell curve that is 1 at the origin and falls off outwards, and scales the floor count by it, with some noise and an occasional extra 22 floors downtown. A few lots are left empty, more often away from the centre.

The floor count then picks a facade. Above 30 floors the choice is glass, stone or concrete, and low buildings are brick, stone or concrete. Buildings of 14 floors or more on lots at least 8 bays each way often get a podium with an inset tower, and from 40 floors some get a smaller crown on top.

![Downtown towers seen from above, with setbacks, roof details and rows of lit windows](/img/blog/2026-12-24-procedural-city-generation-2.webp)

Buildings on neighbouring lots share walls. Before emitting one, the generator checks how high the neighbours cover it, in `hidden_height`, and leaves out the part nobody can see.

## How do thousands of details stay cheap to draw?

The generator does not create an entity per window or per lamp post. It appends geometry into per-chunk mesh builders, and the module comment states the goal: a few hundred meshes, not tens of thousands. That keeps the number of [draw calls](/docs/performance/) low. Repeated things that are better instanced, such as trees, parked cars and walkers, come back as lists of positions. The [crowd animation post](/blog/crowd-animation-in-space3d/) follows the walkers from there.

`city::generate` returns plain data and never touches the GPU, so it can run on the compute pool while frames keep coming:

```rust
city: Some(space3d::tasks::spawn_compute(city::generate)),
```

The loading system polls that task each frame, and once every task is ready the main thread uploads the meshes and spawns the entities. The [async loading post](/blog/async-asset-loading-rust-game-engine/) shows the same pattern with assets over HTTP.

![A top-down view of the city showing the regular street grid and the roofs of the blocks](/img/blog/2026-12-24-procedural-city-generation-3.webp)

## How do I run it and capture these frames?

```bash
cargo run -p city_demo --release
```

Press F in the window to fly around. For a fixed viewpoint, `CITY_CAM` takes a camera position and a target as six numbers. The large frame is:

```bash
CITY_CAM="-520,330,520,0,0,0" SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=300 cargo run -p city_demo --release
```

The other two used `-260,190,40,-40,40,-40` and `0,600,60,0,0,0`. You can [play the demo in a browser](/play/city_demo/). Its lighting and effects are described in the [fog and reflections post](/blog/city-demo-fog-ssao-ssr/), and how street lamps become real lights in the [point lights post](/blog/point-lights-in-space3d/).

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine running, and the game behind it has its own [development blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### Can I change the city?

The layout constants `PITCH`, `CURB`, `GRID` and `CHUNK` sit at the top of the file. Other code reads them too, so expect to check the traffic, the flythrough and the tests after a change.

### Is the city tested?

Yes. [city.rs](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/src/city.rs) has a test that walks every pedestrian path and fails if one runs into a building, pole or parked car, or if a pavement walker leaves the pavement. See the [testing guide](/docs/testing/) for the engine's test tools.

### Where do the textures come from?

Some are generated in code and some are CC0 scans, listed with their authors in the [asset list](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/ASSETS.md) under the [Poly Haven licence](https://polyhaven.com/license).

## Try it

Clone the [Space3d repository](https://github.com/SpaceCorps/Space3d), run the demo, then change a probability in [buildings.rs](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/src/city/buildings.rs) and run it again. The [graphics guide](/docs/graphics/) covers the renderer the city is drawn with.
