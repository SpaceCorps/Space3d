---
title: Render a Million Cubes in Rust with wgpu Instancing
description: How Space3d draws 1,000,000 cubes in one indirect draw call from a Rust wgpu renderer: explicit instance buffers, GPU culling and 512 KiB dirty-range uploads.
date: 2026-12-05
updated: 2027-01-01
slug: instancing-million-cubes-rust-wgpu
tags: [daily, rendering, performance, examples]
image: /img/blog/2026-12-05-instancing-million.webp
image_width: 1920
image_height: 1080
alt: A rolling rainbow-colored field of a million tiny cubes forming waves and hills against a dark background, with the stats window at top left showing 1000000 instances, GpuMultiDraw and one indirect draw call in the Space3d instancing_million example
---

Rendering a million cubes in Rust with wgpu sounds like a stress test, and in Space3d it is one draw call. The picture above is frame 600 of the `instancing_million` example, rendered headless by the engine: a square field of 1,000,000 colored cubes forming waves, and the stats window in the corner reads `1000000` instances, the `GpuMultiDraw` path and `1 (1 indirect)` draw calls.

This post shows how the example stores the instances, how culling and uploads keep the cost small, what the numbers in the frame mean, and how to run it with your own count.

## How do you draw a million objects without a million entities?

You skip the ECS for them and use an explicit instance buffer. The [performance guide](/docs/performance/) says it directly: explicit instance buffers are for 100k to 1M+ objects without per-entity ECS cost. The example generates the instances on the compute pool, then registers the buffer and spawns one `InstancedMesh`:

```rust
let buffer = ctx
    .resources
    .expect_mut::<InstanceBuffers>()
    .insert(InstanceBuffer::from_vec(instances, usage));
ctx.world.spawn((InstancedMesh {
    mesh: cube,
    material: Material::default().with_metallic_roughness(0.2, 0.45),
    instances: buffer,
},));
```

One entity, one mesh, one material, one million instances. The build runs through `AsyncQueue::compute_then`, so the first frames never wait for a million structs: in an early capture at frame 90 the stats window still showed zero instances because the buffer had not arrived yet. That is why the hero frame is number 600, not 90. The whole example is [`src/examples/instancing_million/src/main.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/instancing_million/src/main.rs), and the technique itself is called [geometry instancing](https://en.wikipedia.org/wiki/Geometry_instancing).

## What is in a packed instance?

The example uses `InstancePacked`, 32 bytes per instance: position, scale, a snorm16 quaternion, an unorm8 color and a texture layer. The guide lists the alternatives: `InstanceTransform` at 64 bytes (a model matrix), `InstanceTransformColor` at 80 bytes and `InstanceCompact` at 32 bytes. A million packed instances are 32 MB (30.5 MiB) of instance data, which the example prints as `1000000 instances ready (30 MiB)`. Each instance is built from its grid index, a height from two sine waves, a hue from the distance to the center and a rotation:

```rust
let (x, z) = ((i % side) as f32, (i / side) as f32);
let half = side as f32 * SPACING * 0.5;
let p = Vec3::new(x * SPACING - half, 0.0, z * SPACING - half);
let d = (p.x * p.x + p.z * p.z).sqrt();
let y = (d * 0.05 - t * 2.0).sin() * 3.0 + (p.x * 0.02).sin() * (p.z * 0.03).cos() * 6.0;
InstancePacked::new(Vec3::new(p.x, y, p.z), rotation, 0.55, color, 0)
```

The field is square (`side` is the square root of the count rounded up) with 1.25 units between cubes, and each cube is scaled to 0.55.

![Render a million cubes in Rust with wgpu instancing: the Space3d field at frame 300 with rainbow colored waves and the stats window showing 513 KiB uploaded per frame](/img/blog/2026-12-05-instancing-million-2.webp)

The picture above is frame 300 of a separate run: the waves are in a different place, and the stats window shows `513 KiB / frame` uploaded, which comes from the next section.

## How can it update a million instances without re-uploading them?

Every mutating accessor on an `InstanceBuffer` records a dirty range, and only those ranges are uploaded. The example rewrites a band of 16,384 instances per frame, a cursor that sweeps the field:

```rust
for (offset, inst) in buf.range_mut(start..end).iter_mut().enumerate() {
    *inst = instance(start + offset, side, t);
}
```

16,384 instances at 32 bytes is 512 KiB: **512 KiB uploaded instead of 30.5 MiB**, per the guide, and the stats window shows `513 KiB / frame`. The rules from the guide: adjacent ranges within 16 instances merge, at most 64 ranges are kept, and more than 50 % dirty becomes one full copy. `Static` buffers upload once, and `Stream` buffers upload everything every frame without bookkeeping. With `--static` the example uses a `Static` buffer and nothing changes; the stats then show about 1 KiB per frame, which is not instance data.

![Space3d instancing_million with 250000 instances and --static: a smaller rainbow field, one indirect draw call and 1 KiB uploaded per frame](/img/blog/2026-12-05-instancing-million-3.webp)

That is the run `--count 250000 --static`: 250,000 instances, the same single indirect draw call, and `1 KiB / frame` uploaded.

## How does the GPU decide what to draw?

On adapters with compute and indirect draws, a compute pass frustum-culls instances (64 per workgroup, compacted inside the workgroup) and writes indirect draw arguments, so the whole batch becomes one `multi_draw_indexed_indirect` call. The chosen path is in `RenderStats::draw_path`:

| path | used on | culling |
|---|---|---|
| `GpuMultiDrawCount` | Vulkan, DX12 | compute, empty batches skipped by the GPU |
| `GpuMultiDraw` | Metal, WebGPU with `indirect-first-instance` | compute |
| `GpuIndirect` | other compute-capable adapters | compute |
| `CpuDirect` | WebGL2, GLES, downlevel | CPU sphere/AABB tests |

The frame in this post ran on Metal and reports `GpuMultiDraw`. Culling is why the triangle counter reads about 6.7 million and not 12 million: a cube has 12 triangles, so a million cubes would be 12 million, and the cubes outside the view are dropped before drawing. The background is [hidden-surface determination](https://en.wikipedia.org/wiki/Hidden-surface_determination), and the draw API underneath is part of [wgpu](https://docs.rs/wgpu/latest/wgpu/struct.RenderPass.html). In the example, `C` switches between the CPU path and the best GPU path, `F` toggles frustum culling and `Space` pauses the wave, so you can watch the numbers change.

## What do the numbers say?

The guide measured the example on an Apple M4 Max (Metal, `GpuMultiDraw`, release build): 1,000,000 instances, 12,000,000 triangles, 1 indirect draw call, 512 KiB uploaded per frame and 120 fps (vsync-limited), and the same with `--static` at 0 KiB. The frames here were captured by the headless runner at 60 Hz on another machine, so the stats show about 60 fps. Read the fps as vsync-bound in both cases; the point is that the draw call count and the bytes uploaded do not grow with the instance count.

For automatic instancing of ordinary entities (equal materials are interned, so a thousand entities with equal but separate `Material` values are still one draw), see the same guide, and for a scene that mixes 300 ships with 100,000 particles see the [graphics showcase post](/blog/graphics-showcase-300-ships-100k-particles-rust/).

## Run it with your own count

```text
cargo run -p instancing_million --release
cargo run -p instancing_million --release -- --count 250000 --static
cargo run -p instancing_million --release -- --count 250000 --band 65536
```

The flags are `--count N` (default 1,000,000), `--static` and `--band N` (instances rewritten per frame, default 16,384). To capture a frame without a window, give the content time to arrive, since it is built off the frame:

```text
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=cubes.png SPACE3D_SCREENSHOT_AT_FRAME=600 \
  cargo run -p instancing_million --release --features space3d/test
```

The same engine runs in the browser: see [every example now runs in your browser](/blog/examples-run-in-your-browser/) for the WebGPU and WebGL2 paths, where the CPU culling path takes over.

## What if the frame stalls as new assets arrive?

Keep the camera, resolution and instance count fixed. Record CPU and GPU frame times for a warm run with all assets resident, then repeat while loading a batch of textures. Compare the slowest frames around each upload as well as the average. At 60 Hz a frame has about 16.7 ms. If spikes line up with asset arrival even when the visible count stays flat, inspect decoding and uploads before changing the culling pass.

The [async loading example](/blog/async-asset-loading-rust-game-engine/) lets you introduce network delay with generated textures and an OBJ model. Use it to isolate the loading path from the million-instance benchmark.

## Watch it

[How To Render 2 Million Objects At 120 FPS](https://www.youtube.com/watch?v=6mNj3M1il_c) by Tarodev explains the same problem in Unity, and [GPU Instancing explained](https://www.youtube.com/watch?v=xarFKnATwVs) is a shorter introduction. The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows this engine, and the [SpaceCorps blog](https://play.spacecorps.tech/blog/) follows the game that uses it.

## Questions developers ask

### Is one draw call really the limit?

It is what the example reports: `1 (1 indirect)`, because the GPU-driven path turns the culled batch into one indirect multi-draw. A scene with several materials or meshes makes more batches, still grouped per pipeline run. The guide explains that all meshes share one vertex buffer and one index buffer, so multi-draws cover many meshes without rebinding.

### Can I give each instance its own texture?

`InstancePacked` carries a texture layer, and the example passes 0. The guide lists it among the packed instance's contents.

### Do I need unsafe code or custom shaders?

No. Any `Pod` struct with an `InstanceLayout` works and the shader is generated for its layout, per the guide.

## Try it

Space3d is open source. Read [`src/examples/instancing_million`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/instancing_million/src/main.rs), the [performance guide](/docs/performance/) and the [graphics guide](/docs/graphics/), learn about the [wgpu project](https://wgpu.rs) the renderer is built on, and open an issue on [GitHub](https://github.com/SpaceCorps/Space3d).
