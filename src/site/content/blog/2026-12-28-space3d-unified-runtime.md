---
title: One Rust engine for Rust and C# games
description: How Space3d’s Unified Runtime design separates gameplay builds from engine builds, and how to verify that two games use the same binary.
date: 2026-12-28
slug: space3d-unified-runtime
tags: [rust, dotnet, runtime]
---

Two programmers change the same rule. One edits a Rust constant, the other a C# field. Both want to see a faster player on screen. Why should either of them have to compile a renderer?

That question drives the **Unified Runtime in Space3d 0.4.0**. We build and optimize the engine once for each platform and processor architecture. Each game can then choose how much time to spend optimizing its own code. You can [install the runtime and test a movement change](/blog/first-runtime-game/) or browse the [downloads](/downloads/).

## Follow one movement update

There is a working example in the [Rust player experiment](https://github.com/SpaceCorps/Space3d/tree/8ff8293ae57d6592ca5102e26815ff82a784ef06/src/rust-player). It uses the native library from the Windows x64 .NET package in [v0.3.0](https://github.com/SpaceCorps/Space3d/releases/tag/v0.3.0). The name of that archive can be misleading. The engine inside is written in Rust, and this little Rust game runs without installing .NET.

In the sample, a player holds the right arrow. Here is the part of the rule that moves a sphere along the x axis.

```rust
if let Some(mut pos) = frame.position(0) {
    pos[0] = (pos[0] + frame.arrows[0] * SPEED * frame.dt).clamp(-5.0, 5.0);
    frame.set_position(0, pos);
}
```

The engine advances the simulation in fixed steps. During a step it calls the game with access to input and a block of memory holding entity data. The Rust adapter lets the game read three coordinates from slot zero and write them back. The game decides how far to move. The engine still owns the world and draws the sphere.

Change `SPEED` and the only new machine code in this example is in the game executable. We [timed that change and checked the result](/blog/rust-gameplay-build-time/).

## What the two languages agree on

A function that takes a Rust reference to a world full of components is convenient inside the engine. A C# caller needs a different contract. How are arguments passed? Where are the coordinates in memory? Who owns the data, and how long can a caller keep it?

The native interface uses the C calling convention. The [shared layout](https://github.com/SpaceCorps/Space3d/blob/1c0b9f44740b0e75c998188dcc047ecb784adaac/src/crates/space3d-dotnet-wire/src/lib.rs) describes the data both sides read. The [Rust adapter](https://github.com/SpaceCorps/Space3d/blob/8ff8293ae57d6592ca5102e26815ff82a784ef06/src/rust-player/player.rs) compares its layout hash to the value returned by `s3d_hash()` before it registers callbacks. A mismatch stops the game before it can read the wrong bytes as a position. In Rust, the borrowed frame also limits access to the duration of the callback.

This example covers a small set of operations. A game with custom rendering plugins or direct access to engine components needs more. Before switching a project over, check that its required operations are available through the SDK. Keep the Cargo source build for engine development and for features that still depend on the full Rust API.

## Is it really the same engine?

The Rust and .NET ZIP files contain different tools. Comparing the two ZIP hashes will tell you very little about the engine they contain.

First, check each archive against its own published SHA-256 checksum. On Windows, check the extracted DLL’s signature and publisher. Then compare the native files from two installations of the same version and architecture. In PowerShell, substitute the actual paths to the two native libraries.

```powershell
$rust = './rust-game/space3d.dll'
$csharp = './csharp-game/runtime/space3d.dll'
Get-AuthenticodeSignature -FilePath $rust, $csharp |
    Select-Object Path, Status, @{Name='Publisher'; Expression={$_.SignerCertificate.Subject}}
Get-FileHash -Algorithm SHA256 -Path $rust, $csharp
```

Look for a valid signature from SpaceCorps Technology AB and identical file hashes. If the games behave differently, check the paths of the modules each process actually loaded. A stale copy beside an executable can explain why replacing a file in the SDK directory had no effect.

The distinction matters when you upgrade. Keep the engine and its bindings together, run a known simulation, and check its outcome before changing the gameplay code. That gives you a baseline for the next edit.
