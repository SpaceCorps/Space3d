# Enable DLSS Super Resolution in a native Rust game

The public Windows x64 and Linux x64 SDKs contain the integration source. Developers supply the NVIDIA libraries separately. A Vulkan-capable RTX GPU and driver are needed for the hardware test.

1. Review [NVIDIA's license](https://github.com/NVIDIA/DLSS/blob/v310.9.16/LICENSE.txt) and obtain the [DLSS SDK](https://github.com/NVIDIA/DLSS/releases/tag/v310.9.16) directly from NVIDIA. Use its release binaries. Install the [Vulkan SDK](https://vulkan.lunarg.com/sdk/home), a C++ compiler, LLVM with libclang, Python 3.11+ and the SDK's Rust toolchain.
2. Set `DLSS_SDK` and `VULKAN_SDK` to the respective SDK roots. Set `LIBCLANG_PATH` to the directory containing libclang if necessary. On Windows use the x64 Visual Studio developer shell.
3. In the verified Space3D SDK run the following command, substituting the folder that contains your game executable.

```sh
python dlss/enable.py --game-dir ../my-game/out --test
```

This compiles the small provider against the existing engine, checks five rendered frames on compatible hardware and copies only the provider and NVIDIA's Super Resolution release library into the game directory. Omit `--test` on a build server. No engine rebuild is needed. Keep that folder trusted. Rebuild the provider when updating the engine and remove the previous two files before replacing them.

## Request it in the game

Use a persistent project UUID for your game. Before initializing the renderer, insert `space3d::render::DlssRequest(project_uuid_as_u128)` as an app resource. Add `space3d::render::DlssView(camera_entity)` for the primary HDR post-processing camera. Remove the view to suspend upscaling. See [the executable example](probe.rs) for camera cuts, movement, resizing and verification.

`space3d::DLSS_COMPILED` reports integration support. `renderer.dlss_input()` reports the input resolution of an actual resolved frame. Without a compatible provider, the engine uses the standard renderer. The automatic integration uses Quality mode. This feature does not implement Frame Generation.

## Before releasing a game

Check NVIDIA's current distribution terms for the SDK you use, including applicable notification, notices and credit requirements. The Space3D license applies to Space3D code only. Keep NVIDIA files out of source control and public SDK archives. The development command makes no distribution submissions.
