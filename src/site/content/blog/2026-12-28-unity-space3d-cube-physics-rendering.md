---
title: C# vs Rust in Space3D with 10,000 falling cubes
description: We ran the same two scenes in C# and Rust on one PC, measured simulation, rendering and memory, and compared the workloads with published Unity benchmarks.
date: 2026-12-28
slug: unity-space3d-cube-physics-rendering
tags: [performance, csharp, rust, unity, physics, rendering]
image: /img/blog/2026-12-28-cube-drop.png
image_width: 1920
image_height: 1080
alt: A stack of 10,000 blue, turquoise and orange cubes falling towards the floor in Space3D, captured before the first impact.
---

We gave C# and Rust the same two jobs in Space3D. First, drop a pile of boxes and let the physics engine sort out the collisions. Then turn physics off and make the game code move 20,000 cubes on every frame.

With 10,000 falling cubes on a busy PC, a simulation tick took **174.48 ms in the C# game** and **173.82 ms in the Rust game**. Both spent over 98% of that time in the same Rust physics system. The clearest difference was on disk. The standalone Rust build was **97 MiB smaller**.

Both versions use [Space3D 0.3.0](https://github.com/SpaceCorps/Space3d/releases/tag/v0.3.0) on Windows x64, a Ryzen 9 7950X3D and an RTX 4090. We ran four pairs at each size, switching which language went first each round. We kept the [original Unity sources](https://github.com/SpaceCorps/Space3d/blob/ec9f632693eb75649c097616c09222043d88a112/src/benchmarks/cube-drop/README.md) separate because those numbers come from different machines.

## What changes when you switch languages?

We used the [grid sizes and positions](https://github.com/wumeiyao/unity_box3d_bechmark/blob/b86a064bcf6fae0552785976c9ada22c8a907ef2/Assets/Scripts/Box3D/Runtime/PlayerBenchmarkRunner.cs) from wumeiyao’s Unity Box3D benchmark. Each box is a metre wide. Its neighbours start five centimetres away. The bottom layer has four metres to fall under gravity of 10 m/s².

The C# game loads a horizontal layer of cubes with one call to `Spawn`. Here’s the loop in [Drop.Start()](https://github.com/SpaceCorps/Space3d/blob/a381cb1a7641e639b01424b8bcfe8d62130f1b98/src/benchmarks/cube-drop/Drop.cs).

```csharp
for (int i = 0; i < layers; ++i)
    Spawn("assets/layer.ron", new Vector3(0, 4.5f + i * 1.05f, 0));
```

The [native Rust game](https://github.com/SpaceCorps/Space3d/blob/a381cb1a7641e639b01424b8bcfe8d62130f1b98/src/benchmarks/cube-drop/paired_drop.rs) loads the same two scene files and calls the engine’s scene loader directly.

```rust
for i in 0..layers {
    spawn(&layer, Vec3::new(0.0, 4.5 + i as f32 * 1.05, 0.0));
}
```

Both loops run just 20 times for the biggest stack. After that, [Rapier in Rust](https://github.com/SpaceCorps/Space3d/blob/v0.3.0/src/crates/space3d-physics/src/lib.rs) moves every box. The C# player also prepares the state that game code can read, calls the game and applies changes. That work happens even though this game has no per-cube update script.

## How long does a simulation tick take?

At 60 Hz the budget is **16.67 ms**. We timed one complete tick at a time with rendering off, including the C# callback where applicable. The physics columns show the part of each tick spent in the Rust physics system. All values are milliseconds.

| Cubes | C# tick (ms) | Rust tick (ms) | C# player physics (ms) | Rust player physics (ms) |
| ---: | ---: | ---: | ---: | ---: |
| 500 | 1.881 | 1.644 | 1.420 | 1.264 |
| 1,000 | 5.123 | 5.143 | 4.556 | 4.594 |
| 2,000 | 12.414 | 12.729 | 11.582 | 11.930 |
| 5,000 | 56.734 | 62.826 | 55.429 | 61.578 |
| 10,000 | 174.478 | 173.816 | 172.558 | 172.061 |

Each run lasted 300 ticks. We excluded the first tick, which loads the scene, and the last, which saves the final poses. We kept the first impact. The table shows the median of four run means.

**At 2,000 cubes both games fit the budget on average, but both missed it during slower ticks.** The median of the four 95th-percentile tick times was 22.55 ms for C# and 23.84 ms for Rust. At 5,000 cubes even the fastest run of either game missed the budget on average.

The four 10,000-cube runs averaged **98.75–184.21 ms for C#** and **100.34–191.83 ms for Rust**. Total CPU use hit 100% in many runs. The faster player changed between runs, and the time spent in the shared physics system varied by much more than the gap between the columns. These numbers describe a busy development PC.

How much did it cost to pass state between Rust and C#? At 10,000 cubes the [engine’s four counters](https://github.com/SpaceCorps/Space3d/blob/v0.3.0/src/crates/space3d-dotnet-host/src/lib.rs) for packing state, calling the C# game, executing commands and applying changes totalled **0.309 ms per tick**. Preparing the state took 0.291 ms and the callback took 0.018 ms. Those intervals are already included in the C# tick.

**Did the games produce the same result?** At all five sizes, sorting the final positions and rotations of every dynamic body gave identical data, down to the last bit. The screenshots at frame 90 also matched byte for byte. We didn’t compare individual trajectories.

## Drawing the same pile at 1080p

We rendered the scene separately in each player at 1920 × 1080, with the same camera, three colours, a directional light and shadows. Both use the same Rust renderer and Vulkan driver.

| Cubes | C# GPU passes (ms) | Rust GPU passes (ms) | C# peak RAM (MiB) | Rust peak RAM (MiB) |
| ---: | ---: | ---: | ---: | ---: |
| 500 | 0.047 | 0.047 | 393.1 | 363.9 |
| 1,000 | 0.055 | 0.053 | 390.3 | 359.8 |
| 2,000 | 0.069 | 0.069 | 395.8 | 369.3 |
| 5,000 | 0.109 | 0.109 | 425.1 | 394.2 |
| 10,000 | 0.166 | 0.165 | 522.9 | 490.6 |

On disk the 10,000-cube C# player took **115.5 MiB** including the .NET runtime, game and instrumented engine library. The Rust executable and the same two scene files took **18.5 MiB**. These are uncompressed test builds. The C# player carries a general-purpose runtime and shell that the standalone Rust example leaves out.

We summed the [GPU timestamps](https://github.com/SpaceCorps/Space3d/blob/v0.3.0/src/crates/space3d-gpu/src/timing.rs) for each available frame from 31 through 300 and took the median of four run medians. Passes can overlap. Their sum excludes CPU submission and presentation, so adding it to a simulation tick won’t predict FPS. RAM is the median peak Windows working set of the four rendered runs.

## What if C# moves all 20,000 cubes?

![A wave crossing a disc of 20,000 blue cubes in the Space3D renderer.](/img/blog/2026-12-28-cube-wave.png)

In the falling pile, the solver decides where every cube goes. In the wave, our code calculates the height and colour of every cube on every frame. This time we can change just that calculation.

Space3D 0.3.0 has a [16,384-row limit](https://github.com/SpaceCorps/Space3d/blob/v0.3.0/src/dotnet/src/Space3d/Wire.g.cs) for individual objects in C#. We built a **custom benchmark interface** that makes one call per frame. The [C# routine](https://github.com/SpaceCorps/Space3d/blob/a381cb1a7641e639b01424b8bcfe8d62130f1b98/src/benchmarks/cube-drop/WavePair.cs) fills two arrays in that call. The [Rust routine](https://github.com/SpaceCorps/Space3d/blob/a381cb1a7641e639b01424b8bcfe8d62130f1b98/src/benchmarks/cube-drop/paired_wave.rs) fills the same arrays directly. Both run in the same .NET launcher and use the same native library to pack and draw 20,000 instances in one draw call.

| Measurement | C# (ms) | Rust (ms) |
| --- | ---: | ---: |
| Median height and colour update | 0.1399 | 0.1297 |
| p95 update | 0.1647 | 0.1563 |
| Median frame interval | 0.8408 | 0.8418 |
| p95 frame interval | 1.0084 | 1.0079 |
| Median sum of GPU passes | 0.1343 | 0.1344 |

Rust finished the calculation first in all four pairs. At the median it saved about **10 microseconds** per frame, with one callback included in the C# timing. The typical frame intervals differed by only **one microsecond**, and the order flipped between runs. Neither version had a consistent frame-time advantage.

We checked every height and green value across all 3,600 phases of one cycle. All 72 million height and colour pairs matched exactly on this PC. For each timed run, we warmed up for 3,600 frames and recorded the next 10,800. The table shows the median of each statistic over four runs per language. Total CPU use ranged from 54.9% to 100%. The interval between end-of-frame callbacks includes waiting on the renderer. The wave ran offscreen without shadows.

## How does this compare with Unity?

### Falling boxes

We took the grid sizes from wumeiyao’s Unity experiment and recreated them in Space3D. We’ve kept that original comparison here so the figures remain traceable. **These are separate runs with a different timing window.** The Space3D column measures physics alone over all 300 ticks of the C# game, including initial registration. The Unity project used a collider-only scene and timed [PhysicsScene.Simulate](https://github.com/wumeiyao/unity_box3d_bechmark/blob/b86a064bcf6fae0552785976c9ada22c8a907ef2/Assets/Scripts/Box3D/Benchmarks/PhysXBenchmarkBackend.cs) after creating the bodies.

We took the Unity column from the **Unity PhysX** rows in the [standalone player CSV](https://github.com/wumeiyao/unity_box3d_bechmark/blob/b86a064bcf6fae0552785976c9ada22c8a907ef2/BenchmarkResults/PlayerBuild/PlayerBatchScaleAggregate3x_20260704_151737.csv). The [original report](https://github.com/wumeiyao/unity_box3d_bechmark/blob/b86a064bcf6fae0552785976c9ada22c8a907ef2/Docs/Box3D_Physics_Test_Report_20260704.md) used Unity 2022.3.34f1 with IL2CPP on an ARM64 Mac. It doesn’t identify the chip model. Read each pair as **mean / p95** in milliseconds. We averaged each statistic across three runs. Five percent of steps in a run take at least as long as its p95.

| Cubes | Grid × layers | Unity PhysX, Mac (ms) | Space3D, Windows (ms) |
| ---: | --- | ---: | ---: |
| 500 | 10 × 10 × 5 | 0.334 / 0.457 | 0.908 / 2.265 |
| 1,000 | 10 × 10 × 10 | 0.624 / 0.866 | 3.387 / 5.982 |
| 2,000 | 20 × 20 × 5 | 1.225 / 1.731 | 3.300 / 8.754 |
| 5,000 | 25 × 20 × 10 | 3.523 / 5.239 | 43.135 / 71.934 |
| 10,000 | 25 × 20 × 20 | 7.552 / 11.095 | 111.048 / 156.703 |

Unity’s reported mean was lower at every size. In the original 10,000-cube test, our three means ranged from 70.29 to 135.56 ms under heavy load. Across all five sizes, host CPU use ranged from 68.7% to 100%. Our timer also included state synchronisation, pose writeback and events. These differences prevent a controlled engine ranking.

The solvers behaved differently. At tick 300 all 5,000 Space3D boxes had gone to sleep, while [4,997 Unity boxes were still awake](https://github.com/wumeiyao/unity_box3d_bechmark/blob/b86a064bcf6fae0552785976c9ada22c8a907ef2/BenchmarkResults/PlayerBuild/PlayerBatchScaleRaw3x_20260704_151737.csv). With 20 layers, both engines still had nearly all 10,000 boxes awake. The source doesn’t report disk size or GPU time for drawing the pile.

### Moving cubes

[Framedash’s Unity experiment](https://framedash.dev/en/blog/unity-draw-calls-vs-gameobject-overhead-en/) asks a different question. What happens when you move every cube on every frame, but give the renderer a single array of instances instead of thousands of separate objects?

Framedash used Unity 6000.4.11f1, the built-in forward renderer, Mono and D3D12 on a Core i5-13500 and RTX 4070 Ti. The camera orbits the disc as a sine wave lifts each row. At 1080p with shadows and VSync off, they recorded two minutes after a 15-second warmup.

| Unity drawing method | Draw calls | Median frame (ms) | p95 frame (ms) | Median GPU (ms) |
| --- | ---: | ---: | ---: | ---: |
| One GameObject and MeshRenderer per cube | 20,001 | 8.948 | 10.644 | 0.909 |
| Same objects, GPU instancing enabled | 153 | 8.709 | 12.919 | 0.703 |
| One script calling RenderMeshInstanced | 60 | 1.678 | 2.774 | 0.232 |

Switching on instancing erased almost all the draw calls. It saved only 0.239 ms at the median, and the slow frames got worse. The big change came when one script supplied the transforms directly. In a [separate memory run](https://framedash.dev/en/blog/unity-memory-numbers-explained-en/), Framedash reported a median Windows working set of **852.4 MB** with individual objects and **412.0 MB** with direct instancing.

Our closest match is the direct-instancing case. In the [original Rust-only run](https://github.com/SpaceCorps/Space3d/blob/a381cb1a7641e639b01424b8bcfe8d62130f1b98/src/benchmarks/cube-drop/wave.rs), the median offscreen interval was 0.9335 ms, timed GPU passes summed to 0.135 ms and the median working set was 335.1 MiB. That version computed the wave directly inside the instance loop. Framedash measured Unity frame and GPU time on different hardware using different counters.

## Which version would we ship?

We’d keep the game rules in C#. To run the pile at 60 Hz, we’d first reduce the number of active bodies. Rewriting the spawn loop wouldn’t fix a physics step that already exceeds the entire frame budget.

We’d choose the standalone Rust player if installed size mattered most. For the wave, Rust also has a practical advantage in 0.3.0. It can write the instance buffer directly. C# got close to the same frame interval here with a custom binding that the stock API doesn’t include.

## Run it yourself

The [C# and Rust instructions](https://github.com/SpaceCorps/Space3d/blob/a381cb1a7641e639b01424b8bcfe8d62130f1b98/src/benchmarks/cube-drop/PAIR.md) include exact build commands, a description of each timer and a script that checks the [paired samples](https://github.com/SpaceCorps/Space3d/blob/a381cb1a7641e639b01424b8bcfe8d62130f1b98/src/benchmarks/cube-drop/paired-samples.zip). The [original benchmark package](https://github.com/SpaceCorps/Space3d/tree/ec9f632693eb75649c097616c09222043d88a112/src/benchmarks/cube-drop) preserves the earlier results and their sources. You can also try the [physics playground](/blog/physics-engine-rust-rapier-playground/) and the [instancing demo](/blog/instancing-million-cubes-rust-wgpu/).
