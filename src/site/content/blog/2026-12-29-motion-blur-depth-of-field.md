---
title: Motion blur and depth of field in Rust
description: Motion blur and depth of field in Rust: two PostProcess calls, the WGSL behind them and their limits, shown with Space3d examples.
date: 2026-12-29
slug: motion-blur-depth-of-field-in-space3d
tags: [daily, rendering, post-processing, camera, examples]
image: /img/blog/2026-12-29-motion-blur-depth-of-field.webp
image_width: 1920
image_height: 1080
alt: A rainy city junction at dusk in the city_demo example, rendered with depth of field so that some distances are softened
---

Motion blur and depth of field are the two effects that make a rendered frame look as if a camera took it. The picture above is [`city_demo`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/src/main.rs), a procedural city in the [Space3d](https://github.com/SpaceCorps/Space3d) engine, seen from a fixed camera with the lens focused at a set distance so that other depths soften.

Both are off by default. This post covers the two calls that turn them on, what the shader does with them and where they fall short.

## How do I add motion blur and depth of field in Rust?

Both are settings on the camera's `PostProcess`. The city example builds them like this:

```rust
const SHUTTER: f32 = 0.5;
const FOCUS: f32 = 20.0;

fn city_lens() -> PostProcess {
    PostProcess::default()
        .with_motion_blur(knob("CITY_SHUTTER", SHUTTER))
        .with_depth_of_field(knob("CITY_FOCUS", FOCUS), knob("CITY_DEFOCUS", 0.0))
}
```

`knob` reads an environment variable and falls back to the default, so the city ships with a shutter of 0.5 and no defocus. The panel in the example has a checkbox for each.

The arguments are simple. Shutter runs from 0 to 1 frame. The focus distance is an axial distance in world units, and the second argument is the blur radius in scene pixels at infinity. A radius of zero turns focus off. The [API](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-render-post/src/api.rs) treats values that are not finite as zero and caps the shutter and the radius. The full description is in the [post-processing docs](/docs/graphics/post/).

## How does depth of field work in one pass?

The [screen effects shader](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-render-post/src/shaders/screenfx.wgsl) reads the depth of each pixel and computes how large its blur circle should be:

```wgsl
let radius = min(12.0, fx.lens.z * abs(1.0 - fx.lens.y / max(z, 1e-5)));
if (radius + length(trail) < 0.5) { return col; }
```

At the focus distance the term is zero and the pixel is returned untouched. Farther away it approaches the radius you asked for. Closer than focus it grows quickly, which is why both sides are capped at 12 pixels. This is a screen-space approximation of the [circle of confusion](https://en.wikipedia.org/wiki/Circle_of_confusion) of a real lens.

The pixel then gathers 12 extra samples on a spiral, each turned by about the [golden angle](https://en.wikipedia.org/wiki/Golden_angle) from the last. A sample counts less as its depth differs from the centre pixel's, and drops out when the difference passes 15 percent. That keeps a sharp foreground object from bleeding into the blurred wall behind it.

![Depth of field in the headless surface study: a blue sphere in front of a tan one, with the distant floor tiles softened](/img/blog/2026-12-29-motion-blur-depth-of-field-2.webp)

## How does camera motion blur find the direction?

It reprojects. For each opaque pixel the shader takes the world position and runs it through the previous frame's [view-projection matrix](https://en.wikipedia.org/wiki/Transformation_matrix). The difference between where the point was and where it is now, scaled by the shutter, is the trail:

```wgsl
let prev = fx.lens_prev_vp * vec4<f32>(world, 1.0);
if (prev.w > 1e-5) {
    let delta = prev.xy / prev.w * vec2<f32>(0.5, -0.5) + 0.5 - fx_view_uv(suv);
    if (length(delta) < 0.2) {
        trail = delta * view.viewport.zw * fx.lens.x;
        trail *= min(1.0, 24.0 / max(length(trail), 1e-5));
    }
}
```

Three limits are visible in that snippet. A displacement of 20 percent of the view or more is rejected, so a teleport does not smear. The trail is capped at 24 pixels. And only the camera matrix is involved: an object that moves on its own is not blurred. A renderer needs [per-object motion vectors](https://en.wikipedia.org/wiki/Motion_blur) for that.

The first frame, a missed frame and a changed viewport also reset the history. For a deliberate camera cut, set the shutter to zero for that frame. Sky pixels stay sharp, and transparent objects use the depth behind them.

## Where does it sit in the post stack?

Both effects share one HDR screen-effects pass, before bloom and before overlays such as the UI. They need scene depth that can be sampled, so LDR and passthrough groups skip them. Because the work happens before [bloom](/blog/bloom-rust-game-engine-hdr-glow/) and [tonemapping](/blog/tonemapping-rust-game-engine-agx-aces-reinhard/), bright lights stay bright inside the blur. The rest of the chain is in the [post-processing example](/blog/post-processing-bloom-agx-film-grain-rust/).

One pass has a price. It cannot reconstruct the background hidden behind a near object, and a foreground silhouette does not spread over the sky. If your game needs a portrait-style bokeh, this is not that.

## How can I compare the effects headless?

The renderer ships a [surface study example](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-render/examples/surface_study.rs) that repeats one 31-frame camera path for several settings, including `focus` with `with_depth_of_field(4.4, 10.)` and `motion` with `with_motion_blur(0.85)`:

```bash
cargo run --locked -p space3d-render --example surface_study -- out/surfaces 1920 1080
```

At this camera speed the difference is subtle, so open `base.png` beside the other two and look at the floor seams. The example writes one PNG per variant and prints median GPU pass times where the device supports timing. Passes can overlap, so do not read those sums as frame times. The [materials docs](/docs/graphics/materials/) describe the scene.

The city itself runs with `cargo run -p city_demo --release`. To save one frame with a fixed camera and defocus:

```bash
CITY_CAM=26,6,44,0,4,-4 CITY_FOCUS=18 CITY_DEFOCUS=6 SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=900 cargo run -p city_demo --release
```

Motion blur needs a moving camera. `CITY_LIVE=1` lets the flythrough run in real time while `SPACE3D_SHOTS` captures it.

![The same surface study scene with camera motion blur while the camera slides sideways, softening the floor seams](/img/blog/2026-12-29-motion-blur-depth-of-field-3.webp)

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the renderer in motion, and you can [fly the city in your browser](/play/city_demo/). The game built on the engine is covered on the [SpaceCorps blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### Does motion blur affect moving enemies or cars?

No. The reprojection uses the camera's previous matrix only, so what you see blurred is the result of the camera moving. In the surface study a sphere moves too, but its own movement adds no trail.

### Why is nothing blurred after I enable depth of field?

Check the radius and the focus distance. Both must be above zero, and pixels near the focus distance are meant to stay sharp. An LDR or passthrough camera group skips the pass entirely.

### How much blur can I ask for?

Focus blur is capped at 12 pixels and the motion trail at 24. Larger values are clamped, so at high resolutions the effect looks relatively smaller.

## Try it

The code is on [GitHub](https://github.com/SpaceCorps/Space3d). Start with the [getting started guide](/docs/getting-started/), then read the [fog, SSAO and reflections post](/blog/city-demo-fog-ssao-ssr/) for the effects that run beside these two. Change `FOCUS` and watch the sharp band move through the street.
