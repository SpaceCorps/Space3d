---
title: Procedural Dubai in Rust: a night city from code
description: How the Space3d dubai_demo builds a procedural Dubai at night in Rust: a stepped Burj Khalifa, lit windows in WGSL, lake reflections and a fountain show.
date: 2026-12-29
slug: procedural-dubai-in-space3d
author: Mohamed Elsaka
author_url: https://moelsaka01.github.io/
tags: [daily, procedural, shaders, wgsl, examples]
image: /img/blog/2026-12-29-procedural-dubai.webp
image_width: 1920
image_height: 1080
alt: Procedural Dubai at night: Burj Khalifa above the lake and the lit towers of the city in the Space3d dubai_demo example
---

This procedural Dubai is a night scene made in Rust, with no textures, no models and no map data. The picture shows Burj Khalifa, the lake and the towers around it, drawn by the [`dubai_demo`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/dubai_demo/src/main.rs) example of the [Space3d](https://github.com/SpaceCorps/Space3d) engine.

The proportions follow the real place, but the plan of the city is simplified and made up. This post goes through the tower, the windows, the lake and the fountain, and how each one is kept cheap to draw.

## How do you build Burj Khalifa from code?

The real [Burj Khalifa](https://en.wikipedia.org/wiki/Burj_Khalifa) has three wings around a core, and the wings step back one after another as the tower rises. That makes it a good shape to generate, because one short function describes every step:

```rust
/// The height of step `k` (0 the lowest) and how far its wing reaches from the middle.
fn step(k: u32) -> (f32, f32) {
    let t = k as f32 / (STEPS - 1) as f32;
    (95.0 + 495.0 * t.powf(0.92), 52.0 - 37.0 * t)
}
```

There are 27 steps. Step `k` belongs to wing `k % 3`, so the steps climb around the tower in a spiral. Each one is an outline with a round nose, turned to its wing and extruded from the ground to its top. Five narrowing cylinders continue the core, and a lit needle ends at 828 metres.

The code is in [`city.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/dubai_demo/src/city.rs). The mesh also carries information for the shader: the vertex colour stores the top and the foot of each step, so the shader knows where the floodlights stand.

## How are the other towers placed?

The towers outside the boulevard stand on a loose grid with 82 metres between points. Each point is moved a little, and a function called `buildable` rejects it if it would land on a street, on the highway or in the view across the lake. Towers can grow taller near the highway, which gives the skyline its shape.

All the variety comes from a small [hash function](https://en.wikipedia.org/wiki/Hash_function) of the grid position and a seed. The same position always gives the same building, so the city is identical on every run. The landmarks near the lake, such as the mall, the souk and the hotel, are placed by hand.

For a city with streets, blocks and lots, see [the procedural city generation post](/blog/procedural-city-generation-in-space3d/).

## How can thousands of lit windows stay cheap?

The windows are not modelled and they are not textures. A wall has [UV coordinates](https://en.wikipedia.org/wiki/UV_mapping) in metres, and a small [WGSL](https://www.w3.org/TR/WGSL/) hook in [`tower.wgsl`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/dubai_demo/src/shaders/tower.wgsl) divides them into cells. A hash of the cell decides whether that window is lit, and how brightly.

The difficult part is distance. When a window becomes smaller than a pixel, it flickers as the camera moves, a form of [aliasing](https://en.wikipedia.org/wiki/Aliasing). The shader measures how much of a cell one pixel covers, and fades the pattern to its average before that happens:

```wgsl
// Windows that get smaller than a pixel become their average instead of sparkling, along
// each axis on its own (a wall seen edge-on keeps its floors).
let detail = 1.0 - smoothstep(vec2<f32>(0.4), vec2<f32>(1.2), width);
```

Here `width` is the result of `fwidth` on the cell coordinates. Working on each axis separately matters for a wall seen from the side: its columns blur together while its floors stay readable.

The hooks are explained in [the custom WGSL shaders post](/blog/custom-wgsl-shaders-in-space3d/) and in the [materials documentation](/docs/graphics/materials/).

![Procedural Dubai from above: lit windows on the towers and bands of coloured light on Burj Khalifa, with the lake behind it](/img/blog/2026-12-29-procedural-dubai-2.webp)

## How does the lake reflect the city?

There is no [screen-space reflection](https://en.wikipedia.org/wiki/Screen_space_reflection) here. The demo keeps a second copy of the tower, the other buildings and the lights, flipped upside down below the water, and the lake is a see-through surface on top of it. The flip is short:

```rust
for p in &mut m.positions {
    p[1] = 2.0 * y - p[1];
}
for n in &mut m.normals {
    n[1] = -n[1];
}
```

After that the order of each triangle is swapped, so that it faces outward again. A vertex hook moves the mirrored points sideways with the ripples, which makes the reflection waver. The walls are cut every 14 metres so that they have enough points to bend.

The reflection does not depend on what else is on the screen, and it works on every quality tier, including WebGL2. The cost is drawing that geometry twice, and it only suits flat water at one height.

## How is the fountain show animated?

The fountain has 103 jets: a long arc, three circles and five high shooters in the middle. Each jet is a flat quad that [`jet.wgsl`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/dubai_demo/src/shaders/jet.wgsl) turns toward the camera and fills with moving noise.

The show is a function of time in [`fountain.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/dubai_demo/src/fountain.rs). It has four parts that fade into each other: a wave along the arc, the circles answering each other, everything moving together, and a finale. It repeats after 48 seconds. Because the clock advances on the engine's fixed tick, the show is the same on every machine.

The strength of the show is also passed to the shaders, so the water glows and bands of colour climb the tower while the jets are high.

![Fountain jets in front of Burj Khalifa, with the jets and the tower reflected in the dark lake](/img/blog/2026-12-29-procedural-dubai-3.webp)

## How do I run it and capture a frame?

Run it in a window. `Q` changes the quality tier, `F` starts free flight, `P` pauses the camera and `H` hides the panel:

```sh
cargo run -p dubai_demo --release
```

To save a picture without a window:

```sh
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=120 cargo run -p dubai_demo --release
```

Set `DUBAI_START=30` to begin 30 seconds into the flight and the show. The [testing documentation](/docs/testing/) covers headless frames in more detail.

## Questions developers ask

### Is this an accurate map of Dubai?

No. Burj Khalifa has its real height, and the lake, the highway and the landmarks are in roughly the right places. The streets and the other towers are invented, and no map data is used.

### How many draw calls does the static city need?

Six meshes hold the static city: the tower, the other buildings, the lights, the ground, the roads and the lake. Three more are the mirrored copies. A test in the example renders the city and checks that a frame stays under 40 draw calls.

### Does it need a powerful graphics card?

It was written with integrated graphics in mind, which is why the windows, floodlights and traffic are computed in shaders instead of being lit by hundreds of lights. The [pull request that added it](https://github.com/SpaceCorps/Space3d/pull/244) lists what was measured on a laptop with Intel Iris Xe graphics.

## Try it

The full source is in [`src/examples/dubai_demo`](https://github.com/SpaceCorps/Space3d/tree/main/src/examples/dubai_demo). If you are new to the engine, begin with the [getting started guide](/docs/getting-started/), then change a number in `step` and see what happens to the tower.
