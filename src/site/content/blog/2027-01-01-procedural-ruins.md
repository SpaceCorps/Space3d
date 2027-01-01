---
title: Procedural ruins in Rust: temple and towers
description: Procedural ruins in Rust: a stepped temple, five broken towers, a plaza and their colliders, all built from code in the Space3d jungle shooter.
date: 2027-01-01
slug: procedural-ruins-in-space3d
tags: [daily, procedural, level-design, mesh, examples]
image: /img/blog/2027-01-01-procedural-ruins.webp
image_width: 1920
image_height: 1080
alt: A moss-covered stepped temple with a glowing crystal shrine, stone pillars and tall broken towers in a jungle, rendered by Space3d
---

Procedural ruins in Rust can come from a few hundred lines of boxes, random numbers and rules, with no level file. The frame above is from [`jungle_shooter`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/README.md), an example of the [Space3d](https://github.com/SpaceCorps/Space3d) engine: a stepped temple with a crystal on top, rows of pillars and the frames of tall towers that the forest has grown over.

All of the masonry comes from [`ruins.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/ruins.rs). This post reads that file: how a building becomes meshes, how the same pass makes it solid, and how it is made to look old.

## How do I build procedural ruins in Rust?

One function builds everything and returns plain data. It calls a builder for the temple, one for each tower and one for the plaza:

```rust
pub fn build() -> Ruins {
    let mut meshes = Vec::new();
    let mut solids = Vec::new();
    let mut lamps = Vec::new();
    let crystal = temple(&mut meshes, &mut solids, &mut lamps);
    for (i, t) in TOWERS.iter().enumerate() {
        tower(&mut meshes, &mut solids, t, 0x70_0E + i as u64);
    }
    plaza(&mut meshes, &mut solids, &mut lamps);
    Ruins {
        meshes,
        solids,
        lamps,
        crystal,
    }
}
```

Three lists come out: meshes tagged with a material, solids for collision, and lamps. [`world.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/world.rs) turns each lamp into a point light and spawns the crystal. Nothing in the builder touches the renderer, so it can run in a test.

Each builder has its own seeded random generator. The temple uses one seed, the plaza another, and each tower gets a seed from its index. That is [procedural generation](https://en.wikipedia.org/wiki/Procedural_generation) with a fixed result: the damage looks random but is the same on the next start.

## How is the stepped temple made?

The temple is seven tiers, each 3.6 m tall. The half width starts at 22 m and shrinks by 2.6 m per tier, which gives the [step pyramid](https://en.wikipedia.org/wiki/Step_pyramid) outline. Each tier is one large block with a thin ledge on top, then small pilasters every 4.3 m along all four faces, hanging vines and a few fallen blocks on the ledges.

The great stair has 70 steps. The steps are drawn one by one, but the player does not walk on them as 70 boxes. Each is marked `unwalked()` except the top one, and a single ramp laid through the step noses carries the body:

```rust
solids.push(Solid::ramp(
    Vec3::new(c.x, 0.0, bottom_z + run),
    Vec3::new(c.x, climb, top_z + run),
    4.0,
    climb + 1.0,
    Surface::Stone,
));
```

The result is a smooth climb with a stair to look at. Shots and enemy sight still meet the individual steps. The [character controller post](/blog/character-controller-in-space3d/) explains how the player moves over these shapes.

![A mossy gate plaza with pillars, heaved paving and large leaves in front of the stepped temple, lit by shafts of sunlight](/img/blog/2027-01-01-procedural-ruins-2.webp)

## How do procedural ruins look collapsed and old?

Five towers are listed in a constant, each with a position, half widths, a height between 56 m and 120 m, and whether stairs climb one side. A floor is 4 m. The trick is a damage value that rises in the upper half of each tower:

```rust
let damage = smoothstep(0.5, 1.0, k as f32 / floors as f32);
```

Here `k` is the floor number. Damage then drives the choices. Each floor slab is split into four quarters, and above the fourth floor a quarter may have fallen, leaving bare rusty bars behind. Walls with windows become rarer as damage grows, and so do low wall stubs and beams go missing more often. The nine columns end at different heights, each with a few bent bars sticking out of the top.

Nature fills the gaps. Vines hang from the edges, ferns and leaf clumps sit on some floors, a tree now and then takes root high up, and rubble collects at three corners of the foot.

## Where do collision shapes come from?

The same call that draws a stone block also registers it:

```rust
fn stone(p: &mut Part, solids: &mut Vec<Solid>, center: Vec3, half: Vec3, yaw: f32) {
    p.stone
        .oriented_box(center, half, Quat::from_rotation_y(yaw), 4.0, WHITE);
    solids.push(Solid::block(center, half, yaw, Surface::Stone));
}
```

Because there is one source for both, a wall cannot be drawn in one place and block you in another. The `Surface` value travels with the solid, so a hit on stone and a hit on metal can respond differently. The shapes are defined in [`collide.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle-world/src/collide.rs), a small library that depends only on [glam](https://docs.rs/glam/latest/glam/f32/struct.Quat.html).

Two tests at the bottom of `ruins.rs` walk the level. One climbs the temple stair and checks the height reached. The other follows the outside stairs of the first tower up to the third floor. A change that breaks a route fails [`cargo test`](https://doc.rust-lang.org/cargo/commands/cargo-test.html) before anyone plays it.

![A broken concrete tower with an outside metal stair seen from below between palm trunks and a large mossy tree](/img/blog/2027-01-01-procedural-ruins-3.webp)

Age is painted into [vertex colours](https://en.wikipedia.org/wiki/Vertex_(computer_graphics)). Before a structure is finished, a function darkens stone and concrete close to the ground and tints upward faces green in noisy patches, like moss. It needs no extra texture.

Texture coordinates are planar and taken from world positions, divided by a tile size in [`mesh.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/mesh.rs). Neighbouring blocks therefore continue the same pattern instead of each starting over, which is a simple form of [UV mapping](https://en.wikipedia.org/wiki/UV_mapping) that suits boxes.

The meshes of a structure are grouped by material: stone, concrete, metal, lamp glow, leaves, vines and ferns. Thousands of blocks become a handful of meshes per building. Plants are handled separately and instanced, as the [vegetation post](/blog/procedural-vegetation-in-space3d/) describes. The `occupied` function keeps them out of the temple, the towers and the bridge. The ground under it all is one height function from the [terrain post](/blog/procedural-terrain-in-space3d/).

## How do I run it and capture the ruins?

```bash
cargo run -p jungle_shooter --release
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=900 cargo run -p jungle_shooter --release
```

The pictures here use the example's named viewpoints:

```bash
SPACE3D_HEADLESS=1920x1080 JUNGLE_SHOTS=temple,plaza,tower JUNGLE_SHOT_DIR=out cargo run -p jungle_shooter --release
```

No window is needed. The [headless capture post](/blog/headless-rendering-rust-render-to-png/) and the [testing guide](/docs/testing/) explain the approach.

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine in motion. You can also [play the jungle shooter in your browser](/play/jungle_shooter/) and climb the temple yourself. The game built on the engine has its own [SpaceCorps blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### Do I need a level editor to build a 3D level in Rust?

Not for this one. Positions, sizes and rules are written in code. Space3d can also [load models into a level](/docs/level-assets/) when you prefer to author them elsewhere.

### How do I keep a generated level the same every time?

Seed the generator and keep one generator per structure. Then adding detail to one building does not shift the random choices in another.

### Is box geometry enough for ruins?

It carries this example a long way, with textures, baked weathering and plants on top. The [jungle shooter overview](/blog/procedural-jungle-shooter-rust-engine-overgrowth/) shows the full scene.

## Try it

Read [`ruins.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/ruins.rs) on GitHub, then the [getting started guide](/docs/getting-started/) and the [graphics guide](/docs/graphics/). Change `TIERS` or a tower height, run the example again and see which test objects.
