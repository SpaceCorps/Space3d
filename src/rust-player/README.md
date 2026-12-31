# Rust games with the precompiled Windows player

This small Windows x64 starter uses the native Rust engine published with Space3D v0.3.0. The archive is named after the .NET Test SDK. Only the signed native DLL is extracted. The game runs without .NET.

Use PowerShell 7, rustup with the `1.101.0-x86_64-pc-windows-msvc` toolchain and the MSVC build tools. Copy this directory into your project or work here. From this directory run

```powershell
./build.ps1 -Test
./out/game.exe
```

Move the sphere with the arrow keys. Close the game, change `SPEED` in [game.rs](game.rs), then run the same commands again. The test injects a right arrow and checks the position read back from the engine after one second.

The first build fetches a pinned archive and the corresponding [wire layout](https://github.com/SpaceCorps/Space3d/blob/1c0b9f44740b0e75c998188dcc047ecb784adaac/src/crates/space3d-dotnet-wire/src/lib.rs). It checks SHA-256 against the pinned values and builds [player.rs](player.rs) into a small Rust library. Each edit compiles the gameplay crate, including `scene.ron`, and links the executable with Rust's bundled LLD. Subsequent builds work offline. Changing the adapter rebuilds the library. To refresh everything, remove the generated `out` folder. The original signed engine and the locally linked game are separate files. The game executable is unsigned.

## Scope

This is a small example of the versioned interface a game can use, pinned to one engine release. The player runs fixed ticks, supplies arrow-key input, loads a single scene and exposes entity positions by slot. Slots start at zero in scene order. Keep the entity count passed to `player::run` in sync with the scene. The player checks the engine's layout hash before touching shared memory.

Use the normal Cargo workspace when developing the engine itself or when your game needs its Rust plugins, ECS types, networking, other platforms or dependencies outside this adapter. This example does not replace the full `space3d` crate, migrate existing projects or reload a running executable.

## Measure actual edits

```powershell
./benchmark.ps1
./benchmark.ps1 -Workers 4
```

Each worker changes the speed in its own copy ten times. Workers synchronize before each build. The timer wraps the build script from an open PowerShell session, including integrity checks, compilation and linking. Downloads, setup, source writes and runtime checks are outside the timer. Every edit runs headlessly, checks the changed simulation result and verifies the timestamps of the cached library and engine. Results are saved under `out/timings-1.csv` and `out/timings-4.csv`.
