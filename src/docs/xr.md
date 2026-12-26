# XR (`space3d-xr`)

Stereo rendering into a headset, head and controller tracking, and session state, through one API
with three backends: **OpenXR** on desktop, **WebXR** in the browser, and a **simulator** that
replays scripted poses headless (tests, CI, development without a headset).

The crate is opt-in. Nothing in the default engine build depends on it. The facade has an `xr`
feature (simulator only), plus `openxr` and `webxr` for the real backends. None of them is a
default feature.

```toml
space3d = { workspace = true, features = ["openxr"] }   # desktop headsets
space3d = { workspace = true, features = ["webxr"] }    # browsers
```

## Quick start

```rust
use space3d::prelude::*;
use space3d::xr::prelude::*;

let mut app = App::new();
app.add_plugin(RenderPlugin::default());        // OpenXR creates the renderer itself
app.add_plugin(space3d::platform::InputPlugin);
app.add_plugin(XrPlugin::default());            // Auto: OpenXR on desktop, WebXR on the web
if let Some(why) = &app.resources.expect::<XrState>().unavailable {
    eprintln!("no XR: {why}");                  // e.g. "no active OpenXR runtime"
}
// Something to hold: follows the right controller's grip pose.
// app.world.spawn((Transform::default(), Mesh3d(m), Material::default(), XrController(Hand::Right)));
space3d::xr::run_xr(&mut app);                  // paced by the runtime's frame wait
```

`src/examples/xr_hello` is a complete app: a room, both controllers drawn as boxes, and a red cube
you grab with squeeze or trigger. It falls when you let go.

```sh
cargo run -p xr_hello --release            # headset when a runtime is present, else simulator
cargo run -p xr_hello --release -- --sim   # simulator: writes eye PNGs to target/xr_hello/
```

## What the plugin does

`XrPlugin` (add it after `RenderPlugin`):

* spawns two **eye cameras** (`XrEye(0)`, `XrEye(1)`). Each renders through the normal
  renderer (materials, lights, shadows, post, render nodes) into its own render target
  (`XrEyeTargets`), with the eye's pose and its own **asymmetric** frustum
  (`Projection::Asymmetric`, the four half-angles of OpenXR's `XrFovf`).
* `Stage::PreUpdate` (order -100): the backend waits for and begins the frame, then reports
  the predicted head, eye and controller poses. The plugin writes them into `XrState` and feeds
  the controllers into `Input` as a virtual gamepad before `ActionState` updates.
* `Stage::PostUpdate` (order -100, after gameplay, before transform propagation): moves the eye
  cameras and every `XrHead` / `XrController` entity. It applies the `XrOrigin` entity's
  transform, which places tracking space in the world (move it to move the player).
* `Stage::Last` (order 100, after the frame was rendered): hands both eye textures to the
  backend, which copies them into the runtime's images and ends the frame.

### Resources, components, events

| item | what |
|---|---|
| `XrState` | backend, runtime name, `SessionState`, head / eye views / controllers (tracking space), `origin`, `eye_size`, `should_render`, `frames`; helpers `head_world()`, `grip_world(hand)`, `aim_world(hand)`, `is_focused()` |
| `XrOrigin` | tracking space → world (one entity; identity without one) |
| `XrHead`, `XrController(Hand)` | the entity's `Transform` follows the head / the grip pose (a controller entity keeps its scale and is `Visibility::Hidden` while untracked) |
| `XrEye(i)`, `XrEyeTargets` | the eye cameras and their render targets |
| `XrEvent` | `StateChanged(SessionState)`, `SessionEnded` (then `AppExit`, unless `exit_on_session_end` is off) |
| `XrSimScript` | the simulator's script: `FnMut(frame) -> SimFrame` |
| `probe_openxr()` | is there a loader, a runtime and a headset? (no session is created) |
| `capture_eyes(&app)` | blocking readback of both eyes (tests, tools; native) |

### Controllers as a gamepad

Both hands share one virtual pad, `XR_GAMEPAD_ID` (`Input::gamepad(XR_GAMEPAD_ID)`), so
`ActionMap` bindings work as for any gamepad:

| controller | gamepad |
|---|---|
| left / right trigger (0..1) | `GamepadAxis::LeftTrigger` / `RightTrigger`; buttons `LeftTrigger` / `RightTrigger` at half travel |
| left / right squeeze | `LeftShoulder` / `RightShoulder` (at half travel) |
| A, B (right) | `South`, `East` |
| X, Y (left) | `West`, `North` |
| thumbsticks | `LeftStickX/Y`, `RightStickX/Y` (+Y forward); clicks `LeftThumb`, `RightThumb` |
| menu | `Start` |

While the session is not `Focused` (a system menu is open), everything reads as released.
Poses and analog values are in `XrState::controllers` too.

### Session states

`Idle → Ready → Synchronized → Visible ⇄ Focused → Stopping → Idle`, or `LossPending` / `Exiting`
when the runtime goes away or the user quits. The eye cameras are active only while
`should_render`. On `Exiting` / `LossPending` the plugin sends `XrEvent::SessionEnded` and
`AppExit`. A runtime that is missing at startup is not an error: `XrState::unavailable` holds the
reason, no eye cameras are spawned, and the app runs flat.

## OpenXR (desktop, feature `openxr`)

Windows and Linux (and Android builds that ship a loader). On macOS and iOS the backend is compiled
out: wgpu has no Vulkan hal there, so `XrMode::OpenXr` reports `XrError::Unsupported`.

* **Loader:** the Khronos `openxr_loader.dll` / `libopenxr_loader.so.1` is loaded at run time
  (`openxr` crate, `loaded` feature). Nothing is linked or built from C++. SteamVR and the Meta
  runtime install it, or set `SPACE3D_OPENXR_LOADER` to its path. Without it, or without an
  active runtime or a headset, `XrPlugin` reports `XrError::Unsupported` with the reason.
  `XR_RUNTIME_JSON` selects a runtime without registering it, which is the loader's standard
  override (useful for Monado).
* **Graphics interop (Vulkan, `XR_KHR_vulkan_enable2`):** the runtime creates the Vulkan
  instance and device (`xrCreateVulkanInstanceKHR` / `xrCreateVulkanDeviceKHR`) with the
  extensions wgpu asks for (`wgpu::hal::vulkan::Instance::desired_extensions`,
  `Adapter::required_device_extensions`). wgpu wraps them (`Instance::from_hal`,
  `create_adapter_from_hal`, `create_device_from_hal`). The engine's `Renderer` is built on that
  device with `Renderer::from_device`. wgpu never destroys the instance and device (no-op drop
  callbacks), because the session must outlive them and resources drop in no defined order.
* **Swapchains:** one per eye, `R8G8B8A8_SRGB` (or `B8G8R8A8_SRGB`, or the UNORM variants),
  `COLOR_ATTACHMENT | SAMPLED`, at the runtime's recommended size. Their images are wrapped as
  wgpu textures (`texture_from_raw` + `create_texture_from_hal`). After the frame, each eye's
  render target is **drawn** (not copied) into the acquired image (`EyeBlitter`), so the image
  ends in `COLOR_ATTACHMENT_OPTIMAL` as the spec requires, whatever the format pair. The draw is
  submitted on the session's queue before `xrReleaseSwapchainImage`. The frame ends with one
  projection layer in the `STAGE` space (`LOCAL` when there is no stage).
* **Actions:** one action set with grip and aim poses, trigger, squeeze, thumbstick (+ click),
  primary, secondary and menu for both hands. Suggested bindings cover
  `khr/simple_controller`, `oculus/touch_controller` and `valve/index_controller`. A profile the
  runtime rejects is logged and skipped.
* **Pacing:** `xrWaitFrame` blocks until the runtime wants the next frame. In XR that wait is
  the frame clock, so `run_xr` runs `App::update` with real frame times and adds no pacing of
  its own. While the session is idle the backend sleeps 10 ms per frame instead of spinning.

Not done yet:

* **DX12:** the OpenXR path is Vulkan only. Every desktop runtime (SteamVR, Meta, WMR, Monado)
  offers Vulkan.
* A desktop mirror window.
* Single-pass multiview: each eye is a full camera pass.
* Haptics, hand tracking, controller render models, foveation, passthrough.
* Late latching: poses are predicted at `PreUpdate`, a frame's CPU time before rendering.

## WebXR (web, feature `webxr`)

What ships: poses plus a mono fallback.

* `webxr_supported().await` → `navigator.xr.isSessionSupported('immersive-vr')`.
* `request_webxr_session()`: call it from a click or key handler, because browsers grant
  immersive sessions only on a user gesture. It starts an `immersive-vr` session with a
  `local-floor` space. The session's own animation loop (a small inline JS module) records the
  viewer, both eyes (pose and the four FOV angles, recovered from each projection matrix) and
  the controllers (`xr-standard` gamepads: trigger, squeeze, thumbstick, A/X, B/Y). The engine
  reads that buffer every `PreUpdate`: `XrState`, `XrController` entities and the gamepad work
  as on desktop.
* Mono fallback (`XrState::mono`): the left-eye camera renders into the page's canvas (the
  primary target), and the JS loop draws that canvas into both eyes of the session's
  `XRWebGLLayer`. The headset shows a head-tracked image with the eye's FOV, but in mono and one
  engine frame behind the headset.

What blocks stereo straight into the XR layer:

1. **WebGPU has no XR layer in stable browsers.** wgpu picks WebGPU wherever the browser has it.
   WebXR's WebGPU binding (`XRGPUBinding`, "WebXR/WebGPU interop") ships only behind flags.
   `XRWebGLLayer` needs a WebGL context.
2. **On WebGL2, wgpu has no public way to draw into an external framebuffer.** wgpu creates its
   own WebGL2 context from the canvas. wgpu-hal's GLES backend has
   `TextureInner::ExternalFramebuffer` (for exactly this), but only through hal, only with a
   single color attachment and no depth. Making the context `xrCompatible` and wrapping the
   layer's `WebGLFramebuffer` each frame would need a hal-level path in the renderer.
3. **The frame loop.** WebXR frames must be drawn inside `XRSession.requestAnimationFrame`. The
   engine's web loop runs on winit's `window.requestAnimationFrame`, which headset browsers
   throttle or pause during immersive sessions. Stereo needs the web runner to drive
   `App::update` from the XR callback while a session is active.

With (2) and (3) solved, the stereo path would reuse `EyeBlitter`: both eyes drawn into the
layer's framebuffer side by side through viewports. Until then, the mono fallback is what the
headset shows.

## Simulator and tests

`XrPlugin::simulated()` reports `SimFrame::default()` (standing at the origin, eyes at 1.6 m,
64 mm IPD, a headset-like off-axis FOV, both controllers held at waist height), or what an
`XrSimScript` returns per frame: poses, analog values, buttons and the session state. Script
`Visible` to simulate a system menu, `Exiting` to end the session. It is deterministic: it is
driven by the frame index, never the clock. It renders both eyes with whatever renderer the app
has, usually `RenderPlugin::headless`.

`src/crates/space3d-xr/tests/sim.rs` covers: eye cameras follow the head with the right IPD and
mirrored asymmetric frusta, `XrOrigin` moves eyes and controllers, controller buttons reach
`ActionState` and are released without focus, the session end sends the events and `AppExit`,
OpenXR without a runtime leaves the app running flat with an `Unsupported` reason, and both eyes
render headless and match golden screenshots (`tests/__screenshots__/xr_left_eye*.png`,
`xr_right_eye*.png`), with parallax between them.

## Verification status

| part | how it was checked | result |
|---|---|---|
| simulator, both eyes headless | `cargo test -p space3d-xr --features openxr` (6 tests, goldens `tests/__screenshots__/xr_{left,right}_eye.png`) | passes |
| grab interaction | `cargo run -p xr_hello -- --sim` writes reach/lift/held/dropped stereo PNGs to `target/xr_hello` | cube is grabbed, lifted and dropped on the table |
| OpenXR on a real runtime | Monado (simulated HMD, `XRT_COMPOSITOR_NULL=1`) through `src/scripts/xr-monado-run.ps1` | Vulkan instance + device created by the runtime, session Idle → Ready → Focused, ~300 frames submitted, STAGE space, `openxr_left.png` shows the room; no errors with `XR_APILAYER_LUNARG_core_validation` |
| WebXR | `xr_web` (wasm, WebGPU) in Chromium with Meta's IWER Quest 3 emulator (`installRuntime({ forceInstall: true })`) | session Idle → Focused on click; head and both controllers tracked and follow the emulator live (head moved to (0.5, 1.4, -0.2), right grip followed). What the emulator displays from the mirrored layer was not inspected |

Not verified: a physical headset, what a real compositor displays (the null compositor discards
frames), controller tracking on hardware, DX12 (not implemented), WebXR on a real device.

### Testing against Monado

Build Monado and the OpenXR loader (the paths in `src/scripts/xr-monado-run.ps1` are the defaults on the
machine that added this crate; override them with `-Monado` and `-Loader`), then:

```powershell
cargo build -p xr_hello --release
pwsh src/scripts/xr-monado-run.ps1 -Exe target/release/xr_hello.exe
```
