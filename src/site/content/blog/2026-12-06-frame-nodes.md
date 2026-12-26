---
title: Custom Render Nodes in a Rust wgpu Engine: Depth-Tint Example
description: Draw your own full-screen pass into Space3d's frame with a RenderNode: phase slots, scene depth reads, MSAA and WebGL2 paths, shown by the frame_nodes example.
date: 2026-12-06
slug: custom-render-nodes-rust-wgpu-depth-tint
tags: [daily, rendering, render-graph, examples]
image: /img/blog/2026-12-06-frame-nodes.webp
image_width: 640
image_height: 360
alt: Two rows of pale cubes receding down a long plane toward a dark blue sky, tinted warm cream near the camera and cool blue toward the distance by a custom depth-reading render node, from the Space3d frame_nodes example
---

A render node is the engine's answer to "I need to draw something into the frame that the built-in passes do not know about": a depth-based tint, a custom particle layer, a full-screen effect. In Space3d it is a Rust trait, `RenderNode`, whose `draw` records into a pass the frame already owns. The `frame_nodes` example above uses one to tint the scene by its distance, warm near the camera and cool far away, by reading the scene depth. The two rows of cubes are plain meshes; the colours come from the node.

This post shows what a node has to implement, what the frame promises about when it is called, and how the same node survives MSAA and a WebGL2-class device. The facts are from the [frame guide](/docs/graphics/frame/) and the [source of the example](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-render/examples/frame_nodes.rs).

## What is a render node?

A node draws into passes the frame owns: a view's scene pass, its scene-depth pass, or a post group's distortion buffer. Particles, the skybox and distortion meshes are nodes in the engine itself, and the built-ins `"space3d/skybox"` and `"space3d/distortion-meshes"` are registered in the `RenderNodes` resource that `RenderPlugin` inserts. Your own node goes in the same place:

```rust
app.resources.expect_mut::<RenderNodes>().insert(
    "example/depth-tint",
    DepthTint { renderer: 0, layouts: None, pipelines: Vec::new() },
);
```

If you have not yet met the frame's other moving parts, the guide's earlier sections cover HDR scene textures, tonemapping and the render scale; the [post-processing post](/blog/post-processing-bloom-agx-film-grain-rust/) shows the effects that run after the scene passes.

## Which methods does a node implement?

Four, shown here from the example (the shader and pipeline building are in the file):

```rust
static SLOTS: [PhaseSlot; 1] =
    [PhaseSlot::new(RenderPhase::Transparent, 100).reading(SceneReads::DEPTH)];

impl RenderNode for DepthTint {
    fn slots(&self) -> &[PhaseSlot] { &SLOTS }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) {
        if ctx.frame.renderer != self.renderer {
            self.renderer = ctx.frame.renderer;
            self.layouts = Some((ctx.layouts.view.clone(), ctx.layouts.scene.clone()));
            self.pipelines.clear();
        }
    }

    fn prewarm(&mut self, device: &wgpu::Device, targets: &[(usize, PassTarget)]) {
        for &(_, target) in targets { self.pipeline(device, target); }
    }

    fn draw(&mut self, pass: &mut wgpu::RenderPass<'static>, ctx: &DrawContext<'_>) {
        let Some(pipeline) = self.pipeline(ctx.device, ctx.target) else { return };
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, ctx.view_bind_group, &[ctx.view.view_offset]);
        pass.set_bind_group(1, ctx.scene_bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}
```

`slots` declares where the node draws: one slot in the Transparent phase at order 100 that reads scene depth. `prepare` runs once per frame before any view and is the place to keep the renderer's layouts; a new renderer is a new device, so pipelines are rebuilt. `prewarm` builds one pipeline per pass signature before the first draw, also from `Renderer::prewarm` on loading screens, because WebGL2 links programs when pipelines are created. `draw` records into the pass with the pipeline that matches `ctx.target` exactly; the viewport and scissor are set to the view's rect, and bind groups and pipeline are unset on entry. The shader is [WGSL](https://www.w3.org/TR/WGSL/) assembled from `VIEW_WGSL`, `scene_wgsl(&target)`, `OUTPUT_WGSL` and the node's own code, and the pass encodes colour through `s3d_output` so it fits any output encoding.

## In which order do nodes draw?

Per view the phases run Opaque, Skybox, Transparent, and within a phase slots draw by `(order, registration, slot index)`. The built-in batches sit at order 0 and draw before nodes of the same order, so a negative order draws before them. In the Transparent phase, slots that do not read depth draw with the built-in blended batches, then the depth-reading slots draw after the view's scene pass. `RenderNodes::schedule()` lists `(node, slot, phase, order)` in exactly this order, which is the quickest way to debug "why does my node draw behind that". Distortion slots only run in a post group's settings camera. The gallery shows each phase:

![The Space3d storybook frames for Node Phases, Soft Depth, Overlay Stages and Multi Camera in one sheet](/img/blog/2026-12-06-frame-nodes-4.webp)

The sheet is four stories from the engine's own storybook (`Engine/Frame/Node Phases`, `Soft Depth`, `Overlay Stages` and `Multi Camera`), put side by side; the [storybook post](/blog/storybook-stories-rust-game-engine/) explains how to render them yourself.

## How does a node read scene depth?

A Transparent slot declared `.reading(SceneReads::DEPTH)` draws as a whole after the scene pass, in a single-sample SceneRead pass over the view's colour, with the view's depth in group 1. The shader gets `s3d_view_depth_at(px)`, `s3d_scene_depth(px)`, `s3d_depth_valid()` and friends. The example's fragment shader computes a smoothstep over the view distance and mixes warm and cool tints:

```text
let t = smoothstep(3.0, 14.0, s3d_view_depth_at(px));
let tint = mix(vec3<f32>(1.0, 0.55, 0.2), vec3<f32>(0.2, 0.45, 1.0), t);
let alpha = select(0.0, 0.35, s3d_depth_valid() && s3d_scene_depth(px) < 1.0);
```

Where the depth is the far plane (the sky) the alpha is 0, so the dark blue sky stays as it is. How the depth is made available depends on the device and the view, and the guide has the full table of `PassTarget::depth_access`: with one sample and read-only depth it is `ReadOnlyAttached`; with four samples and one view the depth is resolved first (the minimum of the samples); without read-only depth, as on WebGL2 and GLES, it is `SampledOnly`; in the remaining multisampled cases it is `None` and `s3d_depth_valid()` is false.

## What do MSAA and WebGL2 change?

The example takes two flags, `msaa` (4x MSAA through `set_msaa_samples(4)`) and `webgl2` (`DownlevelOverride::webgl2()`), and prints counters from `RenderStats`. The three runs behind these pictures printed:

- default: `node draws 1, SceneRead passes 1, depth resolves 0`
- `msaa`: `node draws 1, SceneRead passes 1, depth resolves 1`
- `webgl2`: `node draws 1, SceneRead passes 1, depth resolves 0`

The extra depth resolve in the MSAA run is the table's row for four samples and one view. The picture below is that run; the webgl2 run uses the `SampledOnly` path and produces the same look.

![The depth-tint example with 4x MSAA: the same warm-to-cool tint on the cubes, with a depth resolve before the node draws](/img/blog/2026-12-06-frame-nodes-2.webp)

The minimum of the samples is conservative, and the guide says so: readers behind partially covered silhouette pixels are hidden, which gives slight edge aliasing instead of halos. That is why the guide advises writing shaders that handle all three accesses, using `target.depth_stencil(compare, false)` for the pipeline's depth state.

![The same scene forced onto the WebGL2-class path with DownlevelOverride::webgl2(), where depth is sampled without a depth attachment](/img/blog/2026-12-06-frame-nodes-3.webp)

For how the web build runs the same code, see [every example now runs in your browser](/blog/examples-run-in-your-browser/) and the [platforms guide](/docs/platforms/).

## What does a node cost?

A node with no work in a view costs one `prepare_view` call; slots without work cost nothing (no pass, no depth store). Each SceneRead pass, depth resolve and distortion pass is one render pass, counted in `RenderStats::{scene_read_passes, depth_resolves, distortion_passes, node_draws}`, and the guide states the renderer allocates nothing for nodes in the steady state (checked by `tests/alloc_frame.rs`). GPU timings are opt-in with `FrameSettings::default().with_gpu_timing(true)`, and nodes can time their own passes with `PrepareContext::compute_timestamps(label)`. For how Space3d measures frames, the [performance guide](/docs/performance/) is the reference.

## Run it

```text
cargo run -p space3d-render --example frame_nodes -- out.png
cargo run -p space3d-render --example frame_nodes -- out.png msaa
cargo run -p space3d-render --example frame_nodes -- out.png webgl2
```

It renders headless at 640 by 360 through `RenderPlugin::headless` and writes the PNG. In a windowed capture the engine calls `draw` again with `FrameKind::CaptureReplay` and never calls `prepare` or `prepare_view`, so keep what `draw` needs from `prepare`. The capture path is the one behind the [golden screenshot tests](/blog/deterministic-simulation-and-golden-screenshot-tests/), and [wgpu](https://wgpu.rs) is the graphics library underneath.

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows nodes such as particles and the skybox in the running engine, and the [SpaceCorps blog](https://play.spacecorps.tech/blog/) follows the game. For the concept of tonemapped HDR frames that these nodes draw into, see [high-dynamic-range rendering](https://en.wikipedia.org/wiki/High-dynamic-range_rendering).

## Questions developers ask

### Can a node draw before the built-in meshes?

Yes: give its slot a negative order. Built-in batches sit at order 0 and draw before nodes of the same order, so only negative orders go first.

### What if a device cannot sample depth?

Then `s3d_depth_valid()` is false, `s3d_soft_fade` returns 1 and `s3d_scene_occluded` is false. Write the shader to handle that, as the guide recommends.

### Do nodes need to allocate per frame?

No. Keep layouts and pipelines in the node, rebuild them only when the renderer id changes, and the steady state allocates nothing.

## Try it

Space3d is open source. Read [`frame_nodes.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-render/examples/frame_nodes.rs), the [frame guide](/docs/graphics/frame/) and the [graphics overview](/docs/graphics/), and open an issue on [GitHub](https://github.com/SpaceCorps/Space3d) if a node draws in the wrong phase.
