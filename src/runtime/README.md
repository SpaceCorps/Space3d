# Space3D 0.5.1 desktop runtime

The engine is compiled once with optimizations. Both the .NET player and native Rust extensions load the same engine. Keep the files in `bin` together. The standard library paired with the compiler is part of the runtime.

## Build the Rust starter

Set `SPACE3D_SDK` to the verified extracted SDK directory. With the 0.5.1 CLI, run `space3d new pilot --runtime`. Alternatively copy `starter` to a new directory. Inside the project run `python build.py --test` with Python 3.11 or later. This checks 61 engine ticks and the final position. Use `--run` for a window or `--release` to optimize gameplay. The engine is already optimized in both modes. Edit `game.rs` to change the simulation and `scene.ron` to change the level.

## Native Rust extensions

Use the Rust compiler identified by `rustc` in `manifest.json`. These extensions exchange typed ECS components and GPU objects with the engine. Their metadata depends on the exact compiler, crate versions and features. Rebuild extensions after updating the SDK. No Rust type is part of the stable C interface.

Run this example in PowerShell from the extracted directory. Keep generated files outside the verified SDK.

```powershell
rustc --edition=2024 '-Clinker=rust-lld.exe' --extern space3d=bin/space3d.dll -L dependency=deps -L native=native probe.rs -o "$env:TEMP/space3d-probe.exe"
if ($LASTEXITCODE) { throw 'Build failed' }
$env:PATH = "$PWD/bin;$env:PATH"
& "$env:TEMP/space3d-probe.exe"
```

On Linux use the following commands. For macOS replace `.so` with `.dylib` and use `DYLD_LIBRARY_PATH`.

```sh
rustc --edition=2024 --extern space3d=bin/libspace3d.so -L dependency=deps -L native=native probe.rs -o ../space3d-probe
LD_LIBRARY_PATH="$PWD/bin" ../space3d-probe
```

The example advances an engine simulation and reports the ABI and wire layout. Use the same binary for debug and optimized game builds. The `deps` folder provides compiler metadata and procedural macros. Keep it on the development machine. Ship just the runtime libraries and your game, assets and required license notices to players. The import library and symbols are development files.

## Portable bindings

The native library also exports the shared player C interface. Check `s3d_abi_version()` for the expected major (the high 16 bits) and `s3d_hash()` for the exact shared-memory layout before accessing the region. Run each player on the thread that created it. Load extensions and the player from a trusted absolute path.

Verify the published archive checksum before extracting. On Windows check the timestamped SpaceCorps Technology AB signature on the engine. The file hashes in `manifest.json` support integrity checks after installation. Keep a trusted copy of that manifest or its hash separately.

## Optional DLSS Super Resolution

On Windows and Linux x64, see [the provider guide](dlss/README.md). Install NVIDIA's SDK separately and run `python dlss/enable.py --game-dir ../my-game/out --test`. The command builds a game-local extension and exercises a moving scene. The engine is unchanged. The public SDK includes no NVIDIA DLSS binaries or headers. Without the extension a game requesting DLSS uses conventional rendering.

## Measure gameplay builds

With Python 3.11+ and psutil installed, run the following from the SDK directory.

```sh
python benchmark.py --sdk . --workers 1 --edits 5 --csv ../single.csv
python benchmark.py --sdk . --workers 4 --edits 5 --csv ../concurrent.csv
```

Each worker builds a new starter and changes its movement speed five times. Each round starts together. Row zero includes copying the runtime to a new game output. The other rows include SDK file checks, compilation and linking. Game execution and the movement assertion happen outside the timer. The sampled process-tree peak sums resident memory across the build script, compiler and child processes. Sampling can miss short spikes and double count shared pages. Results describe the small starter, not a cold engine or full production game build.
