---
title: PBR Materials and Shadows in a Rust Game Engine
description: How the Space3d pbr_showcase example lights a top-down space scene in Rust: glTF PBR maps, a nebula skybox as image-based light, sun shadows and blend modes.
date: 2026-12-04
slug: pbr-materials-shadows-rust-game-engine
tags: [daily, rendering, pbr, examples]
image: /img/blog/2026-12-04-pbr-showcase.webp
image_width: 1920
image_height: 1080
alt: Three riveted grey test ships with orange stripes and glowing cyan panels over a rocky field in the Space3d pbr_showcase example, with long sun shadows, a blue shield bubble and three glowing beacons
---

If you are looking for physically based rendering (PBR) in a Rust game engine, this is what it looks like in Space3d. The picture above is one frame from the [`pbr_showcase` example](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/pbr_showcase/src/main.rs), rendered headless by the engine itself: a [glTF](https://www.khronos.org/gltf/) ship lit by one sun, a procedural nebula that doubles as the ambient light, and shadows that fall across rocks and ground.

This post walks through how the example builds that frame, which material features it exercises, and how you can run it and capture the same image yourself.

## What the frame shows

The example is a single top-down space scene, seen from the SpaceCorps camera angle. Three copies of a test ship, `ship.glb`, drift above a field of 40 generated rocks and a rocky ground plane. The ship carries baked base color, normal, ORM (occlusion, roughness, metallic) and emissive maps, and it is lit "straight from glTF": the engine reads the maps as authored and does not ask you to rewrite the materials.

Around the ships are the other blend modes: a blue shield bubble around the lead ship, three glowing beacons along the bottom, soft purple haze on the left, and a checkered solar grate at the top right that casts a cut-out shadow.

## How the scene is set up

The whole example is an ordinary Space3d app. `DefaultPlugins` gives you the window, input, renderer and the headless mode, and the game adds its own systems on top:

```rust
fn build(app: &mut App) {
    app.add_plugin(DefaultPlugins::new().title("Space3d — PBR showcase"));
    add_game(app);
}

fn add_game(app: &mut App) {
    app.init_resource::<Loading>();
    app.init_resource::<Showcase>();
    app.add_system(Stage::Startup, setup);
    app.add_system(Stage::Update, spawn_content);
    app.add_system(Stage::Update, controls);
    app.add_system(Stage::Update, animate);
}
```

The scene is split from the engine plugins on purpose: the tests add `add_game` to a headless app without opening a window.

## Lighting: one sun, and a sky that lights the ship

There is one `DirectionalLight` for the sun, with a `DirectionalShadow` next to it, and a low blue-tinted `AmbientLight`. The shading model is `ShadingModel::Standard`. The important part is the sky:

```rust
let light = EnvironmentLight::new(sky).with_intensity(0.8, 1.0);
ctx.world.insert(camera, (Skybox::new(sky), light)).unwrap();
```

`Skybox::new(cube)` on the camera draws the nebula behind everything. `EnvironmentLight::new(cube)` bakes irradiance and a GGX-prefiltered specular map from the same cubemap, once, on the GPU, so metal surfaces reflect the sky and shaded areas pick up its color. One generated cubemap is both the background and the image-based light. Press `E` in the example to switch the environment light off and see what the ship looks like without it. The idea is called [image-based lighting](https://en.wikipedia.org/wiki/Image-based_lighting).

![The Space3d pbr_showcase scene with the environment light switched off, the ships lit by the sun only and the shadows darker](/img/blog/2026-12-04-pbr-showcase-3.webp)

The picture above is the frame with the environment light off (`SPACE3D_PBR_OFF=env`), so the shadows lose the sky's fill and turn nearly black.

## Shadows for a top-down game

A top-down game does not need a shadow map that covers the whole world. The example fits the sun's shadow to the camera's view of the slab where the scene lives:

```rust
DirectionalShadow::new()
    .with_map_size(if web { 1024 } else { 2048 })
    .with_fit(ShadowFit::top_down(0.0, 8.0, 200.0))
```

`ShadowFit::top_down(plane_y, half_thickness, max_distance)` is the fit meant for top-down games, and `Bounds(aabb)` fits a fixed box instead. The map is 2048 by 2048 on desktop and 1024 by 1024 on the web. You can pick a filter with `ShadowFilter` (`Hard`, `Pcf4`, `Pcf9` or `Pcf16`), and `Material::shadows` opts a mesh in or out. Press `S` to toggle the shadow while the example runs. Shadow mapping itself is a standard technique, described on [Wikipedia](https://en.wikipedia.org/wiki/Shadow_mapping).

![PBR materials in a Rust game engine with the sun shadow switched off: the same Space3d scene with no shadows under the ships or rocks](/img/blog/2026-12-04-pbr-showcase-2.webp)

The picture above is the same frame with the shadow off (`SPACE3D_PBR_OFF=shadow`): the ships and rocks lose the dark cutouts that anchor them to the ground.

## The five blend modes

`BlendMode` has five values: `Opaque`, `AlphaMask`, `AlphaBlend`, `Premultiplied` and `Additive`. The example uses each of them for what it is good at:

- **Alpha blend** for the shield: `Material::color(...)` with alpha 0.18, drawn with `BlendMode::AlphaBlend`. A transparent material receives shadows but casts none.
- **Additive** for the beacons: `Material::additive(color)`, unlit, so they glow.
- **Premultiplied** for the haze: it adds its color and dims what is behind it.
- **Alpha mask** for the solar grate: `.with_alpha_mask(0.5)` discards pixels under the cutoff, and the shadow gets the same holes.

`render_order` orders transparent meshes, and `LightingSettings::transparent_sort` sorts instances back to front.

## Content is generated off the frame

The ship's glTF decode, its MikkTSpace tangents (the ship has no `TANGENT` data, so the upload computes them), the sky's faces and the rock meshes are all built on the compute pool. A system spawns the scene when the task is done, so the first frames never stall on loading. On the web the environment bake is spread over frames with `IblSettings::bake_passes_per_frame`.

The alpha modes follow glTF's `alphaMode` values, as the [glTF 2.0 specification](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html) defines them, and the blend math is [alpha compositing](https://en.wikipedia.org/wiki/Alpha_compositing).

## Run it and capture the frame

```text
cargo run -p pbr_showcase --release
```

To render the picture in this post without a window, use the engine's screenshot plugin, which works with the headless mode:

```text
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=pbr.png SPACE3D_SCREENSHOT_AT_FRAME=90 \
  cargo run -p pbr_showcase --release --features space3d/test
```

`SPACE3D_SCREENSHOT` takes a path (a `{n}` in it becomes the shot number when you take several with `SPACE3D_SCREENSHOT_COUNT` and `SPACE3D_SCREENSHOT_EVERY`), and the app exits after the last shot. The same idea powers the golden-screenshot tests described in [deterministic simulation and golden screenshot tests](/blog/deterministic-simulation-and-golden-screenshot-tests/). `SPACE3D_PBR_OFF=shadow,env` (or either word alone) starts the example with the shadow or the environment light off, which is how the comparison pictures here were made.

The example has the lighting; for the other half of the look, see [post-processing: bloom, AgX and film grain](/blog/post-processing-bloom-agx-film-grain-rust/), for effects layered on top [particle effects in Rust](/blog/particle-effects-rust-space-battle/), and for the same lighting at scale the [300-ship graphics showcase](/blog/graphics-showcase-300-ships-100k-particles-rust/). The engine also runs these examples in the browser: [every example now runs in your browser](/blog/examples-run-in-your-browser/).

## Watch it

The Khronos Group's [Advanced PBR Material Parameters in glTF webinar](https://www.youtube.com/watch?v=N_p3yvs7DHY) explains what the glTF material slots mean, and OGLDEV's [Physically Based Rendering In OpenGL Using GLTF2](https://www.youtube.com/watch?v=IjwL_pTAxWw) walks through the metallic-roughness workflow and image-based lighting in code. The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine itself, and the game built on it has its own [blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### Does PBR work in the browser?

Yes. Material maps, blend modes, the alpha mask, the skybox, the image-based light bake and the directional shadow are all listed as working on WebGL2 in the [graphics guide](/docs/graphics/). The example adapts for the web: a 1024 shadow map and a bake spread over frames.

### Do I have to convert my glTF files?

No. The upload converts the base color, normal, metallic-roughness, occlusion, emissive and alpha-mode slots as authored, treats base color and emissive as sRGB and the rest as linear, and generates tangents when the file has none.

### How is this picture made without a window?

The frame was rendered with `SPACE3D_HEADLESS` and saved by `SPACE3D_SCREENSHOT`. There is no screenshot tool involved: the engine renders the frame and writes the PNG.

## Try it

Space3d is open source. Read the example in [`src/examples/pbr_showcase`](https://github.com/SpaceCorps/Space3d/tree/main/src/examples/pbr_showcase) ([`src/main.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/pbr_showcase/src/main.rs)), start with the [graphics guide](/docs/graphics/) and the [materials guide](/docs/graphics/materials/), see the [wgpu project](https://wgpu.rs) the renderer is built on, and open an issue on [GitHub](https://github.com/SpaceCorps/Space3d) if a material does not look the way you expect.
