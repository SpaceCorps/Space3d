# Two cube workloads in Space3D 0.3.0

This directory contains original reproductions of two published workloads. The Unity results are external observations. These commands only run Space3D. No Unity software, project files or assets are needed.

## Inputs and attribution

* [wumeiyao's player runner](https://github.com/wumeiyao/unity_box3d_bechmark/blob/b86a064bcf6fae0552785976c9ada22c8a907ef2/Assets/Scripts/Box3D/Runtime/PlayerBenchmarkRunner.cs), [PhysX backend](https://github.com/wumeiyao/unity_box3d_bechmark/blob/b86a064bcf6fae0552785976c9ada22c8a907ef2/Assets/Scripts/Box3D/Benchmarks/PhysXBenchmarkBackend.cs), [per-run CSV](https://github.com/wumeiyao/unity_box3d_bechmark/blob/b86a064bcf6fae0552785976c9ada22c8a907ef2/BenchmarkResults/PlayerBuild/PlayerBatchScaleRaw3x_20260704_151737.csv) and [aggregate CSV](https://github.com/wumeiyao/unity_box3d_bechmark/blob/b86a064bcf6fae0552785976c9ada22c8a907ef2/BenchmarkResults/PlayerBuild/PlayerBatchScaleAggregate3x_20260704_151737.csv). Read only the Unity PhysX rows for the standalone player. Use avgMeanMs and p95MeanMs. No native PhysX or Box3D results are mixed in.
* Framedash’s [rendering experiment](https://framedash.dev/en/blog/unity-draw-calls-vs-gameobject-overhead-en/) and [separate memory study](https://framedash.dev/en/blog/unity-memory-numbers-explained-en/). The wave recreates the public description. The exact shader, spatial distribution, wave coefficients and camera path are our choices.
* [Space3D v0.3.0](https://github.com/SpaceCorps/Space3d/releases/tag/v0.3.0), commit `1c0b9f44740b0e75c998188dcc047ecb784adaac`. The two programs run the same engine revision. The falling bodies use the C# preview. The larger wave uses Rust directly.

## Verify the published samples

We used a Ryzen 9 7950X3D, GeForce RTX 4090, Windows x64, Vulkan, .NET SDK 11.0.101 and Rust 1.98.1. The host was shared and other builds were running. To reduce scheduling delays, both launchers use the Windows Above Normal priority class for measured child processes. `host_cpu_percent` is total CPU use during each simulation process or the wave run, including other programs. Results depend on load. The two Unity tests used different hardware from each other and from our machine.

From this directory with Python 3.11 or later, extract the raw data into a fresh folder and audit it. No build is required. The optional last command uses the GitHub CLI to retrieve the two Unity physics CSVs at the cited revision and check their aggregate against the individual runs.

```powershell
Expand-Archive samples.zip -DestinationPath audit
Copy-Item summarize.py audit
Push-Location audit
python summarize.py
Pop-Location
python references.py
```

## Reproduce on Windows x64

Use PowerShell 7, Git, GitHub CLI, Python 3.11+ with psutil, Rust 1.98.1 via rustup, MSVC build tools and the .NET 11 SDK. A GPU with timestamp queries is required. Run from a clean scratch folder with a short path. Copy the files in this directory there, excluding samples.zip. The scripts create a fresh game and output directories. For a second run use new directories. Close other high-load software if you can.

```powershell
python -m pip install psutil==7.2.2
gh release download v0.3.0 --repo SpaceCorps/Space3d --pattern 'space3d-dotnet-starter-win-x64-signed.zip*'
git clone --branch v0.3.0 --single-branch --depth 1 https://github.com/SpaceCorps/Space3d.git tagged
git -C tagged archive --format=tar -o ../source.tar HEAD
New-Item -ItemType Directory engine
tar -xf source.tar -C engine
python instrument.py engine
New-Item -ItemType Directory engine/src/crates/space3d-dotnet-window/examples
Copy-Item wave.rs engine/src/crates/space3d-dotnet-window/examples/wave.rs
Push-Location engine
$target = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).target_directory
cargo build --locked --release -p space3d-dotnet-native
Copy-Item "$target/release/space3d_dotnet_native.dll" ../profile.dll
cargo build --locked --release -p space3d-dotnet-window --example wave
Copy-Item "$target/release/examples/wave.exe" ../wave.exe
Pop-Location
python run.py build
python run.py smoke profile.dll smoke
python run.py measure profile.dll results
python run.py capture profile.dll capture
python wave.py wave-results
python wave.py wave-capture capture
python summarize.py
```

`instrument.py` edits three files **in the disposable export**. It sets gravity to the reference value, times the engine's physics system and records the existing renderer's GPU timestamps. The native DLL is a local profiling build. The starter checksum is verified before extraction. Adding the probe changes the native binary, so the resulting game folder is for measurement only.

## Reading the data

The C# game spawns horizontal layers before simulation. Each cube is a 1 m box with friction 0.6 and zero restitution. The initial bottom is 4 m above the floor, centres are 1.05 m apart, acceleration is 10 m/s² and the ground is 1,000 × 2 × 1,000 m. Five grids use X × Z × layers of 10 × 10 × 5, 10 × 10 × 10, 20 × 20 × 5, 25 × 20 × 10 and 25 × 20 × 20. Geometry is identical across the two Space3D passes for each count.

* Each repetition launches a fresh .NET test process. `simulation.csv` times the full Rust physics system for 300 consecutive steps at 60 Hz with no warmup. This includes first-step body registration, ECS synchronisation, Rapier, pose writeback and events. It excludes scene parsing, C# callbacks and rendering. The original Unity benchmark times PhysicsScene.Simulate after object creation. Solver defaults, sleeping and wrapper costs differ. The final body count and awake count are repeated as metadata. `validation.txt` records cube count, low and high centre Y, and total bodies. Each run checks that a cube reached the floor and none fell through it.
* A fresh desktop process renders each scene offscreen at 1920 × 1080 with a directional shadow. The unpaced runner advances one fixed step per frame. `gpu.csv` keeps unique timestamped frames numbered 31–300, allowing 15 more frames for asynchronous readback. The renderer can skip GPU samples. `pass_sum_ms` is the sum of timed pass durations, which may overlap. `scene_ms` and `shadow_ms` are subsets. The CPU and GPU samples come from separate runs. Memory is the Windows process peak working-set counter sampled every 25 ms through the rendered process lifetime. Folder size sums file lengths, including the bundled runtime and profiling DLL.
* In `results/runs.csv`, use the arithmetic mean of three run means and the mean of three nearest-rank p95s for physics. Take the median across runs for the GPU medians and peak working sets. `summarize.py` verifies the raw timing data.
* `wave.rs` rewrites a packed instance buffer of 20,000 cubes in a disc, driven by a sine wave, with a moving camera and no shadows. The program runs unpaced at 1080p offscreen. Each frame advances 1/60 s of simulation. After 15 seconds of wall-clock warmup, sample for 120 seconds. Intervals measure adjacent CPU frame callbacks, including backpressure, without presentation. GPU samples count each available timestamp result once. Report medians. The code measures a native Rust instance buffer, as 20,000 individually exposed objects exceed the v0.3.0 C# row limit of 16,384. Windows resident memory is sampled every 100 ms and summarised between seconds 20 and 130 after process launch. Framedash's operating-system memory figures come from its follow-up run. No FPS ratio between machines is meaningful.
