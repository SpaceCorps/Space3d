---
title: Hardware Ray Tracing in Rust and wgpu: Shadows, Reflections, AO
description: Opt-in hardware ray tracing in the Space3d wgpu renderer: traced sun shadows, reflections and AO per camera, with SSR, SSAO and the shadow map as fallback.
date: 2026-12-06
slug: hardware-ray-tracing-rust-wgpu-shadows-reflections-ao
tags: [daily, rendering, ray-tracing, examples]
image: /img/blog/2026-12-06-ray-tracing.webp
image_width: 1280
image_height: 720
alt: A rain-wet street between two rows of pale buildings with neon signs, lamps and glossy spheres, their reflections traced on the mirror-like asphalt, rendered by the Space3d rt_effects example with all three ray-traced effects on
---

Hardware ray tracing in a Rust game engine sounds like a rewrite, but in Space3d it is a single field on the camera. `RayTracing` sits next to `fog`, `ssao` and `ssr` in the camera's `PostProcess`, it is off by default, and a device without ray queries simply runs the screen-space effects you already authored. The picture above is the `rt_effects` example with all three traced effects on: a wet street where the lamps, neon signs and spheres are reflected by traced rays instead of a screen-space march.

This post covers what the engine traces, how to switch it on, what each effect replaces, what it costs, and how to render the A/B pictures yourself. Every statement comes from the engine's source and its [ray tracing guide](/docs/graphics/ray-tracing/) and [ray tracing API page](/docs/graphics/ray-tracing-api/).

## Does my GPU support hardware ray tracing in wgpu?

Space3d asks for wgpu's `Features::EXPERIMENTAL_RAY_QUERY` when the adapter offers it and the backend is not GL. The renderer also passes wgpu's `ExperimentalFeatures` token, because the feature is experimental in wgpu. It is never requested on the web paths. Whether you got it is one flag:

```rust
// Renderer::graphics_caps().ray_tracing
let rt = renderer.graphics_caps().ray_tracing;
println!("ray tracing: {rt}");
```

`SPACE3D_RT=0` (also `off`, `false` or `no`) forces it off at device creation, which is how you make A/B captures on a machine that has it. The device's instance limit is reported as `GraphicsCaps::rt_max_instances`. On the machine used for the pictures here the example printed `ray tracing: true`; on a machine without the feature it writes only the first two pictures (more on that below). The [wgpu](https://wgpu.rs) project documents the backends, and its [API reference](https://docs.rs/wgpu) lists the experimental ray query feature.

## How do you turn it on?

Add `with_ray_tracing` to the camera's post-processing settings, and keep the screen-space effects as the fallback:

```rust
use space3d_render::{PostProcess, RayTracing, Ssao, Ssr};

let post = PostProcess::default()
    .with_ssr(Ssr::on())                  // fallback when RT is unavailable or off
    .with_ssao(Ssao::on())                // fallback
    .with_ray_tracing(RayTracing::on());  // all three effects with defaults
```

A camera whose `RayTracing` is at its default renders pixel-identical to before, on every device, and the effects need the same preconditions as the [city effects](/docs/graphics/city-effects-api/): HDR mode, a camera with `PostProcess` and scene depth. The [frame guide](/docs/graphics/frame/) explains that mode. If you have not met the screen-space trio, the [city_demo post](/blog/city-demo-fog-ssao-ssr/) introduces fog, SSAO and SSR first.

## What does each traced effect replace?

Three effects, each with its own settings struct, and each superseding one older path while the device supports ray tracing:

| Effect | Replaces | Settings |
|---|---|---|
| Reflections | the SSR march | `RtReflections` |
| Ambient occlusion | the SSAO march | `RtAo` |
| Sun shadows | the sun term of the shadow map | `RtShadows` |

The order in the post group, on linear HDR before bloom and exposure, is RT shadows, then SSR or RT reflections, then SSAO or RT AO, then fog. In the example the three variants are built like this, copied from [`rt_effects.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-render/examples/rt_effects.rs):

```rust
tracing(RayTracing {
    enabled: true,
    ..RayTracing::default().with_shadows(RtShadows::on().with_rays(4))
}),
tracing(RayTracing {
    enabled: true,
    ..RayTracing::default().with_reflections(RtReflections::on().with_samples(2))
}),
tracing(RayTracing {
    enabled: true,
    ..RayTracing::default().with_ao(RtAo::on().with_rays(4))
}),
```

Reflections take a ray from the G-buffer normal and roughness (a GGX half-vector sample, a mirror below roughness 0.02), shade the hit with the sun, point lights, the environment and emissives, and return the environment on a miss. Because hit radiance keeps values above display white, a lamp reflected in wet asphalt still blooms. AO uses cosine-weighted rays of length `radius` and never goes below 0.08. Shadows are a screen-space resolve: a pass traces `rays` cone rays toward the sun disc, a depth-aware blur removes the noise, and the result is `min(traced, shadow map)` for the sun term only, so ambient light never goes black.

![The same wet street with the screen-space fallback only: SSR, SSAO and the shadow map, without any ray tracing](/img/blog/2026-12-06-ray-tracing-2.webp)

The picture above is the `fallback` variant, the same scene with `Ssr`, `Ssao` and the shadow map only. It is what a device without ray queries renders, which is the point of the design: the traced picture is an upgrade, not a different look.

## What does the engine put in the acceleration structure?

One bottom-level structure (BLAS) per mesh of the mesh arena, built in place from the arena's vertex and index buffers and rebuilt only when the mesh's placement or upload epoch changes. One top-level structure (TLAS) over the ECS instances, meaning entities with `Mesh3d`, `Material` and `GlobalTransform` that are not `Hidden`. The TLAS is rebuilt only when a 64-bit hash of the gathered list (mesh, epoch, material, transform) changes, so a static scene costs the CPU gather and hash and nothing on the GPU. A [bounding volume hierarchy](https://en.wikipedia.org/wiki/Bounding_volume_hierarchy) is the general idea behind these structures.

Some honest limits, all from the guide:

- Above `RayTracing::max_instances` (default 262144) or the device limit, ray tracing is skipped with one warning and the fallback runs.
- Explicit instance buffers (`InstancedMesh`, the million-instance path) are not traced, see the [instancing post](/blog/instancing-million-cubes-rust-wgpu/).
- Alpha-masked materials get instance mask 4 and no ray sees them, so foliage cards cast no traced shadow; the shadow map still shadows from them.
- Hit shading uses per-material constants, not textures, so a reflected surface shows its constant colour.

The example's own run printed `tlas 1 instances 101 rt_passes 6` for the all-on variant: one top-level build over 101 instances and six traced passes.

![Traced reflections only: neon signs, lamps and spheres mirrored in the wet asphalt of the same street](/img/blog/2026-12-06-ray-tracing-3.webp)

## Which quality tiers get ray tracing?

`GraphicsQuality::post` decides, and it is lossless in the sense that anything forced off falls back to the screen-space version:

| Tier | Shadows | Reflections | AO |
|---|---|---|---|
| Low, Medium | off | off | off |
| High | off | 1 ray, if authored | 1 ray, if authored |
| Ultra | rays capped at 4 | samples capped at 2 | rays capped at 4 |

A device without ray tracing behaves like the tier with all three forced off. The [graphics showcase post](/blog/graphics-showcase-300-ships-100k-particles-rust/) shows the same tier selection on a battle scene.

## How do you capture the A/B pictures yourself?

```text
cargo run -p space3d-render --example rt_effects -- out_dir 1280 720
```

It writes `base.png`, `fallback.png`, `rt_shadow.png`, `rt_reflect.png`, `rt_ao.png` and `rt_all.png`, and prints the GPU time of each pass through `GpuTimings::scope_ms` (scopes `post.rt_shadow`, `post.rt_reflect`, `post.rt_ao`, `post.rt_blur`). The build counters are `RenderStats::rt_blas_builds` and `rt_tlas_builds`. For the full city, `city_demo` reads `CITY_RT=0` to turn all of it off and `CITY_RT_SHADOWS`, `CITY_RT_AO` and `CITY_RT_REFL` to switch each effect, as its `demo_rt()` function shows. The headless capture for a normal example uses the plugin the [golden screenshot tests](/blog/deterministic-simulation-and-golden-screenshot-tests/) share.

![Traced sun shadows only: contact and thin-object shadows from the same sun in the wet street scene](/img/blog/2026-12-06-ray-tracing-4.webp)

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the renderer at work, and the [SpaceCorps blog](https://play.spacecorps.tech/blog/) follows the game that drives these features. For the theory, [ray tracing on Wikipedia](https://en.wikipedia.org/wiki/Ray_tracing_(graphics)) is a fair start, and the [Vulkan site](https://vulkan.org) is where the ray query extension family lives.

## Questions developers ask

### Does ray tracing change anything if my GPU cannot do it?

No. The `RayTracing` field is ignored and the existing paths run as authored: `Ssr`, `Ssao` and the directional shadow map. With the default settings every device renders pixel-identical to before.

### Can I use it in a browser build?

No. The feature is never requested on the web paths, so a web build always takes the fallback. See [every example now runs in your browser](/blog/examples-run-in-your-browser/) for what the web build does cover.

### What is not done yet?

The guide lists textured hit shading, temporal accumulation and a global illumination bounce, TLAS partial updates, BLAS compaction and tracing of `InstancedMesh` buffers. Reflections are accumulated over time; shadows and AO are not yet, so they rely on 1 to 8 rays per pixel and the spatial blur.

## Try it

Space3d is open source. Read [`rt_effects.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-render/examples/rt_effects.rs), the [ray tracing guide](/docs/graphics/ray-tracing/) and the [graphics overview](/docs/graphics/), and open an issue on [GitHub](https://github.com/SpaceCorps/Space3d) if your adapter reports `ray tracing: false` when it should not.
