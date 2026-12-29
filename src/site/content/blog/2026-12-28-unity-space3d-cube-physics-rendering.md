---
title: Space3D and Unity benchmarks for 10,000 falling cubes
description: We recreated two published Unity benchmarks in Space3D and measured physics, GPU passes and memory for falling boxes and a wave of 20,000 cubes.
date: 2026-12-28
slug: unity-space3d-cube-physics-rendering
tags: [performance, csharp, unity, physics, rendering]
image: /img/blog/2026-12-28-cube-drop.png
image_width: 1920
image_height: 1080
alt: A stack of 10,000 blue, turquoise and orange cubes falling towards the floor in Space3D, captured before the first impact.
---

On a busy development PC, it took **111.05 ms** on average for Space3D 0.3.0 to simulate one step of a 10,000-cube pile. In a separate run, the GPU spent a median **0.790 ms** across timed passes drawing it at 1080p. If this were our game, we’d start by reducing the number of active rigid bodies.

We recreated two published Unity experiments in [Space3D 0.3.0](https://github.com/SpaceCorps/Space3d/releases/tag/v0.3.0). The first drops a stack of boxes and times the physics. The second draws a moving disc of 20,000 cubes without any physics at all.

**We ran Space3D on Windows with a Ryzen 9 7950X3D and a GeForce RTX 4090.** The Unity figures come from the authors’ own machines. You can compare the workloads, see how costs change with scale and reproduce our side. Ranking engines would require running both builds on the same hardware.

## Five seconds of falling boxes

At 60 Hz, a game gets 16.67 milliseconds between physics updates. For just under a second, gravity is nearly the only thing happening to our boxes. Then the bottom layer hits the floor and every layer above it has to find somewhere to rest.

We used the [grid sizes and positions](https://github.com/wumeiyao/unity_box3d_bechmark/blob/b86a064bcf6fae0552785976c9ada22c8a907ef2/Assets/Scripts/Box3D/Runtime/PlayerBenchmarkRunner.cs) from wumeiyao’s Unity Box3D benchmark. Each box is a metre wide. Its neighbours start five centimetres away. The bottom layer has four metres to fall under gravity of 10 m/s².

In Space3D, C# builds the stack one layer at a time. The entire loop in `Drop.Start()` runs once when the game begins.

```csharp
for (int i = 0; i < layers; ++i)
    Spawn("assets/layer.ron", new Vector3(0, 4.5f + i * 1.05f, 0));
```

C# makes just 20 spawn calls for the largest stack. There’s no per-cube C# update loop. From there, the [Rust physics system](https://github.com/SpaceCorps/Space3d/blob/v0.3.0/src/crates/space3d-physics/src/lib.rs) moves the bodies using Rapier. We ran 300 steps at 60 Hz with drawing off. We kept the first impact in the sample and repeated each size three times.

### Physics time in milliseconds per step

We took the Unity column from the **Unity PhysX** rows in the [standalone player CSV](https://github.com/wumeiyao/unity_box3d_bechmark/blob/b86a064bcf6fae0552785976c9ada22c8a907ef2/BenchmarkResults/PlayerBuild/PlayerBatchScaleAggregate3x_20260704_151737.csv). The [original report](https://github.com/wumeiyao/unity_box3d_bechmark/blob/b86a064bcf6fae0552785976c9ada22c8a907ef2/Docs/Box3D_Physics_Test_Report_20260704.md) used Unity 2022.3.34f1 with IL2CPP on an ARM64 Mac. It doesn’t identify the chip model. Read each pair as **mean / p95** in milliseconds. We averaged each statistic across three runs. Five percent of steps in a run take at least as long as its p95.

| Cubes | Grid × layers | Unity PhysX, Mac (ms) | Space3D, Windows (ms) |
| ---: | --- | ---: | ---: |
| 500 | 10 × 10 × 5 | 0.334 / 0.457 | 0.908 / 2.265 |
| 1,000 | 10 × 10 × 10 | 0.624 / 0.866 | 3.387 / 5.982 |
| 2,000 | 20 × 20 × 5 | 1.225 / 1.731 | 3.300 / 8.754 |
| 5,000 | 25 × 20 × 10 | 3.523 / 5.239 | 43.135 / 71.934 |
| 10,000 | 25 × 20 × 20 | 7.552 / 11.095 | 111.048 / 156.703 |

Unity’s published mean was lower at every size. At 10,000 cubes, Unity reported 7.55 ms per step. Our three Space3D runs averaged between 70.29 and 135.56 ms per step. Even the quickest run missed the 16.67 ms budget.

**The machine matters.** Other builds were running, and total CPU use during the simulation tests ranged from 68.7% to 100.0%. These are wall-clock times on a shared workstation. We can’t tell how much of the gap came from the hardware, the background work or the engines.

Look at the 1,000 and 2,000 rows. The smaller pile averaged slightly more time per step. It was twice as tall, and one of its three runs took 5.87 ms per step while the other two were close to 2.15 ms. The difference between the rows is smaller than the variation between repeats.

The piles behaved differently, too. At step 300, all 5,000 Space3D boxes had gone to sleep, meaning the solver could skip work on them. In Unity, [4,997 were still awake](https://github.com/wumeiyao/unity_box3d_bechmark/blob/b86a064bcf6fae0552785976c9ada22c8a907ef2/BenchmarkResults/PlayerBuild/PlayerBatchScaleRaw3x_20260704_151737.csv). With 20 layers, both engines still had nearly all 10,000 boxes awake. All 15 Space3D runs kept the expected body count. The lowest cube centre finished between 0.498 and 0.500 m above the floor, close to the 0.5 m we expected. We didn’t compare individual trajectories.

What counts as a physics step also differs. The [Unity test](https://github.com/wumeiyao/unity_box3d_bechmark/blob/b86a064bcf6fae0552785976c9ada22c8a907ef2/Assets/Scripts/Box3D/Benchmarks/PhysXBenchmarkBackend.cs) calls `PhysicsScene.Simulate` after creating its objects. Our timer wraps the physics system, including first-step body registration, synchronisation with the engine, simulation, writing poses back and emitting contact events. It excludes C# callbacks and scene loading. The solvers also make different decisions about when a body can sleep.

## How long does it take to draw the pile?

The Unity physics test used colliders without visible meshes. To see the cost of drawing the pile, we ran a second Space3D process at 1920 × 1080 with a fixed camera, three cube colours and a directional light casting shadows.

| Cubes | Main scene (ms) | Shadows (ms) | All timed GPU passes (ms) | Peak working set (MiB) |
| ---: | ---: | ---: | ---: | ---: |
| 500 | 0.029 | 0.006 | 0.046 | 393.2 |
| 1,000 | 0.033 | 0.010 | 0.054 | 394.9 |
| 2,000 | 0.042 | 0.016 | 0.070 | 400.1 |
| 5,000 | 0.153 | 0.047 | 0.231 | 434.7 |
| 10,000 | 0.590 | 0.110 | 0.790 | 532.1 |

The first two columns of timings are included in the third. We used the renderer’s [GPU timestamps](https://github.com/SpaceCorps/Space3d/blob/v0.3.0/src/crates/space3d-gpu/src/timing.rs) from frames 31–300 and took the median of three run medians. GPU passes can overlap, and these times omit CPU work such as submitting the draw commands. Adding that sum to the physics time won’t predict FPS.

The 10,000-cube Windows player occupied **115.5 MiB on disk**, including its runtime and our instrumented native library. The table shows the median of three peak working sets, the amount of process memory resident in RAM. The Unity physics report doesn’t give us a player size or a rendered pile to compare.

## A rendering test with 20,000 moving cubes

[Framedash’s Unity experiment](https://framedash.dev/en/blog/unity-draw-calls-vs-gameobject-overhead-en/) asks a different question. What happens when you move every cube on every frame, but give the renderer a single array of instances instead of thousands of separate objects?

Framedash used Unity 6000.4.11f1, the built-in forward renderer, Mono and D3D12 on a Core i5-13500 and RTX 4070 Ti. The camera orbits the disc as a sine wave lifts each row. At 1080p with shadows and VSync off, they recorded two minutes after a 15-second warmup.

| Unity drawing method | Draw calls | Median frame (ms) | p95 frame (ms) | Median GPU (ms) |
| --- | ---: | ---: | ---: | ---: |
| One GameObject and MeshRenderer per cube | 20,001 | 8.948 | 10.644 | 0.909 |
| Same objects, GPU instancing enabled | 153 | 8.709 | 12.919 | 0.703 |
| One script calling RenderMeshInstanced | 60 | 1.678 | 2.774 | 0.232 |

Switching on instancing erased almost all the draw calls. It saved only 0.239 ms at the median, and the slow frames got worse. The big change came when one script supplied the transforms directly. In a [separate memory run](https://framedash.dev/en/blog/unity-memory-numbers-explained-en/), Framedash reported a median Windows working set of **852.4 MB** with individual objects and **412.0 MB** with direct instancing.

![A wave crossing a disc of 20,000 blue cubes in the Space3D renderer.](/img/blog/2026-12-28-cube-wave.png)

### The closest Space3D equivalent

Space3D 0.3.0’s [C# bridge](https://github.com/SpaceCorps/Space3d/blob/v0.3.0/src/dotnet/src/Space3d/Wire.g.cs) has room for 16,384 rows. A separate C# row for each of the 20,000 cubes wouldn’t fit. We used one native Rust instance buffer and rewrote every position and colour on every frame. This measures the native rendering path. We didn’t measure 20,000 C# calls.

We matched the resolution, moving camera, shadow setting, warmup and recording time. We chose our own cube spacing, wave and camera path. Our Vulkan run rendered offscreen, so the interval between callbacks includes waiting for the renderer but excludes presenting to a display.

The renderer reported one draw for 20,000 instances and 240,000 triangles. Across 124,623 frames, the median Space3D interval was **0.9335 ms** and p95 was **1.118 ms**. Timed GPU passes summed to a median **0.135 ms**. The process had a median working set of **335.1 MiB**. The host averaged 99.5% CPU use. Framedash measured Unity frame time and GPU time using Unity’s own counters, so the two sets of timings measure different things.

For a C# game, start by asking which cubes a player can actually touch. Give those cubes bodies. Draw the rest in batches if they only need to follow a wave. If the whole pile needs to collide, benchmark the moment of impact before spending time on the materials.

## Run it yourself

[Benchmark source, commands and samples](https://github.com/SpaceCorps/Space3d/tree/ec9f632693eb75649c097616c09222043d88a112/src/benchmarks/cube-drop) include the C# scene, Rust timing probes, native wave example and the checks we ran. To get a feel for the two workloads first, try the [physics playground](/blog/physics-engine-rust-rapier-playground/) and the [instancing demo](/blog/instancing-million-cubes-rust-wgpu/).
