---
title: Skybox and Image-Based Lighting in a Rust Game Engine
description: How the Space3d pbr_showcase example builds one HDR nebula cubemap in Rust and uses it twice: as a Skybox behind the scene and as an EnvironmentLight.
date: 2026-12-14
slug: skybox-image-based-lighting-rust-game-engine
tags: [daily, rendering, skybox, ibl, examples]
image: /img/blog/2026-12-14-skybox-ibl.webp
image_width: 1920
image_height: 1080
alt: Three riveted grey test ships with orange stripes over a rocky field in the Space3d pbr_showcase example, lit by a sun and by the baked light of a nebula skybox
---

A skybox and image-based lighting in a Rust game engine come from the same object: one cubemap. The picture above is a frame from the [`pbr_showcase` example](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/pbr_showcase/src/main.rs) in Space3d, rendered headless by the engine itself. Its sky is a procedural nebula, and that same nebula is baked into the light that falls on the ships and the rocks.

This post follows the sky from a Rust function to a pixel: how the six faces are generated, how `Skybox` and `EnvironmentLight` use them, what the bake does, and what the frame looks like when the environment light is switched off. The [PBR post](/blog/pbr-materials-shadows-rust-game-engine/) covers the whole scene; this one stays with the sky.

## How do you make a sky in code?

The example does not load a panorama. It generates one. `nebula(d)` returns the linear HDR radiance toward a direction `d`: a very dark base color, magenta and teal clouds from fractal noise, a warm glow around one direction, and stars. The source comment calls the stars "brighter than white (they bloom)", which matters because the cubemap holds values above 1.0, not clamped colors.

```rust
/// Linear HDR radiance of the procedural nebula toward `d`: a dark sky, magenta and teal
/// clouds, a warm glow and stars brighter than white (they bloom).
fn nebula(d: Vec3) -> Vec3 {
    let n = fbm(d * 2.5 + Vec3::splat(4.0), 11);
    let clouds = ((n - 0.45) * 3.0).clamp(0.0, 1.0);
    let tint = Vec3::new(0.5, 0.1, 0.45).lerp(Vec3::new(0.05, 0.35, 0.5), fbm(d * 1.3, 21));
    let glow = d.dot(Vec3::new(0.6, 0.3, -0.75).normalize()).max(0.0).powf(24.0);
    // ... stars from a hashed 60-cell grid ...
    Vec3::new(0.002, 0.003, 0.008) + tint * clouds * 0.6 + Vec3::new(1.0, 0.6, 0.35) * glow * 1.5 + Vec3::splat(star)
}
```

`nebula_faces(128)` then walks six faces of 128 by 128 texels in cube-map face order (+X, −X, +Y, −Y, +Z, −Z), turns each texel into a direction, calls `nebula`, and stores the result as `Rgba16Float` through `f32_to_f16`. The result is a `CubemapSource::Faces` with `generate_mipmaps: true`. Half-precision floats keep the bright stars bright; the [Wikipedia article on half-precision floats](https://en.wikipedia.org/wiki/Half-precision_floating-point_format) explains the format.

None of this runs on the frame. `generate()` builds the faces on the compute pool next to the glTF decode and the rock meshes, and a system spawns the scene when the task is done. If you already have a panorama or six images, the [materials docs](/docs/graphics/materials/) list the other sources: `CubemapSource::from_faces`, `from_equirect_hdr`, `from_equirect_image` and a three.js face convention.

## How do Skybox and EnvironmentLight use one cubemap?

Once the faces are uploaded with `assets.add_cubemap(content.sky)`, two components on the camera do the rest:

```rust
let light = EnvironmentLight::new(sky).with_intensity(0.8, 1.0);
ctx.world.insert(camera, (Skybox::new(sky), light)).unwrap();
```

`Skybox::new(cube)` draws the cubemap behind everything the meshes did not cover. `EnvironmentLight::new(cube)` lights every lit material the camera draws from the same cubemap, on top of the `AmbientLight` and the lights. The two numbers in `with_intensity(0.8, 1.0)` are the diffuse and specular intensities. The [graphics guide](/docs/graphics/) states the rule briefly: `Skybox` draws it, `EnvironmentLight` bakes irradiance and GGX-prefiltered specular from it, once, on the GPU.

In this example the camera looks almost straight down, so the sky itself is barely visible and the grey-brown backdrop in the frame is the ground. What you do see is the sky's light on the hulls, which is the point of the technique: [image-based lighting](https://en.wikipedia.org/wiki/Image-based_lighting) treats the environment as a light source instead of a picture.

## What does the bake actually compute?

The docs describe two cubes made per environment. A specular cube is prefiltered for the GGX distribution, with mip `m` holding roughness `m / (mips − 1)`; its default face size is 256 by 256 (`IblSettings::specular_size`). An irradiance cube is a small 32 by 32 map (`irradiance_size`) of cosine-weighted radiance for diffuse light. Shading then combines the prefiltered radiance with a precomputed split-sum BRDF lookup table, a 64 by 64 `Rg16Float` texture that ships inside the engine.

The bake is lazy. It happens the first frame a camera's `EnvironmentLight` uses the cubemap, so a cubemap used only as a skybox never pays for it. By default every step runs in one frame. On the web the example spreads the work out:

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

`Renderer::environment_state(cube)` reports `Missing`, `Baking { passes_left }`, `Ready` or `Failed`, and the example's test asserts `Ready` for the nebula. An environment unused for 600 frames is dropped.

## What changes when the environment light is off?

The example reads `SPACE3D_PBR_OFF` at startup, a comma-separated list of `shadow` and `env`. With `env` the camera loses its `EnvironmentLight` component and keeps the sun and the faint `AmbientLight`.

![The pbr_showcase scene with the environment light off: the hulls are lit by the sun and the faint ambient light only, the sides away from the sun darker](/img/blog/2026-12-14-skybox-ibl-2.webp)

Compare it with the first image. The sun still lights the tops of the ships, but surfaces facing away from it fall back to ambient light alone, and the soft colored fill that the nebula contributes is gone. Switching off the shadow as well leaves only direct light:

![The pbr_showcase scene with both the sun shadow and the environment light off, flat sun-lit surfaces with no cast shadows](/img/blog/2026-12-14-skybox-ibl-3.webp)

With `SPACE3D_PBR_OFF=shadow,env` the ships and rocks keep their sun-lit sides but lose their cast shadows and the sky's fill. Press `E` in the running example to toggle the environment light and `S` for the shadow.

## Why does a space scene need a fill light?

A space sky is dark, and the materials guide is direct about it: away from the sun, a nebula's mean radiance is a few hundredths, so with the environment at intensity 1 the sides the sun does not reach get one or two percent of the light of a sunlit surface, which tonemaps to black. The docs recommend planning the fill as a ratio of the key light, with 10 to 20 percent keeping a top-down shadow dark but readable, and raising the diffuse intensity of `EnvironmentLight` to get there. The showcase scene in the stories crate uses a diffuse intensity of 6 for its nebula for this reason.

This example is simpler: it uses 0.8 and 1.0, a sun of intensity 2.8, and a very low ambient term. Read the [fill light section](https://github.com/SpaceCorps/Space3d/blob/main/src/docs/graphics/materials.md) before copying numbers, and measure your own sky. The stars above white are what the camera's `PostProcess` bloom picks up; the [post-processing post](/blog/post-processing-bloom-agx-film-grain-rust/) covers that stack.

## Run it and capture the frame

```text
cargo run -p pbr_showcase --release
SPACE3D_PBR_OFF=env cargo run -p pbr_showcase --release
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=90 cargo run -p pbr_showcase --release --features space3d/test
```

The first command opens the window, the second starts with the environment light off, and the third writes the frame used here without opening a window. The [headless rendering post](/blog/headless-rendering-rust-render-to-png/) explains the capture plugin, and the [testing docs](/docs/testing/) describe how the engine keeps such frames as golden images.

## Questions developers ask

### Do I need an HDR file to get a skybox?

No. A cubemap can come from six faces, an LDR or HDR panorama, or any filterable format you build yourself, as this example does with `Rgba16Float`. HDR matters for lighting: radiance above 1 survives, so stars bloom and bright regions reflect brightly in metal.

### Does image-based lighting replace the sun?

No. In this scene the `DirectionalLight` is the key light and carries the shadow; the environment adds a colored fill and reflections on top. The [materials guide post](/blog/materials-guide-in-space3d/) covers the material side.

### Does it work in the browser?

Yes. The feature table in the graphics guide lists the skybox and the IBL bake as working on WebGPU and on WebGL2, where the bake passes are spread over frames, and an 8-bit environment is used on the lowest downlevel path. See the [browser post](/blog/rust-game-in-the-browser-wasm-webgpu-webgl2/).

## Watch it

[Understanding Image Based Lighting in Physically Based Rendering with GLSL: Diffuse Lighting](https://www.youtube.com/watch?v=kx3MRLQZE8A) and its follow-up on [specular lighting and the split-sum approximation](https://www.youtube.com/watch?v=UP-GWciOeVE) explain the two bake outputs in general terms. The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine in motion, and the [SpaceCorps game blog](https://play.spacecorps.tech/blog/) follows the game built on it. The renderer talks to the GPU through [wgpu](https://wgpu.rs).

## Try it

Clone the engine from [GitHub](https://github.com/SpaceCorps/Space3d), run `pbr_showcase`, and press `E` to switch the environment light and watch the shading change. The references are the [graphics docs](/docs/graphics/), the [materials guide](/docs/graphics/materials/) and [getting started](/docs/getting-started/); for background on the technique see [cube mapping](https://en.wikipedia.org/wiki/Cube_mapping) and [skyboxes in games](https://en.wikipedia.org/wiki/Skybox_(video_games)).
