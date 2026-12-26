---
title: Crowd animation in Rust: 3D pedestrians without skinning
description: Crowd animation in Rust with Space3d: a baked walk cycle, mesh swapping by distance walked, outfit palette textures and crosswalk timing.
date: 2026-12-24
slug: crowd-animation-in-space3d
tags: [daily, animation, crowd, instancing, examples]
image: /img/blog/2026-12-24-crowd-animation.webp
image_width: 1920
image_height: 1080
alt: A low-poly pedestrian mid-stride under an umbrella on a wet pavement, with parked cars and lit shop fronts behind
---

Crowd animation in Rust does not have to mean a skeleton per character. The Space3d [city demo](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/src/main.rs) bakes one walk cycle into a set of meshes and lets every pedestrian pick the frame that matches the distance it has walked. The picture above is one of those walkers, followed by the camera, with the right arm raised to hold an umbrella.

## How do you animate a crowd without skinning at run time?

The skinning happens once, offline. The model is the CC0 [Animated Human by Quaternius](https://opengameart.org/content/animated-human-low-poly), and a [Blender script](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/tools/bake_human_blender.py) turns its Walk action into 24 frames of vertex positions and normals. The result is a small binary file that the example embeds, as described in the [asset list](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/ASSETS.md). Positions are stored as 16-bit integers and normals as 8-bit integers.

At load time [people.rs](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/src/people.rs) interpolates between neighbouring baked frames, doubling them to 48, and adds a standing pose as the last entry. A second file holds the same walk with the right forearm raised, for people carrying an umbrella. All walkers share these meshes. This is close in spirit to [morph target animation](https://en.wikipedia.org/wiki/Morph_target_animation), except that nothing is blended per frame: the demo swaps one finished mesh for another. [Skeletal animation](https://en.wikipedia.org/wiki/Skeletal_animation) is the usual alternative when you need blending between actions.

## How are the legs kept in step with the ground?

The phase of the [walk cycle](https://en.wikipedia.org/wiki/Walk_cycle) comes from distance, not from a clock. The baked file records how much ground one full cycle covers, and `pose` returns the position, the heading and a phase between 0 and 1. A faster walker covers that distance sooner, so its legs move faster. The per-frame system in [animation.rs](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/src/animation.rs) is short:

```rust
for p in &mut d.walkers {
    let (pos, yaw, phase) = people::pose(&p.walker, time, p.cycle);
    let frame = people::frame_index(phase, p.meshes.len());
    if let Ok(mut t) = ctx.world.get::<&mut Transform>(p.entity) {
        t.translation = pos;
        t.rotation = Quat::from_rotation_y(yaw);
    }
    if frame != p.frame {
        p.frame = frame;
        if let Ok(mut m) = ctx.world.get::<&mut Mesh3d>(p.entity) {
            m.0 = p.meshes[frame];
        }
    }
}
```

The transform changes every frame. The mesh handle is written only when the frame index changes. When `pose` returns no phase, the walker is waiting and `frame_index` picks the standing mesh.

## How do 16 outfits share one mesh?

Each vertex carries a colour zone (skin, trousers, shirt, hair or shoes) written into its U [texture coordinate](https://en.wikipedia.org/wiki/Texture_mapping). An outfit is then a tiny palette texture, 80 texels wide and 4 high, with one block of colour per zone. The same geometry reads a different palette and becomes a different person. Every third outfit index carries an umbrella, which is a separate procedural mesh spawned as a child of the walker.

This also matters for draw calls. The engine sorts entities by pipeline, material and mesh and turns each run into one [instanced draw](https://en.wikipedia.org/wiki/Geometry_instancing), as the [performance guide](/docs/performance/) explains. Two walkers share a draw only when they wear the same outfit and are on the same frame, so more variety means more batches. If you need very large counts of identical objects, explicit instance buffers are the other tool, shown in the [million cubes post](/blog/instancing-million-cubes-rust-wgpu/).

![A pedestrian in a yellow shirt striding over a zebra crossing, with two waiting cars behind and other walkers on the pavement](/img/blog/2026-12-24-crowd-animation-2.webp)

## How do pedestrians wait for the lights?

A walker on a crosswalk has a `gate`: the second of the 34 second signal cycle at which its walk window opens, while the crossing traffic has red. It starts a short, per-walker delay after that, crosses once, then stands at the kerb until the next window, going the other way. Pavement walkers have no gate and pace back and forth along their path. The traffic simulation is told about each crosswalk that has walkers, through `yield_to`.

![The same pedestrian in a yellow shirt standing still at the near end of a zebra crossing under an evening sky](/img/blog/2026-12-24-crowd-animation-3.webp)

## How many walkers are there, and how do I run it?

The city layout proposes far more walkers than are spawned. [assembly.rs](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/src/assembly.rs) keeps only those within 75 metres of the camera flythrough path and caps them at 150 on Low quality, 350 on Medium and 700 above that. Where the walkers come from is part of the [procedural city generation post](/blog/procedural-city-generation-in-space3d/).

```bash
cargo run -p city_demo --release
```

The large frame was captured headless with the follow camera, which `CITY_FOLLOW=2` points at the first walker with an umbrella:

```bash
CITY_FOLLOW=2 SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=300 cargo run -p city_demo --release
```

`CITY_FOLLOW=1` follows the first walker of the list, which is how the two crossing frames were made, at later frame numbers. You can also [play the city demo in a browser](/play/city_demo/). The rest of the scene is covered in the [fog and reflections post](/blog/city-demo-fog-ssao-ssr/) and the [point lights post](/blog/point-lights-in-space3d/).

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine in motion, and the game built on it is followed on the [SpaceCorps blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### Can the walk blend into another animation?

Not with this technique as written. The demo swaps between finished meshes, with one standing pose besides the walk. Blending between actions needs a different approach.

### What does a new outfit cost?

A small palette texture and a material, not new geometry. See the [materials guide](/docs/graphics/materials/) for how textures and materials fit together.

### Why use distance instead of time for the phase?

So the feet do not slide. Stride length is fixed by the model, and speed differs from walker to walker.

## Try it

Clone the [Space3d repository](https://github.com/SpaceCorps/Space3d), run the city demo and read [people.rs](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/src/people.rs) next to the [graphics guide](/docs/graphics/).
