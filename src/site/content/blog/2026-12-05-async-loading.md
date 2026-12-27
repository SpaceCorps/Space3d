---
title: Async Asset Loading in Rust Without Frame Stalls
description: Stream textures and a model over HTTP in a Rust game without blocking a frame: the Space3d async_loading example, AssetSource, AssetServer and compute_then.
date: 2026-12-05
slug: async-asset-loading-rust-game-engine
tags: [daily, assets, async, examples]
image: /img/blog/2026-12-05-async-loading.webp
image_width: 1920
image_height: 1080
alt: A ring of twelve spinning cubes with checkered, noise and gradient textures in different colors around a flattened green model, with a bumpy copper-colored sphere at the top, on a dark blue background in the Space3d async_loading example
---

Async asset loading in a Rust game means a texture can arrive from a network half a second late and the game does not drop a frame. The `async_loading` example proves it in about 500 lines: it starts a small HTTP server inside the process, serves 12 generated textures and an OBJ model with artificial latency, and keeps a ring of cubes spinning while everything streams in. The picture above is the finished state, rendered headless by Space3d itself: every cube has its texture, the green model sits in the middle and the bumpy sphere on top was built on the compute pool.

This post explains each piece, shows two earlier frames from the same run so you can see the loading happen, and gives the commands to try it.

## How does a Rust game load assets over HTTP without blocking?

By turning every step into a task. The example registers a custom `AssetSource` named `net`, which reads bytes through the engine's `Http` client and returns a boxed future instead of waiting:

```rust
impl AssetSource for NetSource {
    fn read(&self, path: &AssetPath) -> BoxedFuture<Result<Vec<u8>, AssetError>> {
        let url = format!("{}/{}", self.base.trim_end_matches('/'), path.path());
        let request = self.http.fetch(HttpRequest::get(&url));
        Box::pin(async move {
            match request.await {
                Ok(response) if response.is_success() => Ok(response.body),
                Ok(response) if response.status == 404 => Err(AssetError::NotFound(url)),
                Ok(response) => Err(AssetError::Other(format!("GET {url}: HTTP {}", response.status))),
                Err(e) => Err(AssetError::Other(format!("GET {url}: {e}"))),
            }
        })
    }
}
```

Anything you load as `net://tex00.png` goes through it. The [performance guide](/docs/performance/) states the rule behind the design: file, network and database I/O return tasks, the asset server reads bytes on the I/O runtime, decodes on the compute pool and inserts the result in `PreUpdate`. The whole example is [`src/examples/async_loading/src/main.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/async_loading/src/main.rs).

## What does the demo server do?

It makes loading slow on purpose. `HttpServer` (re-exported axum underneath) serves `/manifest.json` and `/files/{name}`, and each file waits for a deterministic delay before answering:

```rust
fn latency(name: &str) -> Duration {
    let h = name
        .bytes()
        .fold(7u64, |h, b| h.wrapping_mul(31).wrapping_add(b as u64));
    Duration::from_millis(200 + h % 1400)
}
```

That gives every file between 200 ms and 1.6 s, the same on every run, so the picture is reproducible. The 12 textures are generated in code (checker, value noise and radial gradient, tinted with a different hue each) and encoded as PNG, and the model is a sphere scaled to 0.6 on Y, exported as OBJ. A test checks that the latency is bounded and stable.

![Async asset loading in Rust: the Space3d async_loading ring at 0.5 seconds with three textured cubes and nine grey placeholders](/img/blog/2026-12-05-async-loading-2.webp)

The picture above is an early frame, about half a second in: three textures have arrived (a green and a pink noise cube and a blue one), the other nine cubes still wear the grey placeholder, and the compute-built sphere is already there while the model is still in flight.

## How do the placeholders and the manifest work?

Startup spawns the 12 cubes with a plain grey `Material::srgb(0.35, 0.35, 0.38)` and a `Spin`, so the scene is complete and moving from frame one. A second startup system asks the server what to load, and when the JSON arrives it starts every load at once:

```rust
ctx.resources
    .expect::<Http>()
    .get_json_then(url, |ctx, manifest: Result<Manifest, NetError>| {
        // ...
        let slots: Vec<Slot> = manifest
            .textures
            .iter()
            .zip(entities)
            .map(|(name, entity)| Slot {
                entity,
                handle: server.load(format!("net://{name}")),
                done: false,
            })
            .collect();
        let model = server.load(format!("net://{}", manifest.model));
        // ...
    });
```

`get_json_then` calls you back on the main thread when the request finishes, and `server.load` returns a `Handle` immediately. A system called `apply_loaded` checks `load_state` every frame, and when a handle reads `LoadState::Loaded` it uploads the image and swaps the cube's material for `Material::default().with_texture(texture)`. A failed load is logged once and counts as finished, and its cube keeps the placeholder.

![The Space3d async_loading example one second in: nine textured cubes and three grey placeholders, the copper sphere on top](/img/blog/2026-12-05-async-loading-3.webp)

One second in (above), most textures have landed in a different order from the cube order, because the arrival order is the latency order, not the manifest order.

## How do you build a heavy mesh without a hitch?

You hand the work to the compute pool and take the result on the main thread. The bumpy sphere is a subdivided sphere with a sine displacement, built off the frame:

```rust
ctx.resources.expect_mut::<AsyncQueue>().compute_then(
    || {
        let mut mesh = MeshData::sphere(1.0, 32, 24);
        edit::mesh::subdivide(&mut mesh);
        edit::mesh::subdivide(&mut mesh);
        // displace every vertex, then recalculate smooth normals
        mesh
    },
    |ctx, mesh: MeshData| {
        let triangles = mesh.triangle_count();
        // upload and spawn the entity
    },
);
```

The first closure runs on a worker thread, the second on the main thread when the first is done. In the run behind these pictures the example printed `procedural mesh ready (24576 triangles, built on the compute pool)`. The same pattern is in the [getting started guide](/docs/getting-started/) under "never block the frame", and the [PBR post](/blog/pbr-materials-shadows-rust-game-engine/) uses it for a glTF decode, tangents and a procedural sky.

## How do you know the frame never stalled?

A watchdog system in `Stage::Last` records the longest frame while anything is still loading, skipping the first ten frames for window creation and pipeline compilation. When all 14 assets (12 textures, the model and the procedural mesh) are done it prints a summary. In the headless run for this post it read:

```text
all 14 assets ready after 1.36 s: 72 frames rendered meanwhile, longest frame 24.3 ms
```

The performance guide's own measurement, a debug build on an M4 Max, has the 14 assets arriving over about 1.4 s with about 155 frames rendered and the longest frame around 17 to 22 ms, from texture uploads and first-use pipeline creation. Those figures depend on the machine and on pacing, so read them as an order of magnitude: the point is that the number of frames rendered meanwhile is not zero. The window title also shows live progress, `{ready}/{total} assets`.

## Does it work on the web?

The example is native only. Its header explains why: on the web the same pattern simply uses the default `HttpSource`, which already reads through `fetch`. The engine's examples run in the browser, as described in [every example now runs in your browser](/blog/examples-run-in-your-browser/), and the tasks layer uses `wasm-bindgen-futures` there instead of tokio.

## Run it and capture the frame

```text
cargo run -p async_loading
SPACE3D_EXIT_AFTER_SECS=4 cargo run -p async_loading
cargo run -p async_loading -- --exit-when-done
```

The second line is a smoke test and the third quits when everything has loaded. To save the final state without a window, use a frame after the 1.4 second mark and leave the headless runner paced (the default), because the downloads take real time:

```text
SPACE3D_HEADLESS=1920x1080 SPACE3D_HEADLESS_UNPACED=0 SPACE3D_SCREENSHOT=loaded.png \
  SPACE3D_SCREENSHOT_AT_FRAME=100 cargo run -p async_loading --release --features space3d/test
```

Use frame 30 or 60 for the half-loaded pictures above. The capture plugin is also what drives the [golden screenshot tests](/blog/deterministic-simulation-and-golden-screenshot-tests/).

## Watch it

timClicks' [Unwrapping Async/await in Rust (incl. futures, executors and tokio)](https://www.youtube.com/watch?v=45FzYwoOXRQ) explains the futures model behind `BoxedFuture` and the [Rust async book](https://rust-lang.github.io/async-book/) covers it in text; the engine's native I/O runs on [tokio](https://tokio.rs). The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine at work, with the game on the [SpaceCorps blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### Why not just block on the request?

Because a blocked system blocks the frame. `Task::block()` exists for tools and tests only, per the performance guide: never call it from a system.

### Can the same code load from files or a CDN?

Yes: a source is just a type that implements `AssetSource`. The example's `net` source and the default sources are interchangeable behind `server.load("scheme://path")`.

### Where does decoding happen?

On the compute pool, not the main thread. The asset server reads bytes on the I/O runtime, decodes on the compute pool and inserts the result in `PreUpdate`, and the example then uploads the decoded image to the GPU from `apply_loaded`.

## Try it

Space3d is open source. Read [`src/examples/async_loading`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/async_loading/src/main.rs), the [performance guide](/docs/performance/) and the [getting started guide](/docs/getting-started/), see [wgpu](https://wgpu.rs) for the renderer underneath, the [Rust docs](https://doc.rust-lang.org/book/) if the futures are new, and open an issue on [GitHub](https://github.com/SpaceCorps/Space3d).
