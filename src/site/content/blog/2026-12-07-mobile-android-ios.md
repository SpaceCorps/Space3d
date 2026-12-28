---
title: Rust Game on Android and iOS: space3d::main! Explained
description: How one Space3d build function becomes an Android NativeActivity and an iOS program with space3d::main!, what hello_cube_mobile proves, and what was not tested.
date: 2026-12-07
slug: rust-game-android-ios-space3d-main-macro
tags: [daily, mobile, android, ios, examples]
image: /img/blog/2026-12-07-mobile-android-ios.webp
image_width: 2400
image_height: 1080
alt: An orange cube tilted above a grey-blue ground plane on a dark blue background, rendered at a wide 2400 by 1080 phone-sized landscape frame by the Space3d hello_cube example
---

A Rust game on Android and iOS does not need a second code base. In Space3d one `build(app: &mut App)` function runs on desktop, in the browser and on a phone, and the `space3d::main!` macro writes the entry point each platform expects. The picture above is the `hello_cube` scene rendered headless by the engine at 2400 by 1080, the landscape size of the Pixel 7 emulator profile the docs mention. It is a desktop GPU render at a phone-shaped resolution, not a screenshot from a device, and the post says exactly which parts were run on emulators and which were not.

This post covers what the macro generates, how a project is laid out for phones, what the engine does on Android and iOS, and how to reproduce the pictures without a window.

## What does space3d::main! generate on each platform?

One macro call, four targets. The [macro's own documentation](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d/src/entry.rs) and the [platforms guide](/docs/platforms/) list the same table:

- Windows, macOS and Linux: `pub fn main()` that creates an `App`, calls your `build` and runs the winit event loop.
- Web (`wasm32-unknown-unknown`): a `wasm_bindgen(start)` function; the browser drives the frames, as described in the [wasm post](/blog/rust-game-in-the-browser-wasm-webgpu-webgl2/).
- Android: `#[no_mangle] fn android_main(AndroidApp)`, which hands over to `space3d_platform::android_main_entry` (a NativeActivity, no Java code).
- iOS: `#[no_mangle] pub extern "C" fn start_app()`, called from the Xcode project's `main.m`; it never returns.

Android and iOS load a library, not a binary. So a project from `space3d new` keeps the game in `src/lib.rs`, a desktop and web binary in `src/main.rs`, and a small `mobile/` crate with `crate-type = ["cdylib", "staticlib"]`. Both entry crates contain one line, `space3d::main!(my_game::build);`, and desktop builds never link the mobile library types. The [getting started guide](/docs/getting-started/) shows the full tree.

## What is hello_cube_mobile?

The engine's own proof that the phone entry works. The whole crate is a few lines: it reuses `hello_cube::build`, then loads one image through the asset server and logs whether it arrived.

```rust
fn build(app: &mut App) {
    hello_cube::build(app);
    let handle = app.resources.expect_mut::<AssetServer>().load("proof.png");
    app.insert_resource(Proof(Some(handle)));
    app.add_system(Stage::Update, |ctx| {
        let Some(handle) = ctx.resources.expect::<Proof>().0.clone() else {
            return;
        };
        let state = ctx.resources.expect::<AssetServer>().load_state(&handle);
        match state {
            LoadState::Loaded => tracing::info!("hello_cube_mobile: asset proof.png loaded"),
            LoadState::Failed(e) => tracing::error!("hello_cube_mobile: asset proof.png failed: {e}"),
            _ => return,
        }
        ctx.resources.expect_mut::<Proof>().0 = None;
    });
}

space3d::main!(build);
```

`proof.png` is packed into the APK or copied into the iOS bundle, so a log line saying it loaded is the smallest possible check that the platform's default asset source works on a device. The source is [`src/examples/hello_cube_mobile/src/lib.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/hello_cube_mobile/src/lib.rs); the cube itself is covered in the [hello cube post](/blog/rust-game-engine-hello-world-spinning-cube/).

## How do you build and run it on Android?

With `cargo-apk`, the Android SDK and the NDK. The docs record the first run on a device on 2026-11-12: the Android 16 x86_64 emulator, cargo-apk 0.10.0 and NDK 30.

```text
cargo apk build -p hello_cube_mobile --lib --target x86_64-linux-android
adb install -r target/debug/apk/hello_cube.apk
adb shell am start -n org.spacecorps.space3d.hellocube/android.app.NativeActivity
```

Packaging lives in `[package.metadata.android]` of the crate's [`Cargo.toml`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/hello_cube_mobile/Cargo.toml): the application id, `min_sdk_version = 28`, `target_sdk_version = 36`, `orientation = "landscape"`, the bundled `assets` folder and a `config_changes` list. That list matters: every change the game handles itself must be named there, or a split screen, a plugged-in keyboard or a new system language restarts the process. The example also sets `strip = "strip"`, because a debug build's library otherwise carries hundreds of megabytes of debug info into the APK. `space3d build --target android` wraps the same commands for a generated project, and `space3d doctor` prints the fix for any missing tool.

## What does the engine do on Android?

The [platforms guide](/docs/platforms/) lists it item by item. The ones that shape a game:

- Assets come from `AndroidAssetSource`, the APK's `assets/` read through the activity's asset manager. Hot reload is off.
- Rendering uses Vulkan with a GLES fallback. wgpu's debug flags are off even in debug builds, because the emulator's Vulkan driver crashed when objects were named; `WGPU_DEBUG=1` asks for names anyway.
- In the background the surface is dropped and the loop sleeps. On resume the surface is recreated and meshes and textures survive. `AudioPlugin` pauses what plays through `BackgroundHooks`.
- Touch is multi-touch `Touch`es plus `Binding::TouchRegion`; `WindowPlugin::touch_as_mouse` turns fingers into a mouse for UI written for one: a tap is a left click, a long press of 0.5 s a right click, a two-finger pinch the wheel.
- `SafeArea` reports what the status bar, navigation bar and cutout cover. On the Pixel 7 profile in landscape (2400 x 1080) it read left 136, top 74 and bottom 63 pixels, and `UiPlugin::inside_safe_area` lays the UI out inside it.
- Typing is ASCII only: a NativeActivity has no `InputConnection`, so Cyrillic, CJK and swipe typing do not arrive.

## What was run on iOS?

Less than on Android, and the docs say so. On 2026-11-12, on a Mac mini with Xcode 27.2, `hello_cube_mobile` ran in the iPhone 18 Pro Simulator on iOS 27.2: it drew the cube on Metal, loaded `assets/proof.png` from the bundle and came back from the background in the same process. It was built as a program and bundled by [`src/scripts/ios-bundle.sh`](https://github.com/SpaceCorps/Space3d/blob/main/src/scripts/ios-bundle.sh), without an Xcode project:

```text
cargo rustc -p hello_cube_mobile --lib --crate-type bin --target aarch64-apple-ios-sim
src/scripts/ios-bundle.sh target/aarch64-apple-ios-sim/debug/hello_cube_mobile HelloCube \
  org.spacecorps.space3d.hellocube target/ios src/examples/hello_cube_mobile/assets
```

iOS 27 stops an app that has not adopted the scene life cycle, so the engine registers a scene delegate class, and the app's `Info.plist` must name it. The window is the screen, `ControlFlow::Wait` paces redraws to the display (with `Poll` the run loop span hundreds of thousands of times a second), and `SafeArea` comes from the view's `safeAreaInsets`. Not done or not seen: a physical device, signing, touches and the on-screen keyboard in the Simulator, rotation, audio, and `space3d build --target ios`, the XcodeGen route.

## Which graphics tier does a phone get?

`GraphicsQuality::recommended_for` picks Medium for integrated, Apple and mobile GPUs, and the particle settings cap the GPU backend at 65k particles on mobile instead of 262k, as the [graphics guide](/docs/graphics/) tabulates. The next picture is the 300-ship [Battle scene](/blog/graphics-showcase-300-ships-100k-particles-rust/) at Medium, rendered headless at 2400 by 1080 on a desktop GPU, so it shows the tier's look and not a phone's speed. The [quality tiers post](/blog/graphics-quality-tiers-rust-low-medium-high-ultra/) compares all four tiers.

![Space3d graphics_showcase Battle scene at the Medium quality tier in a 2400 by 1080 landscape frame: ships, lasers and explosions over a purple nebula with two ship previews in the corner](/img/blog/2026-12-07-mobile-android-ios-3.webp)

The headless renderer takes any size, so a portrait frame is one environment variable away (the example's manifest asks for landscape on Android, but that is a manifest choice). The 3D template binds touch regions as a d-pad, see the [template post](/blog/rust-3d-game-template-space3d-new-physics-ball/). This is the cube at 1170 by 2532, rendered headless and scaled down for the page.

![The Space3d hello_cube scene in a tall portrait frame: an orange cube on a grey-blue plane under a dark blue sky, rendered at 1170 by 2532](/img/blog/2026-12-07-mobile-android-ios-2.webp)

## Reproduce the pictures

```text
cargo run -p hello_cube --release
SPACE3D_HEADLESS=2400x1080 SPACE3D_HEADLESS_UNPACED=1 SPACE3D_AUDIO=off SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=60 \
  cargo run -p hello_cube --release --features space3d/test
```

The capture plugin is the one behind the [golden screenshot tests](/blog/deterministic-simulation-and-golden-screenshot-tests/). Set `SPACE3D_HEADLESS=1170x2532` for the portrait frame.

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine running. For the platform side, the [Android NDK documentation](https://developer.android.com/ndk) and Apple's [safeAreaInsets reference](https://developer.apple.com/documentation/uikit/uiview/2891103-safeareainsets) explain the notch and gesture-bar insets the engine reads, and [cargo-apk](https://github.com/rust-mobile/cargo-apk) is the packaging tool. The [SpaceCorps blog](https://play.spacecorps.tech/blog/) follows the game that ships on the engine.

## Questions developers ask

### Do I write separate code for Android and iOS?

No. You write `build(app)` once. The `mobile/` crate only calls `space3d::main!(my_game::build);` and the macro emits `android_main` or `start_app` for the target being compiled. Platform differences you do handle yourself are touch controls, the safe area and the lifecycle, and the engine gives you `ActionMap` bindings, the `SafeArea` resource and `BackgroundHooks` for them.

### Has it run on a real phone?

The docs only claim the emulator and the Simulator: the Android 16 x86_64 emulator and the iPhone 18 Pro Simulator. A physical device is listed as not done for iOS, and the Xcode route (`space3d build --target ios`) was not run.

### What about text input and compressed textures?

Typing on Android is ASCII only with a NativeActivity, and ASTC compressed textures are not done. `space3d build --target android` still builds arm64 only. All of this is in the guide's "Not done" lists.

## Try it

Space3d is open source. Read [`hello_cube_mobile`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/hello_cube_mobile/src/lib.rs), the [platforms guide](/docs/platforms/) and the [getting started guide](/docs/getting-started/), see [wgpu](https://wgpu.rs) for the renderer underneath, and open an issue on [GitHub](https://github.com/SpaceCorps/Space3d) if a device behaves differently from the emulator.
