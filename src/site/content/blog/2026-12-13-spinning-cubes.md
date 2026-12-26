---
title: Rust GPU Instancing: 52,500 Spinning Cubes in Space3d
description: Rust GPU instancing in Space3d: 2,500 ECS cubes batch into a few draws while 50,000 explicit instances orbit them. Run the spinning_cubes example and read its stats.
date: 2026-12-13
slug: rust-gpu-instancing-spinning-cubes
tags: [daily, rendering, instancing, platform, examples]
image: /img/blog/2026-12-13-spinning-cubes.webp
image_width: 1920
image_height: 1080
alt: A lit grid of red, blue, green and dark cubes in perspective, ringed by thin rainbow-colored orbiting lines made of thousands of tiny instances
---

Rust GPU instancing is the reason a scene of tens of thousands of objects can still be a handful of draw calls. The picture above is frame 60 of `spinning_cubes`, an example in the `space3d-platform` crate, rendered by the engine without a visible window: a lit 50 by 50 grid of cubes and, around it, 50,000 tiny instances orbiting in colored rings. This post reads the example's source, explains how its two halves reach the GPU differently, and shows the renderer's own counters for the run.

## What does the spinning_cubes example draw?

Two things at once. The grid is 2,500 ordinary ECS entities, each with a `Mesh3d`, a `Material`, a `Transform` and a `Spin` component that rotates it. The rings are one entity with an `InstancedMesh` that points at an `InstanceBuffer` of 50,000 small cubes, which the `orbit` system repositions every frame. The scene is lit by one directional light, one blue point light and a low ambient term, and the camera looks down at the grid from `(0, 22, 38)`.

The example is deliberately a stress test of the two paths the [performance guide](/docs/performance/) describes: automatic batching for entities, and explicit instance buffers for counts where an entity per object is too much. The full file is [`spinning_cubes.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-platform/examples/spinning_cubes.rs), about 220 lines, and it uses only the public prelude of `space3d_core`, `space3d_platform` and `space3d_render`.

## How do 2,500 entities become a few draw calls?

The renderer sorts every entity that has `Mesh3d`, `Material` and a transform by pipeline, material and mesh, and each run becomes one instanced draw. The example shares one cube mesh and cycles through a palette of four materials, so the grid collapses into four batches no matter how many cubes there are:

```rust
for x in 0..GRID {
    for z in 0..GRID {
        let p = Vec3::new(x as f32 - GRID as f32 / 2.0, 0.0, z as f32 - GRID as f32 / 2.0);
        let m = palette[((x + z) % palette.len() as i32) as usize].clone();
        let axis = Vec3::new((x % 3) as f32 - 1.0, 1.0, (z % 3) as f32 - 1.0).normalize();
        ctx.world.spawn((
            Transform::from_xyz(p.x, (x as f32 * 0.3).sin() * 0.5, p.z),
            Mesh3d(cube),
            m,
            Spin(axis * (0.5 + ((x * 7 + z * 3) % 10) as f32 * 0.15)),
        ));
    }
}
```

Each cube gets a clone of one of the four materials, and the guide says equal materials are interned, so separate but equal `Material` values still batch together. The palette mixes dielectric and metallic values through `with_metallic_roughness`; the third entry is fully metallic, which is why one in four cubes reads darker in the frame. This is [geometry instancing](https://en.wikipedia.org/wiki/Geometry_instancing) driven from an [entity component system](https://en.wikipedia.org/wiki/Entity_component_system): you write ordinary spawns, and the batching is the renderer's job.

![The same spinning_cubes scene captured at 1280x720 headless size, showing the cube grid and orbit rings from the same camera](/img/blog/2026-12-13-spinning-cubes-2.webp)

## How are 50,000 instances animated?

The second half skips the ECS entirely. `setup` builds an `InstanceBuffer` of `InstancePacked` values, inserts it into the `InstanceBuffers` resource and spawns one `InstancedMesh`:

```rust
let buffer = InstanceBuffer::from_vec(
    vec![InstancePacked::new(Vec3::ZERO, Quat::IDENTITY, 1.0, Vec4::ONE, 0); ORBIT],
    BufferUsage::Dynamic,
);
let handle = ctx.resources.expect_mut::<InstanceBuffers>().insert(buffer);
ctx.world.spawn((InstancedMesh {
    mesh: small,
    material: Material::default().with_emissive(Vec3::splat(0.05)),
    instances: handle,
},));
```

`InstancePacked` is the 32-byte layout from the guide: position, scale, a snorm16 quaternion, an unorm8 color and a texture layer. `BufferUsage::Dynamic` tells the renderer the contents will change. The `orbit` system then rewrites the whole slice each frame, computing an angle, a radius and a hue per instance:

```rust
for (i, inst) in buf.as_mut_slice().iter_mut().enumerate() {
    let f = i as f32 / ORBIT as f32;
    let a = f * std::f32::consts::TAU * 7.0 + t * (0.2 + f * 0.3);
    let r = 30.0 + 6.0 * (f * 40.0 + t).sin();
    // ... position, hue and color from a, r and f
    *inst = InstancePacked::new(p, Quat::from_rotation_y(a * 3.0), 1.0, color, 0);
}
```

Seven turns around the ring, a wobbling radius and a color that follows the index produce the thin rainbow lines in the picture. When a program changes only a band of a buffer, `range_mut` is the cheaper accessor, because the buffer records dirty ranges; the [frame budget post](/blog/frame-budget-in-space3d/) shows that case. Here every instance moves, so the whole buffer is the right thing to upload.

## What do the renderer stats say?

The example ends by printing `RenderStats` and also writes a summary into the window title every 30 frames. The line printed at exit for the run behind these images, 100 frames in, contained the following values:

| counter | value |
|---|---|
| `batches` | 5 |
| `instances` | 52,500 |
| `instances_drawn` | 43,434 |
| `culled` | 9,066 |
| `triangles` | 521,208 |
| `draw_path` | `GpuMultiDraw` |
| `gpu_culling` | true |
| `instance_bytes_uploaded` | 1,760,000 |

Five batches are the four grid materials plus the one orbit buffer. The 52,500 instances are the 2,500 cubes plus the 50,000 orbiters. `GpuMultiDraw` is the path the guide lists for Metal: a compute pass performs [frustum culling](https://en.wikipedia.org/wiki/Frustum_culling) and writes indirect draw arguments, which is why 9,066 instances never reach the rasterizer. The upload figure matches simple arithmetic: 50,000 instances at 32 bytes is 1,600,000, and 2,500 entity matrices at 64 bytes is 160,000. The exact culled count changes from run to run because the orbit depends on elapsed time.

![A later frame of spinning_cubes, captured at frame 400: the grid cubes have rotated to different angles while the orbit rings have shifted](/img/blog/2026-12-13-spinning-cubes-3.webp)

## How do you capture a frame like this yourself?

Run the example with `--capture`, which re-renders the window offscreen at frame 60 and saves it without blocking the frame. The system is short enough to read in full: at `frame == 60` it calls `Renderer::capture()`, polls the returned `Task` until the image arrives, and writes a PNG with the [image crate](https://docs.rs/image/latest/image/). With `--frames N` the example exits by itself and switches the platform into background mode so a scripted run does not take the focus from your editor. The engine's `SPACE3D_HEADLESS` variable sets the headless size. The frames on this page come from three runs: frame 60 at two sizes, and one with the capture frame changed to 400 so the spin shows.

## Questions developers ask

### When should I use an InstanceBuffer instead of entities?

When the count is large and the objects do not need per-entity behavior. The guide positions explicit buffers for 100k to 1M+ objects without per-entity ECS cost. For a few thousand objects that share materials, plain entities already batch, as the grid here shows. The [instancing post](/blog/instancing-million-cubes-rust-wgpu/) pushes the explicit path to one million cubes.

### What happens on WebGL2 or other downlevel GPUs?

The draw path falls back to `CpuDirect`, where the CPU does sphere and box culling instead of a compute pass. In this example, pressing `C` toggles `RenderSettings::draw_path` between the best path and `CpuDirect`, so you can compare both on your own machine. The [quality tiers post](/blog/graphics-quality-tiers-rust-low-medium-high-ultra/) covers the downlevel paths, and the [browser post](/blog/rust-game-in-the-browser-wasm-webgpu-webgl2/) covers the web build.

### Is this the same renderer the other examples use?

Yes. The scene goes through the same `RenderPlugin` and `Renderer` as [hello cube](/blog/rust-game-engine-hello-world-spinning-cube/) and the [graphics showcase](/blog/graphics-showcase-300-ships-100k-particles-rust/). This example opens its window directly with `PlatformPlugin` and `WindowPlugin::titled` from `space3d-platform`.

## Watch it

[GPU Instancing explained](https://www.youtube.com/watch?v=xarFKnATwVs) is a short introduction to the technique, and [How To Render 2 Million Objects At 120 FPS](https://www.youtube.com/watch?v=6mNj3M1il_c) shows the same problem in Unity. The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine itself in motion, and the [SpaceCorps game blog](https://play.spacecorps.tech/blog/) follows the game built on it. The renderer talks to the GPU through [wgpu](https://wgpu.rs).

## Try it

```text
cargo run -p space3d-platform --example spinning_cubes --release
cargo run -p space3d-platform --example spinning_cubes -- --frames 120
cargo run -p space3d-platform --example spinning_cubes -- --capture shot.png --frames 90
```

The first command opens the window (`Esc` quits, `C` toggles the draw path), the second exits by itself, and the third writes a frame like the ones above. The engine and the example are on [GitHub](https://github.com/SpaceCorps/Space3d), the rules behind the numbers are in the [performance guide](/docs/performance/) and the [graphics docs](/docs/graphics/), and [getting started](/docs/getting-started/) covers the first project.
