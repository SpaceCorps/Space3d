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
* Tables for hit shading (storage buffers, rewritten with the TLAS): per instance the arena
  placement and a material index, per distinct material the constant base colour, emissive,
  metallic, roughness, unlit and blended flags. Instance mask 1 opaque, 2 blended (shadow and AO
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
* **AO** replaces the SSAO march: cosine-weighted rays of length `radius`, closest hit gives a
  squared-distance falloff, written into the AO target at full resolution and blurred and applied
  by the existing AO passes.
* **Shadows** are a screen-space resolve. When active the G-buffer pass writes a second target
  (`PassKind::GBufferSun`, `fs_gbuffer_sun`): the sun's lit radiance computed with the forward
  shader's own BRDF (rgb) and the shadow map's visibility (a). A shadow pass traces `rays` cone
  rays toward the sun disc, a depth-aware blur removes noise, and the apply pass adds
  `sun.rgb * (traced - sun.a)`: the traced visibility replaces the shadow map's exactly where they
  differ. Opaque surfaces only (blended surfaces are not in the G-buffer).

No temporal accumulation yet: noise is handled by 1 to 8 rays per pixel and the spatial blur.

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
