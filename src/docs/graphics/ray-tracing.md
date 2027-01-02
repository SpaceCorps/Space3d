# Hardware ray tracing

Opt-in, per camera, with the screen-space effects as an automatic and lossless fallback. The
public surface is in `ray-tracing-api.md`; this page says how it works and what it costs.

## Support

* wgpu 30 `Features::EXPERIMENTAL_RAY_QUERY` (ray queries in shaders, acceleration structures
  built on the GPU). Requested at device creation when the adapter has it and the backend is not
  GL, never on wasm. `SPACE3D_RT=0` (also `off`, `false`, `no`) forces it off. The feature is
  experimental in wgpu: the renderer passes wgpu's `ExperimentalFeatures` token.
* `GraphicsCaps::ray_tracing`, `rt_max_instances`; `FrameSettings::downlevel` float-target or
  read-only-depth masking turns it off like the effects it feeds.
* Needs the same preconditions as the city effects: Hdr mode, a camera with `PostProcess`, scene
  depth, and (reflections, shadows) read-only depth for the G-buffer pass.

## Scene (`src/rt.rs`)

* **BLAS**: one per mesh of the mesh arena, built from the arena's vertex/index buffers in place
  (`first_vertex`, `first_index`), opaque geometry flag, `PREFER_FAST_TRACE`. Rebuilt only when
  the mesh's placement or upload epoch (`MeshEntry::epoch`) changes. Not compacted: wgpu 30
  compaction needs a readback round trip per BLAS and city meshes are small.
* **TLAS**: over the ECS instances (`Mesh3d` + `Material` + `GlobalTransform`, not `Hidden`,
  uploaded meshes). Rebuilt only when a 64-bit hash of (mesh, epoch, material, transform) of the
  gathered list changes, so a static scene costs the gather and hash on the CPU and nothing on
  the GPU. Capacity grows by powers of two. Above `RayTracing::max_instances` (default 262144) or
  the device limit ray tracing is skipped with one warning and the fallback runs. Explicit
  instance buffers (`InstancedMesh`, the million-instance path) are not traced.
* Alpha-masked materials (`BlendMode::AlphaMask`) get instance mask 4: no ray sees them (the
  acceleration structure has no texture to test, they would be solid quads). Foliage cards
  therefore cast no traced shadow and no AO and are not reflected; the shadow map still shadows
  from them.
* Tables for hit shading (storage buffers): per instance the arena
  placement and a material index, per distinct material the constant base colour, emissive,
  metallic, roughness, reflectance, unlit and blended flags. Changes to values at
  the same material indices refresh the table without rebuilding the TLAS.
  Instance mask 1 opaque, 2 blended (shadow and AO
  rays see only opaque).
* The arena buffers get `BLAS_INPUT | STORAGE` usage only on devices with the feature.

## Passes

All are fragment passes in `ScreenFx` (module `screenfx.wgsl` + `rt.wgsl`, behind `enable
wgpu_ray_query;`), before bloom and exposure, GPU scopes `post.rt_shadow`, `post.rt_reflect`,
`post.rt_ao`, `post.rt_blur`.

* **Reflections** replace the SSR march: from the G-buffer normal and roughness a GGX
  half-vector sample gives the ray (mirror below roughness 0.02); a hit is shaded from the
  instance tables (sun with a shadow ray, point lights, environment diffuse and specular,
  emissive, vertex colour), a miss returns the environment. The contribution
  `weight * (hit - ibl_specular)` goes through SSR's depth-aware blur and apply passes, so
  reflected HDR emissives keep their value (plus `hdr_boost`) and bloom turns them into glare.
* **AO** replaces the SSAO march: cosine-weighted rays of length `radius` around the G-buffer's true
  normal (depth-derived only where there is none), back faces skipped, never below 0.08, closest hit gives a
  squared-distance falloff, written into the AO target at full resolution and blurred and applied
  by the existing AO passes. Both AO paths read indirect lighting from a separate attachment
  and remove its occluded fraction. Direct light and emission stay intact. The same passes
  run on cameras rendering to linear HDR textures.
* **Shadows** are a screen-space resolve. When active the G-buffer pass writes a second target
  (`PassKind::GBufferSun`, `fs_gbuffer_sun`): the sun's lit radiance computed with the forward
  shader's own BRDF (rgb) and the shadow map's visibility (a). A shadow pass traces `rays` cone
  rays toward the sun disc, a depth-aware blur removes noise, and the apply pass takes `min(traced, shadow map)` of the sun term only: `sun.rgb * (sun.a - vis)`
  is removed, never ambient, IBL or point lights, and at most `1 - min_light` of the pixel's colour.
  The traced shadow adds contact, thin and far-occluder shadow to the map's, softened by the cone
  (`sun_angle`) and the blur; beyond `range` and wherever the rays cannot see (alpha-masked foliage)
  the shadow map's shadow stays. Opaque surfaces only (blended surfaces are not in the G-buffer).

GPU timing scopes (`GpuTimings::scope_ms`): `gbuffer`, `post.rt_shadow`, `post.rt_reflect`,
`post.rt_accum`, `post.rt_ao`, `post.rt_blur` (BLAS/TLAS builds are encoder commands, not timed
passes: `RenderStats::rt_blas_builds` / `rt_tlas_builds` count them).

Reflections are accumulated over time (history reprojected with the previous view-projection,
clamped while the camera moves). No temporal accumulation yet for shadows and AO: noise is handled by 1 to 8 rays per pixel and the spatial blur.

## Tier matrix (`GraphicsQuality::post`)

| Tier | Shadows | Reflections | AO | Fallback |
|---|---|---|---|---|
| Low, Medium | off | off | off | SSAO (Medium) / nothing, shadow map |
| High | off | 1 ray, if authored | 1 ray, if authored | SSR/SSAO for what is off, shadow map |
| Ultra | rays <= 4 | samples <= 2 | rays <= 4 | none needed |
| any, no ray tracing | off | SSR as authored | SSAO as authored | shadow map |

## Not done yet

Textured hit shading (binding arrays), temporal accumulation and a GI bounce, TLAS partial
updates, BLAS compaction, tracing of `InstancedMesh` buffers.

## Reflected light visibility

With `RtReflections::hit_shadows` enabled, reflected surfaces test visibility to
the sun and each contributing point light. Local rays stop before the lamp and
skip lights outside the radius or behind the normal. Disable hit shadows to
save those secondary queries. The effect settings, GPU table layouts and WGSL
live in `space3d-rt`. Renderer imports are unchanged.

For optional NVIDIA upscaling see [DLSS Super Resolution](dlss.md).
