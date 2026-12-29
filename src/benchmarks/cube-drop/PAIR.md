# Space3D 0.3.0 in C# and Rust

This follow-up to the [original Unity references](README.md) runs only Space3D. The original measurements live in `samples.zip`. Here `paired-samples.zip` contains a separate session on a Windows x64 workstation with a Ryzen 9 7950X3D, a GeForce RTX 4090, Vulkan, Rust 1.98.1 and .NET SDK 11.0.101. Other work was running. Inspect host load and individual repeats before interpreting small differences.

## Check the archived measurements

In this directory with Python 3.11+ and psutil, run the following. The script extracts to a temporary directory, validates the position, orientation and image checks, recomputes the timing summaries, then removes that directory.

```powershell
python -m pip install psutil==7.2.2
python audit_pairs.py paired-samples.zip
```

Each of the three run directories has a `runs.csv`. The archive contains raw tick timings, the final dynamic-body poses, GPU samples, one independent frame capture per size and player, wave frames and the maximum wave errors. The archive stores identical PNG and pose files once under their SHA-256 digests, linked by each run’s image or poses column. The launcher recorded host load, sampled process peak memory and folder sizes at run time.

## Run both experiments

Use a fresh scratch directory with a short path. Copy the files in this benchmark directory there, omitting ZIPs. Start in that directory in PowerShell 7 with the tools above, Git, GitHub CLI, MSVC build tools, rustup and a GPU that supports timestamp queries. The starter needs the .NET 11 runtime and SDK. Use the x64 MSVC Rust target. The preparation scripts modify only the disposable source export. The first Cargo command generates both players. The second builds the custom wave probe. Keep the two-player measurements sequential.

```powershell
gh release download v0.3.0 --repo SpaceCorps/Space3d --pattern 'space3d-dotnet-starter-win-x64-signed.zip*'
git clone --branch v0.3.0 --single-branch --depth 1 https://github.com/SpaceCorps/Space3d.git tagged
git -C tagged archive --format=tar -o ../source.tar HEAD
New-Item -ItemType Directory engine
tar -xf source.tar -C engine
python instrument.py engine
python prepare_pair.py engine
python run.py build
Copy-Item PairTicks.cs drop-game/tests/Program.cs
dotnet build drop-game/tests/Tests.csproj -c Release --disable-build-servers
dotnet build WavePair.csproj -c Release -o wave-bin --disable-build-servers
Push-Location engine
$target = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).target_directory
cargo build --locked --release -p space3d-dotnet-native -p space3d-dotnet-window --lib --example paired_drop
Copy-Item "$target/release/space3d_dotnet_native.dll" ../paired.dll
Copy-Item "$target/release/examples/paired_drop.exe" ../paired_drop.exe
Pop-Location
python prepare_wave.py engine
Push-Location engine
cargo build --locked --release -p space3d-dotnet-native -p space3d-dotnet-window --lib --example paired_wave
Copy-Item "$target/release/examples/paired_wave.dll" ../wave-bin/paired_wave.dll
Pop-Location
python pair.py smoke smoke
python pair.py paired-captures capture
python pair_wave.py paired-waves
python pair.py paired-piles
python audit_pairs.py
```

The measured child processes use Windows Above Normal priority. Before each timed pair the launcher looks for a two-second host CPU sample at or below 65%, waiting at most 60 seconds. It keeps all measured pairs regardless of load. Each pair uses a new process per language. C# runs first in rounds 1 and 3, Rust first in 2 and 4. We record overall CPU usage over each process lifetime. No attempt is made to subtract background work.

In this session the Rust render for 500 cubes in round 3 exited before writing measurements. We set aside that incomplete pair, retained all completed pairs and reran both players for that case. To resume an interrupted measurement, move only incomplete directories without a matching pair in `paired-piles/runs.csv` outside the result tree, then run `python pair.py paired-piles resume`. The counters and timing windows are unchanged.

## Falling boxes

`run.py` generates the same two RON files for both players at each size. The floor is 1,000 × 2 × 1,000 m, the unit cubes are spaced 1.05 m apart, the initial clearance is 4 m, friction is 0.6, restitution is zero and gravity is 10 m/s². Grids are 10 × 10 × 5, 10 × 10 × 10, 20 × 20 × 5, 25 × 20 × 10 and 25 × 20 × 20. Both use the same Rust scene loader and Rapier. `Drop.cs` uses the shipped C# API with the local timing library. `paired_drop.rs` calls the scene loader directly and runs the engine without the managed runtime, shell or C# bridge. Neither runs a per-cube gameplay script.

* The test executables advance 300 ticks at 60 Hz with rendering off. Each call to `TestGame.Step(1)` or `app.step_ticks(1)` gets its own wall-clock measurement. Exclude tick 1 (scene startup) and tick 300 (pose and timing export). Across ticks 2–299 take the arithmetic mean and nearest-rank p95 for the complete call. Measure the Rust physics system inside that call over the same ticks. The reported values are medians of the four run statistics. The C# game's Pack, Rules, Commands and Rows counters are separate intervals inside the tick. Sum the four means within each run before taking the median. This sum excludes other engine stages and the surrounding test harness.
* For every player and size compare the final sorted list of dynamic-body positions and quaternion components, seven little-endian 32-bit floats per cube. The comparison ignores entity identity. Check body and awake counts. A separate untimed run compares PNG bytes at frame 90. Neither check proves that every intermediate frame or trajectory matches.
* The rendered players draw offscreen at 1920 × 1080 with the same view, lights and shadows. Take the median sum of timed GPU passes from unique samples for frames 31–300, then the median across repeats. Some GPU timestamps are unavailable during asynchronous readback. This metric omits presentation and CPU submission. Poll the Windows process peak working set every 25 ms and take the median peak across runs. For disk size count the self-contained C# player directory with its runtime, game and profiling library, versus the Rust release executable plus the same two scene files. Neither figure includes the test harness, external developer tools or archives.

## Wave

This experiment uses a custom batch interface. It does not expose 20,000 individual C# objects through Space3D 0.3.0. Both runs use the same .NET launcher and the same native library. `prepare_wave.py` reuses the setup code of `wave.rs`. Both versions compute the height and green channel for 20,000 points, once per frame. Rust writes two preallocated arrays directly. C# writes the same arrays in one synchronous unmanaged callback. The Rust renderer consumes the output, packs the instances and draws the scene in both cases.

Before timing, compare both routines over all 3,600 phases of the animation, rejecting any absolute difference of 0.00001 or more. Warm up 3,600 frames, then record 10,800 frames per run. Use the median of four run medians and the median of four nearest-rank p95s. `update_ms` measures only the calculation, including the callback boundary for C#. `interval_ms` measures time between successive end-of-frame callbacks including renderer backpressure. `pass_sum_ms` uses unique available GPU samples after the warmup. Final instance, draw and triangle counts are checked. The original native-only time-based wave experiment has a different loop and measurement window.
