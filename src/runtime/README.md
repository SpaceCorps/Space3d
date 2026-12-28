# Space3D 0.4 desktop runtime

The engine is compiled once with optimizations. Both the .NET player and native Rust extensions load the same engine. Keep the files in `bin` together. The standard library paired with the compiler is part of the runtime.

## Build the Rust starter

Set `SPACE3D_SDK` to the verified extracted SDK directory. With the 0.4 CLI, run `space3d new pilot --runtime`. Alternatively copy `starter` to a new directory. Inside the project run `python build.py --test` with Python 3.11 or later. This checks 61 engine ticks and the final position. Use `--run` for a window or `--release` to optimize gameplay. The engine is already optimized in both modes. Edit `game.rs` to change the simulation and `scene.ron` to change the level.

## Native Rust extensions

Use the Rust compiler identified by `rustc` in `manifest.json`. These extensions exchange typed ECS components and GPU objects with the engine. Their metadata depends on the exact compiler, crate versions and features. Rebuild extensions after updating the SDK. No Rust type is part of the stable C interface.

Run this example in PowerShell from the extracted directory.

```powershell
rustc --edition=2024 '-Clinker=rust-lld.exe' --extern space3d=bin/space3d.dll -L dependency=deps -L native=native probe.rs -o bin/probe.exe
if ($LASTEXITCODE) { throw 'Build failed' }
./bin/probe.exe
```

On Linux use the following commands. For macOS replace `.so` with `.dylib` and use `DYLD_LIBRARY_PATH`.

```sh
rustc --edition=2024 --extern space3d=bin/libspace3d.so -L dependency=deps -L native=native probe.rs -o bin/probe
LD_LIBRARY_PATH="$PWD/bin" ./bin/probe
```

The example advances an engine simulation and reports the ABI and wire layout. Use the same binary for debug and optimized game builds. The `deps` folder provides compiler metadata and procedural macros. Keep it on the development machine. Ship just the runtime libraries and your game, assets and required license notices to players. The import library and symbols are development files.

## Portable bindings

The native library also exports the shared player C interface. Check `s3d_abi_version()` for the expected major (the high 16 bits) and `s3d_hash()` for the exact shared-memory layout before accessing the region. Run each player on the thread that created it. Load extensions and the player from a trusted absolute path.

Verify the published archive checksum before extracting. On Windows check the timestamped SpaceCorps Technology AB signature on the engine. The file hashes in `manifest.json` support integrity checks after installation. Keep a trusted copy of that manifest or its hash separately.
