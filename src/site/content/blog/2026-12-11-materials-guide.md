---
title: Rust PBR Materials: Maps, Shading and glTF Import
description: How Space3d materials work in Rust: texture maps and color spaces, tangents, the Standard shading model, glTF import and pipeline prewarm, from the docs.
date: 2026-12-11
slug: materials-guide-in-space3d
tags: [daily, materials, gltf, rendering]
image: /img/blog/2026-12-11-materials-guide.webp
image_width: 1920
image_height: 1080
alt: Three grey riveted spaceships with orange stripes and glowing cyan windows, one inside a translucent blue shield, among rocks and long shadows, from the Space3d pbr_showcase example
---

PBR materials in a Rust game engine come down to a handful of decisions: which texture goes in which color space, where the tangents come from, which shading model lights the surface, and how a glTF file turns into all of that. The picture above is the `pbr_showcase` example rendered headless by Space3d, with three glTF ships whose riveted plates, stripes and window glow come from baked maps.

This post follows the engine's [materials guide](/docs/graphics/materials/) and shows where the example uses each part. The blend modes, the sky and the sun's shadow are covered in the [PBR showcase post](/blog/pbr-materials-shadows-rust-game-engine/), so here the focus is the material itself.

## Which maps can a Space3d material use?

`Material` takes a base color, metallic and roughness factors, an emissive color, and four maps: normal, metallic-roughness, occlusion and emissive. Every map sits behind a uniform flag, so a material without maps renders bit for bit as it did before the maps existed. The guide's example builds one from images:

```rust
let assets = app.resources.expect_mut::<RenderAssets>();
let base = assets.add_image(albedo);            // sRGB (color)
let normal = assets.add_image_linear(normals);  // linear (data)
let orm = assets.add_image_linear(orm);         // linear: R occlusion, G roughness, B metallic
let glow = assets.add_image(emissive);          // sRGB (color)
let material = Material::color(Vec4::ONE)
    .with_texture(base)
    .with_normal_map(normal, 1.0)
    .with_orm_map(orm)
    .with_emissive_map(glow, Vec3::splat(4.0));
```

The emissive factor multiplies the map, and a value above 1 feeds bloom when post-processing is on. `with_uv_transform` applies a `KHR_texture_transform` (offset, rotation, scale) to every map, and a second UV set can be assigned to chosen maps.

![The pbr_showcase scene at frame 40, the three ships earlier in their motion with shields and beacons](/img/blog/2026-12-11-materials-guide-2.webp)

## Why does the color space of a texture matter?

Color maps (base color, emissive) are stored as sRGB and data maps (normal, metallic-roughness, occlusion) are linear numbers. The engine has two upload calls for this, `add_image` for `Rgba8UnormSrgb` and `add_image_linear` for `Rgba8Unorm`. If a data map is uploaded as sRGB by mistake it still works, because the shader re-encodes the sample, but it loses precision and the engine logs a warning. The showcase itself uses `add_image_linear` for a soft-disc texture in its particle puffs. For background on the idea, see the [sRGB overview](https://en.wikipedia.org/wiki/SRGB).

When the occlusion texture is the same handle as the metallic-roughness texture, the engine samples it once: R is occlusion, G roughness, B metallic. That is the ORM packing glTF exporters often use. A map that is missing or not uploaded yet binds a white default and is switched off in the material, so the factors alone apply.

## Where do the tangents come from?

A normal map needs a tangent frame. With vertex tangents (MikkTSpace, as baked maps expect), you register the mesh with `RenderAssets::add_mesh_with(data, MeshExtras::new().with_tangents(t))`, and `compute_mikktspace_tangents` can compute them; the guide says to run it off the frame. Without vertex tangents the shader builds a frame from screen-space derivatives, which is correct for most maps and differs slightly from a [MikkTSpace](http://www.mikktspace.com/) bake along seams. Tangents and a second UV set live in an extension stream of 16 bytes per vertex next to the mesh arena.

## What does the Standard shading model change?

`LightingSettings::shading` is frame-wide. `ShadingModel::Classic` is the default and keeps the original Blinn-Phong-style look pixel for pixel. `ShadingModel::Standard` uses a GGX distribution, height-correlated Smith visibility, Schlick Fresnel and Lambert diffuse, and adds back the energy that single scattering loses, so rough metals do not darken. The guide recommends it with image-based lighting. The showcase turns it on in its setup system, from [`main.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/pbr_showcase/src/main.rs):

```rust
ctx.resources.insert(LightingSettings {
    shading: ShadingModel::Standard,
    ibl: IblSettings {
        // WebGL2 links and draws the bake passes slowly: a few per frame.
        bake_passes_per_frame: web.then_some(6),
        ..IblSettings::default()
    },
    ..LightingSettings::default()
});
```

On the web, the image-based lighting bake is spread over frames with `bake_passes_per_frame`, because each render pass has a fixed cost there. The [wgpu](https://wgpu.rs/) backends with compute shaders do it in one dispatch per mip level instead.

## How does a glTF file become a material?

The `GltfLoader` reads every material slot into `MaterialData`: base color, metallic-roughness, normal with its scale, occlusion with its strength, emissive with `KHR_materials_emissive_strength`, `KHR_materials_unlit`, alpha mode and cutoff, double-sidedness, and for each slot its `texCoord`, sampler and texture transform. The [glTF 2.0 specification](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html) defines those fields. A render bridge then uploads the model:

```rust
let task = prepare_model_async(model, ModelUploadOptions::default());
// when the task is ready, on the main thread:
let render_model = prepared.upload(&mut assets);
spawn_model(&mut world, &render_model, Transform::IDENTITY);
```

`prepare_model_async` generates MikkTSpace tangents for normal-mapped primitives that lack a `TANGENT` attribute, off the frame. The showcase calls `spawn_model` three times for its ships, with different positions, yaw and scale. The storybook's `Engine/Materials/glTF Import` story loads a small ship model with baked base color, normal, ORM and emissive maps and no tangents; the [storybook post](/blog/storybook-stories-rust-game-engine/) shows how stories work. Games that build their own materials can add just the maps with `apply_material_maps`, which leaves base color, blend mode and surface factors alone.

![The pbr_showcase scene at frame 400, the ships turned and drifting past the rocks](/img/blog/2026-12-11-materials-guide-3.webp)

## What does prewarm do?

Pipelines are built on first use, and on WebGL2 each program link takes 50 to 150 ms, which shows up as a hitch. `Renderer::prewarm` builds the forward pipelines for the materials you list during a loading screen, after one frame of the scene so the frame-wide settings are known:

```rust
let request = space3d::render::PrewarmRequest { materials: vec![hull.clone(), shield.clone()], ..Default::default() };
app.resources.expect_mut::<Renderer>().prewarm(&request);
```

Changing `ShadingModel`, `normal_maps` or the shadow filter re-specializes every lit pipeline once. This pairs with loading assets in the background; the [async loading post](/blog/async-asset-loading-rust-game-engine/) covers the loading side.

## Does it run on WebGL2 and low-end devices?

The guide says everything above works on WebGL2 and GLES 3.0. A material binds 5 textures and the view 4 more, 9 of the 16 fragment texture units, with no storage buffers. `LightingSettings::normal_maps = false` ignores normal maps on low-end devices. For the quality presets that bundle such switches, see the [quality tiers post](/blog/graphics-quality-tiers-rust-low-medium-high-ultra/), and for the browser build the [web demo post](/blog/rust-game-in-the-browser-wasm-webgpu-webgl2/).

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the renderer in motion, and the [graphics showcase post](/blog/graphics-showcase-300-ships-100k-particles-rust/) pushes the same materials to 300 ships.

## Questions developers ask

### Should I upload my normal map as sRGB?

No. Upload data maps with `add_image_linear`. An sRGB upload still works because the shader re-encodes it, but precision is lost and a warning is logged.

### Do I need tangents in my glTF file?

No. If a normal-mapped primitive has no `TANGENT`, `prepare_model_async` generates MikkTSpace tangents off the frame. Without any vertex tangents the shader falls back to screen-space derivatives.

### How do I avoid a hitch when a material first appears?

Call `Renderer::prewarm` with the materials you will spawn, on a loading screen after one frame of the scene.

## Try it

```text
cargo run -p pbr_showcase --release
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=200 cargo run -p pbr_showcase --release --features space3d/test
```

Read the [materials guide](/docs/graphics/materials/), the [same guide on GitHub](https://github.com/SpaceCorps/Space3d/blob/main/src/docs/graphics/materials.md), the [Physically based rendering](https://en.wikipedia.org/wiki/Physically_based_rendering) background and the repository at [github.com/SpaceCorps/Space3d](https://github.com/SpaceCorps/Space3d). The game built on the engine is at [play.spacecorps.tech](https://play.spacecorps.tech/blog/).
