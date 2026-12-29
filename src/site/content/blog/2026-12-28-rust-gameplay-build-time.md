---
title: How long does a Rust gameplay edit take in Space3d 0.4.0?
description: The Windows x64 Rust starter rebuilt and linked in a median 600.7 ms. See every measurement, run four builds together and check the new movement speed.
date: 2026-12-28
slug: rust-gameplay-build-time
tags: [rust, performance, runtime, dotnet]
---

After a change to the player’s speed, the Rust starter took a median **600.7 ms** to rebuild and link on Windows x64. We timed five edits with the [signed Space3d 0.4.0 runtime](https://github.com/SpaceCorps/Space3d/releases/tag/v0.4.0) already installed.

With four copies of the game building at once, the median rose to **695.2 ms per build**. Nineteen of those twenty builds finished in under a second. The slowest took 1,053.7 ms.

## Where the time went

| Rust starter | Timed edits | Median build | Median compile + link | Slowest build |
| --- | ---: | ---: | ---: | ---: |
| [One worker](/benchmarks/0.4.0/rust-1.csv) | 5 | 600.7 ms | 270.1 ms | 687.5 ms |
| [Four workers](/benchmarks/0.4.0/rust-4.csv) | 20 | 695.2 ms | 327.6 ms | 1,053.7 ms |

The links in the table open the raw CSV files. Each worker built its own copy of the starter. **Round zero** was the first build, which copied the runtime libraries beside the executable. We kept those rows in the files and excluded them from every summary here. Each of the next five rounds started all workers together. The four-worker median covers 20 individual builds across those rounds.

The [benchmark](https://github.com/SpaceCorps/Space3d/blob/v0.4.0/src/runtime/benchmark.py) writes the change and waits for the other workers before it starts the clock. It then measures how long the Python build process takes to start, check the compiler and SDK files, stage any changed libraries, compile the game and link the executable.

The [build script](https://github.com/SpaceCorps/Space3d/blob/v0.4.0/src/runtime/build.py) records a second time around the `rustc` invocation alone. This includes linking with LLD. The script uses the edit profile with game optimization off. The engine is already optimized. For the first single-worker edit, compilation and linking took 277.3 ms of a 600.7 ms build. Timing only the compiler would have missed the other 323.4 ms.

## How we checked for stale code

The starter moves a sphere. We changed `SPEED` from 3.00 to 3.01, then increased it by 0.01 each round until it reached 3.05. After each build, the benchmark ran the new executable without a window and checked its output. The first edit had to print `After one second x=3.0100`.

The test holds the right arrow for 61 ticks. The game reads the sphere’s position **before** moving it, so the 61st read sees 60 completed steps at 60 Hz. A stale executable would still report 3.0000. The position check runs outside the build timer.

## Reproduce the Rust run

Use Windows x64 with PowerShell 7, Python 3.11 or newer, rustup, the Visual Studio C++ build tools and the Windows SDK. Save the [signed Rust SDK ZIP](https://github.com/SpaceCorps/Space3d/releases/download/v0.4.0/space3d-runtime-win-x64-signed.zip) in a new folder. Open PowerShell there. The SDK includes the benchmark, the starter and the precompiled engine.

```powershell
$ErrorActionPreference = 'Stop'
$env:RUSTUP_TOOLCHAIN = '1.98.1-x86_64-pc-windows-msvc'
rustup toolchain install $env:RUSTUP_TOOLCHAIN
python -m pip install psutil

$zip = 'space3d-runtime-win-x64-signed.zip'
$hash = 'b4ab7e596f7c3e6440de02aaa6902d1c83d44eea54665eec8029ad4ef2af9613'
if ((Get-FileHash $zip).Hash -ne $hash) { throw 'Unexpected SDK' }
Expand-Archive $zip sdk

foreach ($n in 1, 4) {
    python sdk/benchmark.py --sdk sdk --workers $n --edits 5 --csv "rust-$n.csv"
    if ($LASTEXITCODE) { throw 'Rust benchmark failed' }
}
```

Open `rust-1.csv` and `rust-4.csv`. Filter out round zero and look at the `build_ms`, `compile_link_ms` and `result` columns together. To try the change by hand, follow [your first gameplay edit](/blog/first-runtime-game/).

## A separate run with the .NET starter

The C# starter has a different game and build process. We changed its speed field three times, using `dotnet build` in Release mode with compiler server reuse disabled. Round zero restored dependencies. The timed edits used `--no-restore`. After each build the script checked that the game assemblies changed and the packaged engine matched the original. It ran the starter tests once after each series, using the first worker’s copy. These checks were outside the timer.

| .NET starter | Timed edits | Median build | Slowest build |
| --- | ---: | ---: | ---: |
| [One worker](/benchmarks/0.4.0/dotnet-1.csv) | 3 | 2,312.7 ms | 2,360.5 ms |
| [Four workers](/benchmarks/0.4.0/dotnet-4.csv) | 12 | 2,329.9 ms | 2,542.8 ms |

For this run, install the .NET 11 SDK and use Python with `psutil` as above. Save the [signed .NET starter ZIP](https://github.com/SpaceCorps/Space3d/releases/download/v0.4.0/space3d-dotnet-starter-win-x64-signed.zip) and the [benchmark script](/benchmarks/0.4.0/benchmark-dotnet.py) in the same folder. Leave the ZIP intact.

```powershell
$zip = 'space3d-dotnet-starter-win-x64-signed.zip'
$hash = 'e893eb467133d15926a8418b5e206c5bb8d699437cf536c6263a5e509ecae630'
if ((Get-FileHash $zip).Hash -ne $hash) { throw 'Unexpected starter' }
foreach ($n in 1, 4) {
    python benchmark-dotnet.py --starter $zip --workers $n --edits 3 --csv "dotnet-$n.csv"
    if ($LASTEXITCODE) { throw '.NET benchmark failed' }
}
```

## What the numbers can tell you

With one worker, the largest sampled working set for the build process and its children was **107.0 MiB** for Rust and **237.7 MiB** for .NET. With four workers, the highest individual readings were 106.7 MiB and 239.2 MiB respectively. The scripts sample roughly every 10 ms. They can miss brief peaks and count shared pages more than once. We have no comparable earlier measurements to establish RAM savings.

The two starters use different games, tools and optimization settings, so their times cannot establish a language speed ratio. The Rust starter invokes the compiler directly and never waits on a Cargo workspace lock. A large project may spend much longer rebuilding dependent crates or linking. To find out where your project spends time, measure a change to one gameplay rule and a change to a widely used type separately, and include the final link in both runs.
