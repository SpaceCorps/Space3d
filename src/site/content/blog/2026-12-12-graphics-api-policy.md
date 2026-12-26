---
title: Rust Engine API Stability and the Space3d Graphics Policy
description: How Space3d keeps its Rust graphics API stable: Default config structs, non-exhaustive enums, frozen types and an ownership map, shown on the graphics showcase.
date: 2026-12-12
slug: graphics-api-policy-in-space3d
tags: [daily, rendering, api, rust]
image: /img/blog/2026-12-12-graphics-api-policy.webp
image_width: 1920
image_height: 1080
alt: A space battle of colorful ships, asteroids and particle effects over a purple nebula, with the Graphics stats window and two inset camera views in the Space3d graphics_showcase example
---

Rust engine API stability is easy to promise and hard to keep, so Space3d writes its graphics policy down in one page. The picture above is frame 200 of the `graphics_showcase` example, rendered headless by the engine: a battle of ships, asteroids and about 61,000 GPU particles, which exercises almost every type that policy covers. This post explains what the [graphics API page](/docs/graphics/api/) promises, why, and which parts you will meet in your own code.

## What does the compatibility policy promise?

Code written against the reference revision keeps compiling and renders the same pixels by default. The page names the revision (Space3d 80ab72b, which the SpaceCorps game pins) and backs the promise with two tests in `src/crates/space3d`: `api_compat_249c874.rs` compiles the game's own forms of every touched type, and `prelude_policy.rs` checks that the prelude additions do not collide with any type name of the game. The page also states the one exception openly: with more than 16 point lights, each view is lit by the 16 nearest to its camera instead of the first 16 in query order, so a scene with more lights renders differently.

The policy follows ideas from the [Rust API guidelines on future proofing](https://rust-lang.github.io/api-guidelines/future-proofing.html) and from [semantic versioning](https://semver.org), applied to a renderer whose area owners kept adding features after the API was frozen. The full text is in [`src/docs/graphics/api.md`](https://github.com/SpaceCorps/Space3d/blob/main/src/docs/graphics/api.md).

## How are config structs designed to grow?

They are plain structs with public fields and `Default`, and you build them with struct update syntax or the builders. `FrameSettings`, `CameraFrame`, `RenderTargetDesc`, `PostProcess`, `LightingSettings`, `DirectionalShadow`, `ParticleSettings` and others are in this group, and new fields may be added to them. The page therefore tells you that exhaustive struct literals of these types are not covered by the guarantee: write `..Default::default()` and you are covered. The Rust Book describes [struct update syntax](https://doc.rust-lang.org/book/ch05-01-defining-structs.html) if it is new to you.

`Skybox` and `EnvironmentLight` are the exception, because they need a cubemap and have no `Default`: build them with `Skybox::new(cubemap)` or `EnvironmentLight::new(cubemap)` and the builders. The showcase follows the pattern when it picks a quality tier and the particle settings that go with it:

```rust
fn set_quality(ctx: &mut SystemCtx, q: GraphicsQuality) {
    q.apply(ctx.world, ctx.resources);
    let particles = match ctx.resources.get::<Renderer>() {
        Some(r) => ParticleSettings::for_quality_on(q, r.graphics_caps()),
        None => ParticleSettings::for_quality(q),
    };
    *ctx.resources.expect_mut::<ParticleSettings>() = particles;
    // ...
}
```

`GraphicsQuality` is an enum, and that brings up the next rule. The tiers themselves are the subject of the [quality tiers post](/blog/graphics-quality-tiers-rust-low-medium-high-ultra/).

![Space3d graphics_showcase at frame 280: ships, lasers and explosions over the nebula, the Graphics window showing 32 draw calls plus 94 particle draws](/img/blog/2026-12-12-graphics-api-policy-2.webp)

## Why are enums and info structs non-exhaustive?

So that adding a variant or a field is never a breaking change. Enums added by the graphics upgrade are `#[non_exhaustive]`, and the page tells you to match them with a wildcard arm; `GraphicsQuality` gained an `Ultra` variant that way in the integration phase. Read-only info structs such as `GraphicsCaps`, `GpuTimings`, `FrameInfo` and `ViewInfo` are `#[non_exhaustive]` too: you read their fields and never construct them. The Rust Reference documents the [`non_exhaustive` attribute](https://doc.rust-lang.org/reference/attributes/type_system.html#the-non_exhaustive-attribute).

Bit sets (`SceneReads`, `SlotMask`, `MapMask`) are newtypes with constants and `BitOr`, and traits only gain provided methods: `RenderOverlay` got `stage`, `scene_reads` and `prepare_scene`, and existing implementations compile and draw exactly as before.

## Which types are frozen?

The page lists them: `Camera3d`, `Projection`, `RenderTarget`, `DirectionalLight`, `PointLight`, `AmbientLight`, `MeshData`, `InstancedMesh`, `InstanceLayout`, `RenderSettings`, `RendererConfig`, `RenderCapabilities`, `DrawPath`, `SamplerSettings`, `RenderPlugin`, `DefaultPlugins`, `MinimalPlugins`, `GltfLoader` and `space3d_assets::Primitive`. New configuration for the new features lives in new components and resources instead of new fields on these.

Only four existing types gained fields, always with defaults that keep the old behavior: `Material`, `RenderStats`, `MaterialData` and `ModelMesh`. The two asset types use `#[serde(default)]`, so old RON or JSON files still load. `Primitive` stayed frozen because the game builds it with exhaustive literals, so its extra vertex streams (glTF `TANGENT` and `TEXCOORD_1`) live beside it in `ModelMesh::extras`. The page warns that code which removes, splits or reorders primitives must keep `extras` in step. For the material side of the story see the [materials guide post](/blog/materials-guide-in-space3d/), and for what each tier does with post-processing see the [post-processing post](/blog/post-processing-bloom-agx-film-grain-rust/).

![Space3d graphics_showcase at frame 360: another moment of the battle with laser trails and engine exhausts, 154 MB of render targets in the stats window](/img/blog/2026-12-12-graphics-api-policy-3.webp)

## Where does each part of the API live?

In one hub file per area, re-exported from the `space3d-render` crate root, so areas never edit `lib.rs`. The table in the page maps them: `settings.rs` holds `FrameSettings`, `CameraFrame` and `UploadBudget`; `output.rs` the `Tonemapper`; `node.rs` the render-node API; `material.rs` the `BlendMode` and `MapMask`; `lighting/api.rs` the `Skybox`, `EnvironmentLight` and `DirectionalShadow`; `post/api.rs` the `PostProcess` types; `lod.rs` the `MeshLod` and `LodSettings`; and `dynamic_resolution.rs` the `DynamicResolution` resource.

The prelude is deliberately small. `space3d::prelude` gains exactly `PostProcess`, `Tonemapper`, `Bloom`, `CameraFrame`, `Skybox`, `EnvironmentLight`, `DirectionalShadow` and `CubemapHandle`; everything else comes through `space3d::render::*`, and particles have their own prelude behind the `particles` feature. Custom render nodes build on the `node.rs` hub, and the [custom render nodes post](/blog/custom-render-nodes-rust-wgpu-depth-tint/) shows one. The moving parts of a frame are in the [frame guide](/docs/graphics/frame/), and upgrades from older code are in the [migration notes](/docs/graphics/migration/).

## Questions developers ask

### Can I construct a struct literal of PostProcess?

You can, but it is not covered by the guarantee. Use `PostProcess::default()` with the builders or `..Default::default()`, because new fields may be added to config structs.

### Do I need a wildcard arm when I match GraphicsQuality?

Yes. The enum is `#[non_exhaustive]`: it already gained `Ultra`, so a match without a wildcard arm would have stopped compiling when that variant arrived.

### What changed after the API was frozen?

Only additions. The page lists them by phase: levels of detail (`MeshLod`, `LodSettings`, `lod::simplify`), the `UploadBudget` resource, `DynamicResolution`, `GpuTimings`, `Tonemapper::AgXPunchy` and more, each marked additive or behavior-only. Renames and removals need the foundation maintainer's sign-off and an update of the compatibility fixtures.

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the renderer this policy protects, and the [SpaceCorps game blog](https://play.spacecorps.tech/blog/) follows the game that pins it.

## Try it

```text
cargo run -p graphics_showcase --release
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=battle.png SPACE3D_SCREENSHOT_AT_FRAME=200 \
  cargo run -p graphics_showcase --release --features space3d/test
```

The first command opens the battle scene, where Q cycles the tier, and the second writes a frame like the one above. The source is [`src/examples/graphics_showcase/src/main.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/graphics_showcase/src/main.rs), the engine is on [GitHub](https://github.com/SpaceCorps/Space3d), and the [getting started guide](/docs/getting-started/) covers the first project.
