# DLSS Super Resolution

Space3d exposes a Vulkan HDR resolve for one primary camera on x86-64 Windows
and Linux. Enable `dlss` on `space3d` or `space3d-render`. The default build
has no NVIDIA SDK dependency. Hardware ray queries are a separate feature
(see [ray tracing](ray-tracing.md)).

## Window and headless integration

Insert `space3d::render::DlssRequest(project_uuid_as_u128)` before installing the
renderer plugins. Insert `space3d::render::DlssView(camera_entity)` for the one
full-screen primary post camera. Removing that resource suspends reconstruction.
The next active frame starts new history. No SDK or unsupported hardware uses
the regular renderer. The feature selects a Vulkan device at initialization.

Quality mode chooses the scene dimensions. The primary view uses single-sample
RGBA16F, projection jitter and RG16F velocity. Depth reprojection supplies camera
motion. Rigid moving ECS meshes with matching depth add object motion. Transparent
particles, custom vertex deformation and custom instance buffers have no separate
object velocity and may trail. Bloom and exposure read the original scene. The
composite samples the resolved HDR image before tone mapping and UI. Window
resize rebuilds the context. `Renderer::dlss_input()` reports an actual resolve
in the most recent frame on supported feature builds.

Run the example below with `-- --integrated` to exercise movement, suspension,
resumption and a resize. The low-level API below is for custom compositors.

## Build and smoke test

Follow [dlss_wgpu 7](https://crates.io/crates/dlss_wgpu/7.0.0) and review
[NVIDIA's license](https://github.com/NVIDIA/DLSS/blob/v310.9.16/LICENSE.txt).
Set `DLSS_SDK` to an absolute path to the v310.9.16 SDK and `VULKAN_SDK`
to the Vulkan SDK. Bindgen needs libclang. Keep vendor libraries outside the
repository. Review the SDK distribution requirements before shipping a game.

```sh
cargo run --locked --profile iterate -p space3d-render --features dlss --example dlss
```

The example renders a stationary cube, submits two zero-motion frames,
reads back the 1280×720 RGBA16F output, checks for finite values and spatial
contrast, and rejects duplicate submissions. It requires a DLSS adapter.
It does not measure motion quality.

## Integration

1. At startup call `space3d::render::dlss::Dlss::new` with the application's
   persistent project UUID, desired output size, and quality. On failure
   log the reason and initialize the conventional renderer. The SDK needs
   Vulkan extensions enabled before device creation.
2. Use the returned renderer and keep a single HDR post camera at
   `input_size()`, render scale 1, MSAA 1. Apply `jitter(frame)` in input
   pixels to the projection. Write current-to-previous motion in input pixels
   without jitter to `motion()` (RG16F). The caller owns camera and object motion.
3. After rendering, call `resolve` with the jitter used and a camera-cut flag.
   The first frame and gaps reset history. The HDR result is reused on the
   next resolve. Sample it in a custom compositor before tone mapping and UI.
   The built-in window compositor still displays its normal output.

This path does not generate frames or perform Ray Reconstruction.
