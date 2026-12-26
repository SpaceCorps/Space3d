---
title: Rust Game Performance and the Frame Budget in Space3d
description: Rust game performance in Space3d: never block the frame, draw with few calls, upload only changes. See the rules and how to measure them on a million cubes.
date: 2026-12-12
slug: frame-budget-in-space3d
tags: [daily, performance, rust, rendering]
image: /img/blog/2026-12-12-frame-budget.webp
image_width: 1920
image_height: 1080
alt: A rainbow-colored field of a million small cubes rolling in waves, with the Space3d stats window showing one indirect draw call and 513 KiB uploaded per frame
---

Rust game performance in Space3d comes down to three rules: never block the frame, draw many things with few draw calls, and upload only what changed. The picture above is frame 900 of the `instancing_million` example, rendered headless by the engine: one million cubes, and the stats window reads `1 (1 indirect)` draw calls and `513 KiB / frame` uploaded. This post turns the [performance guide](/docs/performance/) into a checklist and shows where the example proves each rule.

## What does "never block the frame" mean?

It means no system waits for I/O or heavy computation on the main thread. In Space3d, file, network and database work returns a `space3d_tasks::Task`, and CPU-heavy work such as mesh generation, pathfinding or decoding goes to the compute pool. Results come back on the main thread in `PreUpdate`, through `AsyncQueue::spawn_then`, `track` or `compute_then`. `Task::block()` exists for tools and tests only, and the guide says never to call it from a system.

The million-cube example follows the rule. Building a million instances is too much work for one frame, so it runs on the compute pool and registers the buffer when it is done:

```rust
ctx.resources.expect_mut::<AsyncQueue>().compute_then(
    move || {
        let side = options.side();
        (0..options.count).map(|i| instance(i, side, 0.0)).collect::<Vec<_>>()
    },
    move |ctx, instances: Vec<InstancePacked>| {
        let buffer = ctx
            .resources
            .expect_mut::<InstanceBuffers>()
            .insert(InstanceBuffer::from_vec(instances, usage));
        // ... spawn one InstancedMesh that points at the buffer
    },
);
```

A side effect shows up in captures: a headless render at frame 120 of this example had the stats window at `0` draws and `0` instances, because the field had not arrived yet. The frames in this post are numbers 900, 1300 and 1700. The full source is [`src/examples/instancing_million/src/main.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/instancing_million/src/main.rs); for asset streaming see the [async loading post](/blog/async-asset-loading-rust-game-engine/) and its [example source](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/async_loading/src/main.rs).

## How do you draw many things with few draw calls?

Let the renderer batch for you, and use explicit instance buffers when the count gets large. Every entity with `Mesh3d + Material + GlobalTransform` is sorted by pipeline, material and mesh, and each run becomes one instanced draw. Equal materials are interned, so 1,000 entities with equal but separate `Material` values are still one draw. For 100k to 1M+ objects without per-entity ECS cost, you register an `InstanceBuffer` and spawn one `InstancedMesh`. The technique is called [geometry instancing](https://en.wikipedia.org/wiki/Geometry_instancing).

The guide lists four instance layouts: `InstanceTransform` (64 bytes, a model matrix), `InstanceTransformColor` (80 bytes), `InstanceCompact` (32 bytes) and `InstancePacked` (32 bytes, with position, scale, a snorm16 quaternion, an unorm8 color and a texture layer). The example uses the packed one, so its million instances are 30 MiB.

![Space3d instancing_million at frame 1300: the cube field seen at a lower angle, one indirect draw call and 6.4 million triangles in the stats window](/img/blog/2026-12-12-frame-budget-2.webp)

On adapters with compute and indirect draws, a compute pass frustum-culls the instances and writes indirect draw arguments, so a batch becomes one `multi_draw_indexed_indirect` call on the [wgpu render pass](https://docs.rs/wgpu/latest/wgpu/struct.RenderPass.html). The chosen path is reported in `RenderStats::draw_path`: `GpuMultiDrawCount` on Vulkan and DX12, `GpuMultiDraw` on Metal, and `CpuDirect` with CPU sphere and box tests on WebGL2 and GLES. The frame above ran on `GpuMultiDraw` and reports 6,404,688 triangles, fewer than the 12 million a million cubes would cost, because [frustum culling](https://en.wikipedia.org/wiki/Frustum_culling) drops the cubes outside the view. The details of that pass are in the [instancing post](/blog/instancing-million-cubes-rust-wgpu/) and in the renderer's [ARCHITECTURE.md](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-render/ARCHITECTURE.md).

## How do you upload only what changed?

Space3d keeps the bookkeeping at three levels. Buffer uploads go through a staging belt: copies land in mapped staging memory in 4 MiB chunks that are recycled once the GPU is done, and copies of 1 MiB or more are split across worker threads. User instance buffers record dirty ranges on every mutating accessor (`set`, `get_mut`, `range_mut`, `push`), merging ranges within 16 instances, keeping at most 64 ranges, and falling back to one full copy past 50 % dirty. Renderer-owned buffers keep a CPU shadow and upload only the bytes that differ.

The guide's summary is concrete: a static scene with a still camera uploads 0 bytes per frame, and moving one entity uploads one 64-byte matrix. The example shows the dirty-range case. A moving wave rewrites a band of 16,384 instances per frame:

```rust
for (offset, inst) in buf.range_mut(start..end).iter_mut().enumerate() {
    *inst = instance(start + offset, side, t);
}
```

That is 16,384 instances at 32 bytes, 512 KiB, instead of the full 30.5 MiB, and the window shows `513 KiB / frame`. Buffers also grow by 1.5x (meshes 2x) and are reused, so steady-state frames do not reallocate.

![Space3d instancing_million at frame 1700: the cube field at a shallow angle with the wave band still uploading 513 KiB per frame](/img/blog/2026-12-12-frame-budget-3.webp)

## How do you measure a frame budget?

You read the engine's own counters before guessing. The `RenderStats` resource holds draw calls (direct, indirect and multi), batches, instances, triangles, `bytes_uploaded`, `instance_bytes_uploaded`, buffer reallocations, compute dispatches, the draw path and meshes and textures uploaded. The example prints a line from it every 120 frames and puts it in the window title. With the `ui` feature, F3 shows the debug overlay (FPS, frame-time graph, ticks, render stats) and F4 the profiler, which breaks the frame into per-system timings from `tracing` spans and the renderer's own `render.*` parts, documented in the [frame page](/docs/graphics/frame/).

The top-left box in every frame of this post is that overlay: `60.0 fps 16.67 ms`, `draws 1`, `upload 513K`. For regressions, the [testing guide](/docs/testing/) gives you `assert_frame_budget`, `RenderBudget` (for example `max_draw_calls(10)` and `max_bytes_uploaded(64)`) and `assert_max_allocations`, so a budget is a failing test rather than a hope. For micro-benchmarks, the engine has [criterion](https://criterion-rs.github.io/book/) benches for the schedule, instancing, texture operations, SQLite inserts and physics, run with `space3d bench` or `cargo bench`.

## Which build settings matter?

Generated projects and the engine workspace use a profile aimed at fast iteration without slow code:

```toml
[profile.dev]
opt-level = 1
[profile.dev.package."*"]
opt-level = 3
[profile.release]
lto = "thin"
codegen-units = 1
```

Your own crate stays at `opt-level = 1`, which compiles quickly, while dependencies are fully optimized once. Release builds use thin LTO and one codegen unit, and release web builds also run `wasm-opt -Oz` when binaryen is installed. The meaning of each field is in the Cargo book's page on [profiles](https://doc.rust-lang.org/cargo/reference/profiles.html). For compile times see the [build speed post](/blog/build-speed-in-space3d/), and for WebAssembly size the [web size post](/blog/web-size-in-space3d/).

## Questions developers ask

### Why did my capture show zero draws?

Probably because the content is built off the frame. The example builds its instances on the compute pool, and at frame 120 of a headless run none had arrived. Capture later; the frames here use 900 and above.

### Is the frame rate in the screenshots the real speed?

No. The headless runner paces frames against deadlines, so frame-to-frame `Time::delta` reflects the fixed step, not cost, as the testing guide explains. The `60.0 fps` in the overlay is therefore pacing. The guide's measured numbers for this example, on an Apple M4 Max with Metal, are 1 indirect draw call and 512 KiB uploaded per frame, running at 120 fps limited by vsync.

### Do I need to hand-write instance code for every case?

No. Automatic instancing already batches ordinary entities with equal materials. Explicit buffers are for 100k to 1M+ objects, and any `Pod` struct with an `InstanceLayout` works, with the shader generated for it, per the guide.

## Watch it

[How To Render 2 Million Objects At 120 FPS](https://www.youtube.com/watch?v=6mNj3M1il_c) by Tarodev tackles the same problem in Unity, and [GPU Instancing explained](https://www.youtube.com/watch?v=xarFKnATwVs) is a shorter introduction. The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine in motion, and the [SpaceCorps game blog](https://play.spacecorps.tech/blog/) follows the game built on it.

## Try it

```text
cargo run -p instancing_million --release
cargo run -p instancing_million --release -- --static
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=cubes.png SPACE3D_SCREENSHOT_AT_FRAME=900 \
  cargo run -p instancing_million --release --features space3d/test
```

The first command runs the animated field, the second uploads nothing per frame, and the third writes a frame like the ones above. The source and engine are on [GitHub](https://github.com/SpaceCorps/Space3d), the rules are in the [performance guide](/docs/performance/), and [getting started](/docs/getting-started/) covers the first project.
