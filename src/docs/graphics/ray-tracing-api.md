# Hardware ray tracing API (shadows, reflections, AO) - public surface

Status: contract written first (branch `gfx/ray-tracing`); the implementation follows it exactly,
any deviation is listed at the end under "Changes". Long form: `src/docs/graphics/ray-tracing.md`.

Ray tracing is **opt-in and falls back losslessly**. It is a new field `rt: RayTracing` of the
camera's `PostProcess` (same place as `fog`, `ssao`, `ssr`). A camera whose `RayTracing` is at its
default (everything `enabled: false`) renders pixel-identical to before (spec D20), on every
device. On a device without hardware ray queries the field is ignored and the existing paths run
as authored: `Ssr`, `Ssao` and the directional shadow map.

```rust
use space3d_render::{PostProcess, RayTracing, RtAo, RtReflections, RtShadows, Ssao, Ssr, GraphicsQuality};

let post = PostProcess::default()
    .with_ssr(Ssr::on())                  // fallback when RT is unavailable or off
    .with_ssao(Ssao::on())                // fallback
    .with_ray_tracing(RayTracing::on());  // all three effects with defaults
```

## Capability

Hardware ray tracing needs `wgpu::Features::EXPERIMENTAL_RAY_QUERY` (Vulkan on Windows/Linux; a
DX12 device where wgpu offers it). The renderer asks for the feature when the adapter has it
(together with the `ExperimentalFeatures` token wgpu requires). It is never requested on the
GL/WebGL2/WebGPU-web paths. `SPACE3D_RT=0` in the environment forces it off at device creation
(the other value, unset or `1`, means "use it when available").

```rust
pub struct GraphicsCaps {
    // ... existing fields ...
    pub ray_tracing: bool,        // device granted EXPERIMENTAL_RAY_QUERY (false under SPACE3D_RT=0)
    pub rt_max_instances: u32,    // TLAS instance limit of the device (0 without RT)
}
// Renderer::graphics_caps().ray_tracing
```

`FrameSettings::downlevel` masks it like the other caps (`DownlevelOverride::NoRayTracing`
variant is not added: use `SPACE3D_RT=0` or leave `RayTracing` off). `RenderStats` gets
`rt_blas_builds`, `rt_tlas_builds`, `rt_instances`, `rt_passes` (all 0 when unused).

## Settings

```rust
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayTracing {
    pub enabled: bool,          // master switch, default false
    pub shadows: RtShadows,
    pub reflections: RtReflections,
    pub ao: RtAo,
    pub max_instances: u32,     // above this many ECS instances ray tracing is skipped (warned once), default 262_144
}
impl RayTracing {
    pub fn on() -> Self;                                // enabled, shadows + reflections + ao on with defaults
    pub fn with_shadows(self, s: RtShadows) -> Self;
    pub fn with_reflections(self, r: RtReflections) -> Self;
    pub fn with_ao(self, a: RtAo) -> Self;
    pub fn any(&self) -> bool;                          // enabled and at least one effect enabled
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RtShadows {      // ray-traced sun shadow (the first directional light of the view)
    pub enabled: bool,      // false
    pub rays: u32,          // 1..=8 shadow rays per pixel, cone-jittered, default 4
    pub sun_angle: f32,     // angular DIAMETER of the sun disc in degrees (penumbra size), default 2.0 (real sun 0.53)
    pub max_distance: f32,  // ray length in world units, default 2000
    pub strength: f32,      // 0..=1 how dark full shadow gets, default 1.0
    pub range: f32,         // fades back to the shadow map between 0.7x and 1x of this view distance, default 600
    pub min_light: f32,     // a shadow removes at most 1 - min_light of a pixel's colour (ambient never goes black), default 0.12
}
impl RtShadows { pub fn on() -> Self; pub fn with_rays(self, n: u32) -> Self; pub fn with_sun_angle(self, deg: f32) -> Self; }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RtReflections {  // replaces Ssr where active; hit shading with sun + shadow ray + sky/IBL + emissive
    pub enabled: bool,      // false
    pub samples: u32,       // 1..=4 rays per pixel, default 2
    pub max_distance: f32,  // default 400
    pub max_roughness: f32, // no reflection from rougher surfaces (fades from 0.6x), default 0.6
    pub intensity: f32,     // 0..=2, default 1
    pub hdr_boost: f32,     // extra gain of reflected radiance above display white (lamps, neon, headlights), default 1
    pub hit_shadows: bool,  // shadow ray at the hit point for the sun, default true
    pub denoise: u32,       // depth-aware blur taps each side, 0..=4, default 4
}
impl RtReflections { pub fn on() -> Self; pub fn with_samples(self, n: u32) -> Self; pub fn with_max_roughness(self, r: f32) -> Self; pub fn with_hdr_boost(self, b: f32) -> Self; pub fn with_distance(self, d: f32) -> Self; }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RtAo {           // replaces Ssao where active
    pub enabled: bool,      // false
    pub rays: u32,          // 1..=8 cosine-weighted rays per pixel, default 2
    pub radius: f32,        // world units, default 2.0
    pub intensity: f32,     // 0..=2, default 1.0
    pub power: f32,         // contrast exponent, default 1.5
    pub blur_radius: u32,   // bilateral blur taps each side, 0..=8, default 3
}
impl RtAo { pub fn on() -> Self; pub fn with_rays(self, n: u32) -> Self; pub fn with_radius(self, r: f32) -> Self; pub fn with_intensity(self, i: f32) -> Self; }
```

`PostProcess` gains `pub rt: RayTracing`, `with_ray_tracing(RayTracing)`, `without_ray_tracing()`.
`PostProcess::screen_effects()` also counts `rt.any()`.

## What it traces

* The scene is the ECS meshes (`Mesh3d` + `Material` + `GlobalTransform`, not `Hidden`); explicit
  `InstanceBuffers` (`InstancedMesh`) are **not** in the acceleration structure in this version.
  One BLAS per mesh of the mesh arena (rebuilt only when the mesh is uploaded or changed), one TLAS
  rebuilt only when the instance list or a transform changed (a static scene costs nothing).
* Alpha-blended materials are in the TLAS but invisible to shadow rays; they are seen by
  reflection rays. Model window glass as an opaque smooth dark metal (as for SSR) to make it a
  mirror, or give it `alpha_blend` to let it pass sun light.
* Hit shading uses per-material constants (base colour x vertex colour, metallic, roughness,
  emissive, unlit); **not** textures in this version (the reflected surface shows its constant
  colour). Sun (+ optional shadow ray), point lights, environment (IBL) diffuse and specular,
  emissive. Misses return the environment specular (sky).
* Reflections and AO need the same scene depth as the city effects (Hdr mode, camera with a
  `PostProcess`); reflections also need the G-buffer-lite (they enable it, like `Ssr`).
* Shadows are a screen-space resolve: with `rt.shadows` the sun's shadow-map term is replaced by
  traced rays for opaque pixels (see the long form for how).

## Order and interaction

Order in the post group, on linear HDR before bloom and exposure: RT shadows -> (SSR | RT
reflections) -> (SSAO | RT AO) -> fog. RT reflections supersede `Ssr` of the same camera, RT AO
supersedes `Ssao`, RT shadows supersede the shadow-map sun term; each only while the device
supports ray tracing, else the fallback runs.

## `GraphicsQuality` (`post` / `post_for`), lossless like the other fields

| Tier | RT shadows | RT reflections | RT AO |
|---|---|---|---|
| Low | forced off | forced off | forced off |
| Medium | forced off | forced off | forced off |
| High | forced off | on if authored, 1 sample, denoise kept | on if authored, 1 ray |
| Ultra | as authored (rays capped at 4) | as authored (samples capped at 2) | as authored (rays capped at 4) |

Forced off means the fallbacks run (Low/Medium: as before; High: SSR/SSAO/shadow map when RT is
off for that effect). A device without ray tracing behaves like the tier with all three forced off.

## Notes for the demo

* Keep `Ssr::on()` and `Ssao::on()` in the `PostProcess` as the fallback; RT overrides them.
* Make emissive lamps/neon/headlight materials HDR (`emissive` > 1); reflections keep them above
  display white so bloom gives the glare on wet roads. Wet asphalt: roughness 0.08..0.25 and
  `RtReflections::max_roughness >= 0.3`.
* `SPACE3D_RT=0` disables it for A/B captures; `RenderStats::rt_*` and `GpuTimings` scopes
  `post.rt_shadow`, `post.rt_reflect`, `post.rt_ao` report cost.
* Example: `cargo run -p space3d-render --example rt_effects -- out_dir [w h]`.
