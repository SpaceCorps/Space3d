---
title: Custom WGSL shaders in Rust: material hooks
description: Custom WGSL shaders in Rust with Space3d: add vertex_hook or fragment_hook to the built-in forward shader, with city windows, roads and kerbs as examples.
date: 2026-12-25
slug: custom-wgsl-shaders-in-space3d
tags: [daily, rendering, shaders, wgsl, examples]
image: /img/blog/2026-12-25-custom-wgsl-shaders.webp
image_width: 1920
image_height: 1080
alt: A rain-wet city street with worn lane markings, crosswalk, parked cars and lit buildings, rendered by the Space3d city_demo example with custom WGSL material hooks
---

Custom WGSL shaders are how you give one material a look that a standard PBR setup cannot express, without rewriting the whole renderer. The street above is from [`city_demo`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/src/main.rs), an example of the [Space3d](https://github.com/SpaceCorps/Space3d) engine in Rust, where small WGSL snippets change the windows, the road, the kerbs and the leaves.

This post explains the hook mechanism and reads two of those snippets. The base materials are covered in [the PBR materials post](/blog/materials-guide-in-space3d/).

## How do custom WGSL shaders work in Space3d?

A [`CustomShader`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-render-data/src/shader.rs) is a name and a string of [WGSL](https://www.w3.org/TR/WGSL/). The string is spliced into the built-in forward shader and may define one or both of two functions:

```wgsl
// End of the vertex stage: adjust any output (position, uv, color, `out.custom`).
fn vertex_hook(v: VertexInput, inst: InstanceInput, out: VsOut) -> VsOut
// End of the fragment stage: `color` is the lit linear color (alpha = base alpha).
fn fragment_hook(in: VsOut, color: vec4<f32>) -> vec4<f32>
```

A hook you leave out is replaced by one that returns its input. So a fragment hook starts from the finished lit colour: lighting and shadows are already done, and you adjust the result. The colour you return is linear, and the template encodes it for the render pass. A [shader](https://en.wikipedia.org/wiki/Shader) written this way stays short.

Everything the built-in shader declares is in scope, including the `view` and `material` uniforms, `sample_base(uv, layer)` and helpers such as `srgb_to_linear`. You cannot declare your own bindings. Prefix your helpers with something like `my_` to avoid clashing with the template.

## How do you attach custom WGSL shaders to a material?

Register it with `RenderAssets`, then point a material at the handle. From [`assembly.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/src/assembly.rs):

```rust
let road_shader = assets.add_shader(CustomShader::new("city_road", include_str!("road.wgsl")));
road_mat = road_mat.with_shader(road_shader);
```

`include_str!` keeps the WGSL in its own file, next to the Rust, and compiles it into the binary. The demo does the same for `city_windows`, `city_kerb` and `city_leaves`, and the same shader can be used by several materials: all four facade materials share the windows shader. The engine documents that a material and its shader work with every instance layout and on every draw path, which matters when you use [GPU instancing](/blog/rust-gpu-instancing-spinning-cubes/).

## How does the city fake rooms behind the windows?

The [windows hook](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/src/windows.wgsl) uses interior mapping: it traces the view ray inside a virtual room, one bay wide and one floor high, behind each pane. No room geometry exists. It reads the emissive atlas, builds a ray from the eye direction and the wall's normal and tangent, finds whether it hits the ceiling, a side wall or the back wall first, and shades that point. A seed taken from the bay's world position gives rooms different depth and brightness, and a ceiling light strip, a desk and a jamb are drawn from the hit point. The result depends on the viewing angle, which is the [parallax](https://en.wikipedia.org/wiki/Parallax) cue that sells depth.

The last lines are worth copying:

```wgsl
// Fade fine detail before rooms become subpixel.
let detail = 1.0 - smoothstep(55.0, 175.0, length(eye));
let gain = mix(0.72, room, detail) * (0.45 + 1.25 * seed);
return vec4<f32>(max(color.rgb - light, vec3<f32>(0.0)) + light * gain, color.a);
```

The hook removes the emissive light already in `color` and adds it back multiplied by the room. Glass reflection and mullions from the forward pass stay as they were. Past 175 m the detail is gone, which avoids shimmer from features smaller than a pixel.

![A city corner with dark brick and glass facades, lit and unlit windows showing rooms behind the panes, shop signs and parked cars, rendered by the Space3d city_demo example](/img/blog/2026-12-25-custom-wgsl-shaders-2.webp)

## What do the road and kerb hooks add?

The [road hook](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/src/road.wgsl) works in world metres on a 75 m street grid, so two roads meeting at a junction stay continuous. It samples the asphalt textures at several scales and adds wheel paths, darkening toward the gutter and cracks. The [kerb hook](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/src/kerb.wgsl) draws stone joints along the pavement edge procedurally, smooths them with `fwidth`, and fades them out between 16 m and 54 m. The [leaves hook](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/src/leaves.wgsl) replaces the blue sky glint on leaf cards with a soft green transmission toward the late sun.

![A wide crossroads at dusk with wet asphalt, crosswalk stripes, glass towers, pedestrians and cars with red tail lights, rendered by the Space3d city_demo example](/img/blog/2026-12-25-custom-wgsl-shaders-3.webp)

For scale, the city these sit in is generated in code, as the [procedural city post](/blog/procedural-city-generation-in-space3d/) describes, and it is lit by the setup in the [point lights post](/blog/point-lights-in-space3d/).

## What happens when a shader fails, or runs on WebGL2?

A shader that does not compile is reported once through `tracing` and by `Renderer::shader_error`, and its draws fall back to the built-in shader instead of failing the frame. Some constructs are rejected everywhere, such as your own `@group` bindings or `var<workgroup>`. Some functions, for example `textureGather*` and `countOneBits`, run on Metal, Vulkan, DX12 and [WebGPU](/blog/rust-game-in-the-browser-wasm-webgpu-webgl2/) but not on [WebGL2](https://www.khronos.org/webgl/). There you get a warning on the machine you write on and an error on the device that lacks it. Translation between shader languages is done by [naga](https://github.com/gfx-rs/wgpu/tree/trunk/naga), part of [wgpu](https://wgpu.rs). One more caution from the source: GPU culling uses the instance position and scale, so a vertex hook that moves vertices far outside the mesh bounds can be culled while partly visible.

Run the example, or capture it without a window:

```bash
cargo run -p city_demo --release
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=900 cargo run -p city_demo --release
```

The close views here were taken with `CITY_CAM="x,y,z,tx,ty,tz"` and `SPACE3D_SHOTS=4`.

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine in motion, and you can [fly through the city in your browser](/play/city_demo/). The game built on the engine is covered on the [SpaceCorps blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### Can a hook pass data from vertex to fragment?

Yes. `VsOut` has a `custom: vec4<f32>` varying for exactly that, which the vertex hook writes and the fragment hook reads.

### Can a custom shader bind its own textures?

No. Own bindings are rejected. A hook works with what the material already binds, so the windows hook reads rooms from the emissive map and the math does the rest.

### How do I pass time or wind to a shader?

The game writes the `ShaderGlobals` resource each frame and the shader reads it as `view.globals`. The [light shafts post](/blog/volumetric-light-shafts-in-space3d/) shows one use.

## Try it

Space3d is open source on [GitHub](https://github.com/SpaceCorps/Space3d). Start from [`shader.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-render-data/src/shader.rs), then read the [graphics guide](/docs/graphics/) and [getting started](/docs/getting-started/).
