---
title: Mesh LOD in Rust: levels of detail for city traffic
description: Mesh LOD in Rust: how Space3d city_demo swaps car meshes by distance with hysteresis, and how MeshLod picks levels by size on screen.
date: 2026-12-26
slug: mesh-level-of-detail-in-space3d
tags: [daily, performance, lod, mesh, examples]
image: /img/blog/2026-12-26-mesh-level-of-detail.webp
image_width: 1920
image_height: 1080
alt: A city avenue at dusk with parked and waiting cars near the camera and more cars far down the street, rendered by the Space3d city_demo example
---

Mesh LOD in Rust is a simple trade: draw a detailed model when it fills the screen and a cheaper one when it covers a few pixels. The street above, rendered by [`city_demo`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/src/main.rs) in the [Space3d](https://github.com/SpaceCorps/Space3d) engine, holds cars at the kerb right in front of the camera and more of them far down the avenue, and they are not all drawn from the same triangles.

This post reads how the demo picks a car's mesh each frame, how those meshes are made, and what the engine offers when you want the same [level of detail](https://en.wikipedia.org/wiki/Level_of_detail_(computer_graphics)) behaviour without writing it yourself.

## Which levels does a city car have?

A car has three forms. Up close it is a rolling model: a body and four separate wheels, so the wheels can spin and the front hubs can steer. Farther out it is a single intermediate mesh with the wheels reassembled in their rest pose. Farther still it is a smaller far mesh. The component that holds them is short, from [`main.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/src/main.rs):

```rust
/// Meshes and material handles shared across all traffic with the same paint.
struct VehicleLod {
    far: MeshHandle,
    near: Rolling<MeshHandle>,
    mid: Option<(MeshHandle, usize)>,
    driver: Option<usize>,
    shadow: usize,
}
```

The handles point at meshes that many cars share. Paint, shading, indicators and the chassis do not change with distance, so only the geometry is swapped. Parked cars use the same component with no driver.

## How does mesh LOD switch without flickering?

The `traffic` system in [`animation.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/src/animation.rs) measures the squared distance from the camera to each car and compares it with two limits:

```rust
let limit = if mesh.0 == model.body { radius + 6. } else { radius };
let rolling = lod.far == model.body || d2 < limit * limit;
let mid_limit = if mesh.0 == lod.far {
    radius * 2.
} else {
    radius * 2. + 10.
};
mesh.0 = if rolling {
    model.body
} else if let Some((mid, _)) = lod.mid
    && d2 < mid_limit * mid_limit
{
    mid
} else {
    lod.far
};
```

The `radius` is 48 metres, or 24 on the Low quality tier. The animated wheels appear inside that radius and stay until the car is 6 metres farther away. The intermediate mesh appears inside twice the radius and leaves 10 metres farther out. Those extra metres are [hysteresis](https://en.wikipedia.org/wiki/Hysteresis): the limit depends on the mesh the car is drawing now, so a car that sits on a boundary keeps one mesh instead of alternating between two.

Comparing squared distances avoids a square root per car. The system also uses the result for other work: wheel entities come from a small pool that is reused as the camera moves, and indicator lamps are submitted only within 95 metres.

![A night intersection seen from above, with cars waiting at the crosswalk and a yellow car crossing, street lamps and lit shop fronts, rendered by the Space3d city_demo example](/img/blog/2026-12-26-mesh-level-of-detail-2.webp)

## Where do the simpler car meshes come from?

They are built ahead of time, not at run time. The script [`fleet-lod.mjs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/tools/fleet-lod.mjs) runs [meshoptimizer](https://github.com/zeux/meshoptimizer) over the four car bodies and adds two index sets to each [glTF](https://www.khronos.org/gltf/) binary, with budgets of 5,200 and 1,500 triangles. The vertex buffers and the four texture maps are stored once and shared by all levels.

Two details are worth copying. The script penalises collapses across the edge of the paint mask, so that unpainted trim does not bleed onto the hood or roof. It also locks the highest vertex, which keeps the roof rails of the utility vehicle at their original height when the far mesh loses fine trim.

On load, [`coachwork.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/src/coachwork.rs) checks that each reduced index set is a whole number of triangles and only references vertices that the full mesh uses. The [asset notes](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/ASSETS.md) list the sources, which are CC0, and say that a missing car pack falls back to a procedural car at every distance.

## Can the Space3d renderer pick levels for me?

Yes. The demo does its own switching because a car changes shape, from five parts to one. For an ordinary model the engine has a `MeshLod` component, described in the [frame guide](/docs/graphics/frame/). You list up to four meshes from the most detailed down, and the renderer sets the entity's `Mesh3d` each frame.

It chooses by size on screen, not by distance. The radius of a bounding sphere is converted to pixels for every active camera and the largest value wins. From [`lod.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-render-backend/src/lod.rs), the defaults are:

```rust
impl Default for LodSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            pixels: [56.0, 20.0, 0.0],
            bias: 1.0,
        }
    }
}
```

So the full mesh is kept above 56 pixels, the second level down to 20, and the third below that. A change happens only once the size is 10 % past a threshold. `bias` above 1 brings simpler meshes in sooner. Shadow maps draw the same level as the scene pass, and a level whose mesh is not uploaded yet is replaced by the nearest one that is.

The same module can make the meshes. `lod::simplify_to` clusters vertices until a target share of the triangles is left, and `lod::simplify_edges` collapses edges by [quadric error](https://www.cs.cmu.edu/~garland/quadrics/), which suits thin parts such as fins and plates.

![A wet city avenue at dusk with trees, shop fronts, a car in the foreground and a bus and more cars in the distance, rendered by the Space3d city_demo example](/img/blog/2026-12-26-mesh-level-of-detail-3.webp)

## Why does level of detail matter here?

A model a few dozen pixels tall still costs its full triangle count in the scene pass and again in every shadow map. A city with traffic has many such models at once. Lower levels cut that cost without changing what the viewer can resolve.

Level of detail is one tool among several. [Instancing](/blog/instancing-million-cubes-rust-wgpu/) cuts draw calls, the [procedural city](/blog/procedural-city-generation-in-space3d/) merges buildings into per-chunk meshes, the [pedestrians](/blog/crowd-animation-in-space3d/) swap baked poses, and [quality tiers](/blog/graphics-quality-tiers-rust-low-medium-high-ultra/) scale the whole frame. The [performance guide](/docs/performance/) and the [frame budget post](/blog/frame-budget-in-space3d/) show how to measure before choosing.

To run the city:

```bash
cargo run -p city_demo --release
```

To capture one frame without a window:

```bash
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=900 cargo run -p city_demo --release
```

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine in motion, and you can [fly through the city in your browser](/play/city_demo/). The game built on the engine is covered on the [SpaceCorps blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### Should I select levels by distance or by screen size?

Distance is cheap and easy to reason about when one kind of object has one size, as cars do here. Screen size, which `MeshLod` uses, also accounts for scale, field of view and target height, so it holds up across different models and cameras.

### What happens with two cameras?

With `MeshLod`, the renderer takes the largest size the model has in any active camera. A model shown close up in a preview target keeps its detail while the same model is far away in the world.

### Can a level draw nothing?

Yes. `MeshLod::from_levels` accepts `None` for a level. That lets a model of many parts hide its parts far away while one extra entity draws a single merged mesh, as the [frame guide](/docs/graphics/frame/) describes.

## Try it

The code is on [GitHub](https://github.com/SpaceCorps/Space3d), and the [getting started guide](/docs/getting-started/) sets up a project. Read [`animation.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/src/animation.rs) next to the [frame guide](/docs/graphics/frame/) to compare the hand-written switch with the built-in one.
