---
title: Render to texture in Rust: a second camera as a HUD inset
description: Render to texture in Rust with Space3d: a second camera draws a ship into a render target and a HUD camera shows it as an inset over the battle.
date: 2026-12-22
slug: render-to-texture-in-space3d
tags: [daily, rendering, camera, examples]
image: /img/blog/2026-12-22-render-to-texture.webp
image_width: 1920
image_height: 1080
alt: A top-down space battle over a purple nebula with two framed ship previews in the lower right corner and a statistics panel in the top left
---

Render to texture in Rust means pointing a camera at an image instead of the screen, then using that image on something else. The frame above is from the [`graphics_showcase` example](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/graphics_showcase/src/main.rs) in Space3d, rendered headless: a space battle with two framed ship previews in the lower right corner. Each preview is its own camera looking at its own ship, far away from the fight.

This post shows how those insets are built: the render target, the preview camera, the camera that draws the HUD, and what it costs. The code is from the example and the showcase scene it uses, and the rules come from the [frame guide](/docs/graphics/frame/).

## How does the showcase set up its previews?

The example does not build the scene by hand. It takes it from `space3d::stories::showcase`, the same content the storybook shows, and dresses the battle once a background task has generated the hulls, rocks and sky:

```rust
let assets = content.upload(ctx.resources.expect_mut::<RenderAssets>());
showcase::dress_battle(ctx.world, ctx.resources, &assets, &scene, &mut handles);
```

One system keeps the previews turning, registered next to the rest of the game:

```rust
app.add_system(Stage::FixedUpdate, showcase::turn_previews);
```

Inside [`scenes.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-stories/src/engine/showcase/scenes.rs), `spawn_previews` makes two 256 by 256 targets, one for a frigate and one for a gunship. Turning is a plain rotation driven by the fixed tick, so a headless capture shows the same angle for the same tick.

## How do I create a render target and a camera for it?

Ask the render assets for a target, then give a camera that target:

```rust
let rt = resources.init::<RenderAssets>().add_render_target_with(
    256,
    256,
    RenderTargetDesc::default().with_samples(4),
);
```

```rust
Camera3d::default()
    .with_clear_color(Vec4::ZERO)
    .with_target(RenderTarget::Texture(rt))
    .with_projection(Projection::Perspective {
        fov_y: 40f32.to_radians(),
        near: 1.0,
        far: 300.0,
    }),
EnvironmentLight::new(assets.sky).with_intensity(ENV_DIFFUSE, ENV_SPECULAR),
```

Three choices matter here. The clear color is fully transparent, so only the ship lands in the texture. Four samples give [multisample anti-aliasing](https://en.wikipedia.org/wiki/Multisample_anti-aliasing) inside the target, resolved into it. The environment light is per camera, so the preview ship gets the same nebula lighting as the fight, which the [skybox and IBL post](/blog/skybox-image-based-lighting-rust-game-engine/) explains.

The preview cameras have no `PostProcess`, so each one is a single render pass. The preview ships sit at a place the code calls `HANGAR`, 20,000 units below the battle, which keeps them out of the main camera's picture.

![The same battle a moment later, with green, red and blue beams, explosions and the two ship previews turned to a new angle](/img/blog/2026-12-22-render-to-texture-2.webp)

## How do I show a render target as a HUD inset?

A render target is a texture handle, so any material can sample it. The showcase draws it on a flat quad:

```rust
Material::unlit(Vec4::ONE)
    .with_texture(rt)
    .with_blend(BlendMode::AlphaBlend),
```

The quads are viewed by a third camera with an [orthographic projection](https://en.wikipedia.org/wiki/Orthographic_projection), 2 units tall:

```rust
Camera3d {
    clear_color: None,
    order: 10,
    ..Camera3d::default().with_projection(Projection::Orthographic {
        height: 2.0,
        near: 0.1,
        far: 20.0,
    })
},
```

`clear_color: None` keeps what is already on screen, and `order: 10` draws it after the battle camera. The frame guide calls such a camera a display view: a camera without post on a viewport that a post camera already uses. It draws after the composite, without tonemapping, straight into the target at one sample. That is what a [head-up display](https://en.wikipedia.org/wiki/Head-up_display) wants: the battle's exposure and [tonemapper](/blog/tonemapping-rust-game-engine-agx-aces-reinhard/) do not change the inset.

Each inset also gets a dark translucent panel and a thin frame made of four more quads, so it reads as a panel rather than a giant ship in the fight. This crop of the hero frame shows both:

![Close crop of the two HUD insets: an orange fighter and a grey gunship rendered to texture, each on a dark framed panel](/img/blog/2026-12-22-render-to-texture-3.webp)

## What does a second camera cost?

A target without post costs one pass per camera, which is why the previews stay plain. Adding post changes that. The [migration guide](/docs/graphics/migration/) reports that every render-target camera with post is its own post group, and that its bloom chain is about 9 render passes whatever its size. It gives the example of four small shop cards raising a frame to 47 passes against 11 without them. The advice there is to skip bloom on small previews, which `Bloom::min_rect_height` can do; see the [post-processing guide](/docs/graphics/post/).

Alpha still works if you do use post: the composite un-premultiplies before tonemapping and re-premultiplies after, so no haze appears where nothing was drawn, which is the usual concern in [alpha compositing](https://en.wikipedia.org/wiki/Alpha_compositing). For a monitor screen inside the world that should glow, use `RenderTargetDesc::hdr()`, which stores linear, unclamped radiance.

Models drawn in a preview also keep their detail. For entities with `MeshLod`, the engine picks the level of detail by the largest size on screen in any active camera, so a model shown close up in a preview keeps its detail while the same model is far away in the world. The showcase sets its overall cost through [quality tiers](/blog/graphics-quality-tiers-rust-low-medium-high-ultra/).

## Run it and capture the frame

To play the battle:

```bash
cargo run -p graphics_showcase --release
```

To capture one frame without a window, as this post did:

```bash
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=600 cargo run -p graphics_showcase --release
```

The panel in the top left is the example's own egui readout, and the [UI post](/blog/egui-ui-rust-game-engine-compact-theme-dev-tools/) covers that side. The capture variables are described in the [headless rendering post](/blog/headless-rendering-rust-render-to-png/).

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine running, and the game it was built for is followed on the [SpaceCorps blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### Can a render target be shown in egui instead of on a quad?

Yes. The graphics guide describes a ship preview for the UI: a target with 4 samples, a camera with a transparent clear targeting it, and egui showing it through `UiTextures`.

### Do particles from the battle show up in the previews?

The preview ships sit far from the maps, and particle draws are culled per view, so the battle's particles and their light flashes stay out of them.

### Which backend does this need?

The engine draws through [wgpu](https://wgpu.rs). The showcase also runs in the browser, where a WebGL2 device gets the Low tier; the [quality tiers post](/blog/graphics-quality-tiers-rust-low-medium-high-ultra/) and the [graphics guide](/docs/graphics/) list the differences.

## Try it

The source is in the [Space3d repository](https://github.com/SpaceCorps/Space3d). Run `graphics_showcase`, press `C` to follow a ship, and watch the insets keep turning while the main view moves.
