---
title: Timing a Rust gameplay edit, all the way through linking
description: A Windows experiment with a precompiled Space3d player, ten real changes to movement speed, four simultaneous builds and a test for stale game code.
date: 2026-12-28
slug: rust-gameplay-build-time
tags: [rust, performance, runtime]
---

The sphere should end up at **3.01**. If it stops at 3.00, a fast build is worthless. We changed its speed, compiled the game, linked a new executable and asked the engine where the sphere actually went.

For a tiny Windows x64 game using a precompiled Space3d player, the median time from starting the build script to finishing the link was **326 ms**. Here is what went into that number and how to reproduce it.

## What changed on every run?

The [game](https://github.com/SpaceCorps/Space3d/blob/8ff8293ae57d6592ca5102e26815ff82a784ef06/src/rust-player/game.rs) moves a sphere in a small scene. We changed the speed constant ten times, starting at 3.01 and finishing at 3.10, in increments of 0.01.

After each link we ran the new executable without a window. The test holds the right arrow and advances the engine 61 ticks. Why 61? The game reads the position **before** applying the movement for each tick. On the 61st call it sees the result of the previous 60 steps, exactly one second of motion at 60 Hz.

The benchmark checks the printed position against the new speed and verifies that the modification times of the native engine and Rust adapter stayed the same. A stale executable, a movement regression or an unexpected rebuild invalidates the run.

## What did we measure?

We used Windows x64 on an AMD Ryzen 9 7950X3D, PowerShell 7, Rust 1.98.1 with the MSVC target and Rust’s bundled LLD linker. The native engine came from the signed [v0.3.0 release](https://github.com/SpaceCorps/Space3d/releases/tag/v0.3.0).

| Concurrent builds | Timed edits | Fastest | Median | Slowest |
| --- | ---: | ---: | ---: | ---: |
| 1 | 10 | 310.2 ms | 326.4 ms | 354.9 ms |
| 4 | 40 | 322.5 ms | 357.1 ms | 405.1 ms |

The four workers started each round together, each with a separate copy of the game. The second row summarizes 40 individual build times. It does **not** measure the time to finish all ten rounds.

The [build script](https://github.com/SpaceCorps/Space3d/blob/8ff8293ae57d6592ca5102e26815ff82a784ef06/src/rust-player/build.ps1) checks file hashes, invokes `rustc` on the gameplay source and links the executable. The timer includes those steps. It excludes the first download, building the adapter, opening PowerShell, writing the edit, waiting for the other workers and running the result.

## Try it on your machine

Use Windows x64 with PowerShell 7, Git, rustup and the MSVC build tools. These commands check out the [exact benchmark revision](https://github.com/SpaceCorps/Space3d/blob/8ff8293ae57d6592ca5102e26815ff82a784ef06/src/rust-player/benchmark.ps1). The first build needs an internet connection.

```powershell
git clone https://github.com/SpaceCorps/Space3d.git
Set-Location Space3d
git switch --detach 8ff8293ae57d6592ca5102e26815ff82a784ef06
rustup toolchain install 1.98.1-x86_64-pc-windows-msvc
Set-Location src/rust-player
./build.ps1 -Test
./benchmark.ps1
./benchmark.ps1 -Workers 4
```

Open `out/timings-1.csv` and `out/timings-4.csv`. Each row records a worker, round, speed, elapsed milliseconds and the engine’s result. Check the slowest row as well as the median. A single slow link can keep everyone waiting for the next round.

## What would change in a larger game?

This sample has one tiny gameplay crate and a small adapter. It calls the compiler directly, so it never waits on a Cargo workspace lock. A game with hundreds of crates can spend time waiting for the build directory, rebuilding dependents of a shared type, or linking a much larger executable. This experiment measures neither a full game build nor memory savings.

For your own project, time a change to one gameplay rule and a change to a type used by many systems separately. Include the link in both runs. If only the second edit is slow, inspect the dependent crates before spending time optimizing the engine build. The [Unified Runtime design](/blog/space3d-unified-runtime/) addresses the engine part of the problem. The shape of the game still matters.
