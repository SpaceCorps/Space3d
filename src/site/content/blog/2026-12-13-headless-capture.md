---
title: Headless Rendering in Rust: Render a Scene to PNG
description: Headless rendering in Rust with Space3d: build a scene, call render_to_image and save a PNG with no window. The headless_capture example, its stats and test use.
date: 2026-12-13
slug: headless-rendering-rust-render-to-png
tags: [daily, rendering, headless, testing, examples]
image: /img/blog/2026-12-13-headless-capture.webp
image_width: 1600
image_height: 900
alt: Seven colored cubes in a row with glossy spheres above them on a checkered floor, with a field of tiny green cubes in the background under a dark blue sky
---

Headless rendering in Rust means producing a finished image of a 3D scene without ever opening a window, which is what you need for screenshots, golden tests and servers. The picture above was made that way: `headless_capture`, an example in the `space3d-render` crate, builds a scene, renders one frame on the GPU into an offscreen target and writes it as a PNG. This post walks through the example's real source, what `RenderPlugin::headless` and `render_to_image` do, and how the same idea powers the engine's tests.

## What does headless rendering mean in Space3d?

It means the renderer owns an offscreen target instead of a window surface. [`RenderPlugin`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-render/src/lib.rs) registers the render resources and the `Stage::Render` system. Its `headless` field asks it to create a `Renderer` of a given size while the plugin is built, and the constructor `RenderPlugin::headless(width, height)` sets it. If no GPU adapter is available, the plugin logs a warning and the app simply has no `Renderer`; the render system then does nothing, so simulation-only apps keep working. On the web the constructor is not supported, because creating the adapter blocks.

The GPU is still involved: this is not a software rasterizer. The engine talks to it through [wgpu](https://wgpu.rs), and the target format and capture rules are the ones in the [frame documentation](/docs/graphics/frame/). The only difference from a windowed run is where the pixels go.

## How does headless_capture build its scene?

It builds an `App`, adds the headless plugin and checks that a GPU was found before spawning anything:

```rust
let mut app = App::new();
app.add_plugin(RenderPlugin::headless(640, 360));
if !app.resources.contains::<Renderer>() {
    eprintln!("no GPU adapter available");
    return;
}
app.resources.expect_mut::<RenderSettings>().draw_path = path;
```

That guard is the pattern to copy. A CI machine without a GPU should skip image work, not crash. The `path` comes from the command line: `cpu` selects `DrawPath::CpuDirect`, and `gpu` or nothing leaves the choice to the renderer. The usage line from the file is `cargo run -p space3d-render --example headless_capture -- out.png [cpu|gpu]`.

Everything is spawned straight into the world with no window, camera rig or asset files. A 256-pixel checker image is created in code with `ImageData::checker` and applied to a 40-unit plane. Seven cubes sit in a row, each with a sphere above it, colored around the hue wheel. The background is a field of 20,000 tiny cubes from one explicit instance buffer. A directional light, an orange point light and a low blue-ish ambient term light it all, and one `Camera3d` with a dark clear color looks from `(0, 2.5, 7.5)`.

```rust
app.world.spawn((
    Transform::from_xyz(x, 0.0, 0.0).with_rotation(Quat::from_rotation_y(i as f32 * 0.4)),
    Mesh3d(cube),
    Material::color(color).with_metallic_roughness(0.0, 0.4),
));
app.world.spawn((
    Transform::from_xyz(x, 1.3, 0.0),
    Mesh3d(sphere),
    Material::color(color).with_metallic_roughness(1.0, 0.25),
));
```

The cubes are dielectric with roughness 0.4, and the spheres are fully metallic with roughness 0.25. In the picture the metallic spheres read dark with small bright highlights, the usual look of a metal without an environment map to reflect. The materials follow the [materials guide](/blog/materials-guide-in-space3d/), and the instance field is the technique from the [instancing post](/blog/instancing-million-cubes-rust-wgpu/).

![The headless_capture scene at its default size of 640 by 360 pixels, with the same cubes, spheres, checkered floor and instance field](/img/blog/2026-12-13-headless-capture-2.webp)

## How does render_to_image turn a world into a PNG?

One function call does the work:

```rust
let img = render_to_image(&mut app).expect("capture");
let stats = app.resources.expect::<RenderStats>();
println!("{stats:#?}");
image::RgbaImage::from_raw(img.width, img.height, img.pixels)
    .expect("size")
    .save(&out)
    .expect("write png");
```

According to its documentation, `render_to_image` renders the app's current state without advancing time. It propagates transforms first, renders one frame, and reads the primary target back synchronously. It returns `None` when there is no `Renderer`, for example without a GPU, and on the web, where blocking is impossible; there you use `Renderer::capture()`, which returns a task. The result is the final, tonemapped sRGB image. The example then wraps the pixels in an `RgbaImage` from the [image crate](https://docs.rs/image/latest/image/) and saves a PNG. Identical inputs on the same machine give the same output: the composite dither is seeded by `Time::frame`, so two calls give the same image, as the frame docs state.

## What do the render stats show?

The example prints the `RenderStats` resource after the capture, which makes a headless run self-checking. For the default GPU path in the run behind these images, the stats read 16 batches, 20,015 instances all drawn, no culling, 247,254 triangles and `draw_path: GpuMultiDraw`. Sixteen batches are the plane, the 14 cubes and spheres, each with its own material, and one instanced field, and 20,015 is those 15 entities plus the 20,000 instances. With the `cpu` argument the same scene reported `draw_path: CpuDirect`, 16 draw calls, 2 pipeline switches and 16 material switches. Both captures were identical after compression to the WebP files on this page.

![The headless_capture scene rendered with the CpuDirect draw path, matching the GPU-driven capture](/img/blog/2026-12-13-headless-capture-3.webp)

The hero image is the same program with the size changed from 640 by 360 to 1600 by 900 in the `headless` call, a local edit that was not committed. Everything else, including the camera, is unchanged.

## Where is this used beyond screenshots?

The same mechanism sits under the test harness. `TestApp::headless(320, 240)` builds an app with a headless renderer, steps it in fixed ticks and compares frames with `assert_screenshot!` against goldens stored in `tests/__screenshots__`, as the [testing guide](/docs/testing/) describes. `require_gpu!()` skips a test, instead of failing it, when no adapter exists, and `SPACE3D_REQUIRE_GPU=1` turns that skip into a failure for CI. The [golden screenshot post](/blog/deterministic-simulation-and-golden-screenshot-tests/) covers that workflow, and the [continuous integration](https://en.wikipedia.org/wiki/Continuous_integration) setup is where it pays off.

For whole programs there is `SPACE3D_HEADLESS=1`, or `SPACE3D_HEADLESS=640x360` for a size, which runs a normal Space3d app with no window and an offscreen renderer; [getting started](/docs/getting-started/) lists the switch. The daily posts on this blog use exactly that route with `SPACE3D_SCREENSHOT`, as in the [hello cube post](/blog/rust-game-engine-hello-world-spinning-cube/).

## Questions developers ask

### Does headless mean it runs without a GPU?

No. It means without a window. The example prints `no GPU adapter available` and exits when none is found, and tests that need one use `require_gpu!` to skip. For simulation without rendering, `TestApp::no_render()` is the fastest option.

### Can I render at a different size than the plugin was created with?

The size is passed to `RenderPlugin::headless(width, height)` when the plugin is built. This example uses 640 by 360 and the hero here used 1600 by 900; each axis of `SPACE3D_HEADLESS` is clamped to the 1 to 8192 range, per the getting-started guide.

### Why use render_to_image and not a normal run?

Because it does not advance time. You decide when a frame happens, which is what makes a capture reproducible and a test stable. In a running app, frames come from the loop and the capture is asynchronous.

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine rendering live. For the offscreen technique in raw wgpu, [Learn Wgpu](https://sotrh.github.io/learn-wgpu/) has a windowless example that renders to a texture and saves frames, and the [wgpu docs](https://docs.rs/wgpu/latest/wgpu/) describe the types underneath. The [SpaceCorps game blog](https://play.spacecorps.tech/blog/) follows the game built on the engine.

## Try it

```text
cargo run -p space3d-render --example headless_capture --release -- out.png gpu
cargo run -p space3d-render --example headless_capture --release -- out_cpu.png cpu
```

The first command writes `out.png` at 640 by 360 and prints the render stats, and the second does the same on the CPU draw path. The source is [`headless_capture.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-render/examples/headless_capture.rs), the engine is on [GitHub](https://github.com/SpaceCorps/Space3d), and the capture rules live in the [frame docs](/docs/graphics/frame/) and the [performance guide](/docs/performance/).
