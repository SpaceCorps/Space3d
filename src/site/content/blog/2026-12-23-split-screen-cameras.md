---
title: Split screen in Rust: multiple cameras in Space3d
description: Split screen in Rust with Space3d: two cameras with their own tonemappers, a picture-in-picture view, a gizmo overlay camera and a render target panel.
date: 2026-12-23
slug: split-screen-picture-in-picture-in-space3d
tags: [daily, rendering, camera, split-screen, examples]
image: /img/blog/2026-12-23-split-screen-cameras.webp
image_width: 1920
image_height: 1080
alt: A split screen with a grey ship on the left and a brown ship on the right, a picture-in-picture top view in the upper right and a red, green and blue gizmo in the lower left
---

Split screen in Rust with Space3d is a matter of spawning more than one camera and giving each a viewport. The picture above is the engine's `Engine/Frame/Multi Camera` story at 1920 by 1080: a grey ship on the left, a brown ship on the right, a top-down inset in the upper right corner, an axis gizmo in the lower left and a small floating panel showing the other ship.

Five cameras make that one image. The code below is from the [frame stories](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-stories/src/engine/frame.rs), and the ordering rules are from the [frame guide](/docs/graphics/frame/).

## How do I split the screen between two cameras?

Give each camera a `viewport`, written as x, y, width and height in fractions of the target. The left half and the right half are two entries:

```rust
app.world.spawn((
    Name("camera".into()),
    look(-40.0),
    Camera3d {
        viewport: Some([0.0, 0.0, 0.5, 1.0]),
        clear_color: Some(SPACE),
        ..Default::default()
    },
    post,
));
app.world.spawn((
    Name("right camera".into()),
    look(40.0),
    Camera3d {
        order: 1,
        viewport: Some([0.5, 0.0, 0.5, 1.0]),
        clear_color: Some(Vec4::new(0.012, 0.005, 0.004, 1.0)),
        ..Default::default()
    },
    post.with_tonemapper(Tonemapper::AcesFitted),
));
```

The two ships sit 80 units apart, so each [viewport](https://en.wikipedia.org/wiki/Viewport) only sees its own. Cameras draw in `order`. Each half also has its own clear colour, a blue black on the left and a red black on the right.

## Can each half have its own look?

Yes. Every distinct viewport with a post-processing camera is a post group, with its own settings and its own composite. In this [split screen](https://en.wikipedia.org/wiki/Split_screen_(video_games)) the left camera uses the default AgX tonemapper and the right one uses `AcesFitted`, and the guide notes that filtering never bleeds across the split. The [tonemapping post](/blog/tonemapping-rust-game-engine-agx-aces-reinhard/) compares those curves.

Exposure is per group too. The story has an `exposure` knob, and this frame sets it to minus 2 stops:

![The same split screen at minus two stops of exposure: both ships and the inset are darker, while the gizmo keeps its bright red, green and blue](/img/blog/2026-12-23-split-screen-cameras-2.webp)

Look at the gizmo. The ships and the inset darken, and the three axes do not change at all. That is the difference between a post camera and a display view, explained two sections down.

## How does picture-in-picture work?

A [picture-in-picture](https://en.wikipedia.org/wiki/Picture-in-picture) view is a post camera in a smaller viewport on top of a larger one. The guide says it is composited afterwards and overwrites its rectangle. The story puts one in the right half's corner and runs it 1.5 stops brighter:

```rust
Camera3d {
    order: 2,
    viewport: Some([0.72, 0.04, 0.25, 0.3]),
    clear_color: Some(Vec4::new(0.05, 0.05, 0.08, 1.0)),
    ..Default::default()
},
post.with_exposure(exposure + 1.5),
```

Its camera looks straight down at the right ship, which is why the inset shows a cross shape while the main view shows the same ship from behind. It is a second view of the same world, not a copy of the pixels, so moving the ship moves both.

Which camera sets the frame's HDR mode and render scale? The group's lead camera, meaning its highest order post camera. Differing values on other cameras in the same target are ignored with a warning, so set them in one place. See the [render scale post](/blog/render-scale-dynamic-resolution-in-space3d/) for what that value does.

## How do I draw a gizmo or minimap on top?

Add a camera with no post component. The story's gizmo camera uses `clear_color: None`, so it keeps the picture underneath, and `order: 10`, so it draws late:

```rust
Camera3d {
    order: 10,
    viewport: Some([0.0, 0.0, 0.5, 1.0]),
    clear_color: None,
    projection: Projection::Perspective {
        fov_y: 0.35,
        near: 0.1,
        far: 50.0,
    },
    ..Default::default()
},
```

This is a display view. It draws after the composites, in low dynamic range, without tonemapping, straight into the target at one sample. It suits debug axes, a 3D HUD or a minimap, and it is why exposure left the gizmo alone. The tripod lives at a height of 200 units, far above the ships, so no other camera sees it.

## How does the floating ship panel work?

The last camera does not draw to the screen at all. It renders the right ship into a 128 by 96 texture with `order: -1`, a transparent clear and `RenderTarget::Texture(rt)`, and a quad in the left half shows that texture with alpha blending. That is why the little ship on the left looks blocky: its texture is small. The [render-to-texture post](/blog/render-to-texture-in-space3d/) goes through targets and HUD insets in detail.

A render target with post is its own post group and pays for its own passes, so keep previews small and simple. The [post-processing guide](/docs/graphics/post/) lists the effects each group can carry, and the [performance guide](/docs/performance/) covers measuring the result.

## How do I run it and capture a frame?

Render the story headless with the [gallery example](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-stories/examples/gallery.rs):

```bash
cargo run -p space3d-stories --example gallery -- out "Engine/Frame/Multi Camera"
```

The gallery uses the story's default size and knobs. The large frames here came from [`run_story_headless`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-stories/src/runner.rs) at 1920 by 1080. A crop of the left half shows the gizmo and the floating panel together:

![The left half of the frame: the small floating ship panel above, the grey ship in the middle and the three coloured axes below](/img/blog/2026-12-23-split-screen-cameras-3.webp)

Stories, knobs and the gallery are described in the [storybook guide](/docs/storybook/) and the [storybook post](/blog/storybook-stories-rust-game-engine/).

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine running, and the game behind it is followed on the [SpaceCorps blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### Does a split screen render the world twice?

Each camera draws what it sees into its own viewport, so two cameras are two views of the scene. Keep that in mind when you budget a two player mode.

### Can the two halves use different exposure?

Yes. Each distinct viewport with a post camera has its own settings, including tonemapper and exposure.

### Why is my overlay not affected by tonemapping?

A camera without post on an existing viewport is a display view. It draws after the composite, directly into the target, through [wgpu](https://wgpu.rs) at one sample.

## Try it

Get the [Space3d repository](https://github.com/SpaceCorps/Space3d), run the gallery command, and read the [graphics guide](/docs/graphics/) before adding a second player.
