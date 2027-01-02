// Space3d hardware ray-traced effects (docs/graphics/ray-tracing.md): reflections, ambient
// occlusion and the sun shadow, as fragment passes over the scene depth and the G-buffer-lite.
// Concatenated after screenfx.wgsl (same module, same `Fx` parameters, same helper functions)
// behind `enable wgpu_ray_query;`, and only on devices with `Features::EXPERIMENTAL_RAY_QUERY`.
// Group 2 extends screenfx's bindings 0..5 with the scene's acceleration structure and tables.

@group(0) @binding(2) var rt_env_irradiance: texture_cube<f32>;

@group(2) @binding(6) var rt_tlas: acceleration_structure;

// Matches `GpuRtInstance` / `GpuRtMaterial` (rt.rs).
struct RtInstance {
    vertex_base: u32,       // arena vertex index of the mesh's first vertex
    first_index: u32,       // arena index-buffer position of its first index
    material: u32,
    flags: u32,
}

struct RtMaterial {
    base: vec4<f32>,        // w: normalized dielectric reflectance
    emissive: vec4<f32>,    // w: unlit
    params: vec4<f32>,      // x metallic, y roughness, z blended
}

@group(2) @binding(7) var<storage, read> rt_instances: array<RtInstance>;
@group(2) @binding(8) var<storage, read> rt_materials: array<RtMaterial>;
// The mesh arena: 9 words per vertex (position, normal, uv, sRGB color) and 1 per index.
@group(2) @binding(9) var<storage, read> rt_vertices: array<u32>;
@group(2) @binding(10) var<storage, read> rt_indices: array<u32>;

const RT_MASK_OPAQUE: u32 = 1u;
// Reflection rays see opaque and blended instances, not alpha-masked cards (no texture to test).
const RT_MASK_ALL: u32 = 3u;
const RT_MAX_RADIANCE: f32 = 64.0;

// ------------------------------------------------------------------------------------------
// Sampling.
// ------------------------------------------------------------------------------------------

// Two well-spread numbers per (pixel, sample): the R2 sequence rotated per pixel (Cranley-
// Patterson) and per frame.
fn rt_rand2(frag: vec2<f32>, i: u32) -> vec2<f32> {
    let seed = fx.rt_refl2.w;
    let g = vec2<f32>(0.7548776662466927, 0.5698402909980532);
    let rot = vec2<f32>(fx_ign(frag + vec2<f32>(seed * 13.7, 0.0)), fx_ign(frag.yx + vec2<f32>(5.588238, seed * 7.3)));
    return fract(g * f32(i + 1u) + rot);
}

fn rt_basis(n: vec3<f32>) -> mat3x3<f32> {
    let s = select(-1.0, 1.0, n.z >= 0.0);
    let a = -1.0 / (s + n.z);
    let b = n.x * n.y * a;
    let t = vec3<f32>(1.0 + s * n.x * n.x * a, s * b, -s * n.x);
    let bt = vec3<f32>(b, s + n.y * n.y * a, -n.y);
    return mat3x3<f32>(t, bt, n);
}

fn rt_cosine_hemisphere(u: vec2<f32>) -> vec3<f32> {
    let r = sqrt(u.x);
    let phi = 6.283185307179586 * u.y;
    return vec3<f32>(r * cos(phi), r * sin(phi), sqrt(max(1.0 - u.x, 0.0)));
}

// ------------------------------------------------------------------------------------------
// Tracing.
// ------------------------------------------------------------------------------------------

struct RtHit {
    hit: bool,
    t: f32,
    instance: u32,
    primitive: u32,
    bary: vec2<f32>,
    w2o: mat4x3<f32>,
}

fn rt_trace(origin: vec3<f32>, dir: vec3<f32>, tmin: f32, tmax: f32, mask: u32, flags: u32) -> RtHit {
    var rq: ray_query;
    rayQueryInitialize(&rq, rt_tlas, RayDesc(flags, mask, tmin, tmax, origin, dir));
    loop {
        if (!rayQueryProceed(&rq)) {
            break;
        }
    }
    let i = rayQueryGetCommittedIntersection(&rq);
    var h: RtHit;
    h.hit = i.kind != RAY_QUERY_INTERSECTION_NONE;
    h.t = i.t;
    h.instance = i.instance_custom_data;
    h.primitive = i.primitive_index;
    h.bary = i.barycentrics;
    h.w2o = i.world_to_object;
    return h;
}

// Any opaque occluder along the ray (shadow and AO queries).
fn rt_occluded(origin: vec3<f32>, dir: vec3<f32>, tmax: f32) -> bool {
    var rq: ray_query;
    rayQueryInitialize(&rq, rt_tlas, RayDesc(RAY_FLAG_TERMINATE_ON_FIRST_HIT, RT_MASK_OPAQUE, 0.0, tmax, origin, dir));
    loop {
        if (!rayQueryProceed(&rq)) {
            break;
        }
    }
    return rayQueryGetCommittedIntersection(&rq).kind != RAY_QUERY_INTERSECTION_NONE;
}

fn rt_srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

fn rt_vertex_normal(v: u32) -> vec3<f32> {
    let w = v * 9u;
    return vec3<f32>(bitcast<f32>(rt_vertices[w + 3u]), bitcast<f32>(rt_vertices[w + 4u]), bitcast<f32>(rt_vertices[w + 5u]));
}

fn rt_vertex_color(v: u32) -> vec3<f32> {
    return rt_srgb_to_linear(unpack4x8unorm(rt_vertices[v * 9u + 8u]).rgb);
}

// Blinn-Phong with Schlick Fresnel, the forward shader's default `brdf` (scaled by pi: a white
// Lambert surface facing the light reflects the light's color).
fn rt_brdf(base: vec3<f32>, f0: vec3<f32>, metallic: f32, roughness: f32, n: vec3<f32>, v: vec3<f32>, l: vec3<f32>) -> vec3<f32> {
    let ndl = max(dot(n, l), 0.0);
    if (ndl <= 0.0) {
        return vec3<f32>(0.0);
    }
    let h = normalize(l + v);
    let ndh = max(dot(n, h), 0.0);
    let vdh = max(dot(v, h), 0.0);
    let r = clamp(roughness, 0.02, 1.0);
    let shininess = exp2(12.0 * (1.0 - r) + 1.0);
    let f = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - vdh, 5.0);
    let spec = f * pow(ndh, shininess) * (shininess + 8.0) / 8.0;
    let kd = (vec3<f32>(1.0) - f) * (1.0 - metallic);
    return (kd * base + spec) * ndl;
}

fn rt_env_specular(dir: vec3<f32>, roughness: f32) -> vec3<f32> {
    if (view.env_params.w < 0.5) {
        return vec3<f32>(0.0);
    }
    return textureSampleLevel(fx_env_specular, fx_env_sampler, view.env_rotation * dir, roughness * view.env_params.z).rgb * view.env_params.y;
}

// Radiance leaving a surface hit by a ray: sun (with a shadow ray), point lights, the
// environment's diffuse and specular, emissive. Per-material constants only (no textures).
fn rt_shade(h: RtHit, origin: vec3<f32>, dir: vec3<f32>) -> vec3<f32> {
    let inst = rt_instances[h.instance];
    let mat = rt_materials[inst.material];
    let base_i = inst.first_index + h.primitive * 3u;
    let i0 = inst.vertex_base + rt_indices[base_i];
    let i1 = inst.vertex_base + rt_indices[base_i + 1u];
    let i2 = inst.vertex_base + rt_indices[base_i + 2u];
    let b = vec3<f32>(1.0 - h.bary.x - h.bary.y, h.bary.x, h.bary.y);
    let col = rt_vertex_color(i0) * b.x + rt_vertex_color(i1) * b.y + rt_vertex_color(i2) * b.z;
    let albedo = mat.base.rgb * col;
    let emissive = mat.emissive.rgb;
    if (mat.emissive.w > 0.5) {
        return albedo + emissive;
    }
    let n_obj = rt_vertex_normal(i0) * b.x + rt_vertex_normal(i1) * b.y + rt_vertex_normal(i2) * b.z;
    // Normal matrix = transpose of the world-to-object linear part.
    let m = mat3x3<f32>(h.w2o[0], h.w2o[1], h.w2o[2]);
    var n = normalize(n_obj * m);
    if (dot(n, dir) > 0.0) {
        n = -n;
    }
    let pos = origin + dir * h.t;
    let v = -dir;
    let metallic = mat.params.x;
    let roughness = mat.params.y;
    let f0 = mix(vec3<f32>(0.16 * mat.base.w * mat.base.w), albedo, metallic);
    let eps = 0.002 * h.t + 0.01;
    var acc = view.ambient.rgb * albedo;
    if (view.counts.x > 0u) {
        let light = view.dir_lights[0];
        let l = -light.direction.xyz;
        let ndl = dot(n, l);
        if (ndl > 0.0) {
            var vis = 1.0;
            if (fx.rt_refl2.y > 0.5) {
                vis = select(1.0, 0.0, rt_occluded(pos + n * eps, l, 2000.0));
            }
            acc += rt_brdf(albedo, f0, metallic, roughness, n, v, l) * light.color.rgb * vis;
        }
    }
    for (var i = 0u; i < min(view.counts.y, 16u); i++) {
        let light = view.point_lights[i];
        let to_light = light.position_range.xyz - pos;
        let d = length(to_light);
        let range = light.position_range.w;
        let falloff = clamp(1.0 - pow(d / range, 4.0), 0.0, 1.0);
        let atten = falloff * falloff / (d * d + 1.0);
        if (atten <= 0.0 || dot(n, to_light) <= 0.0) {
            continue;
        }
        // Trace only to the lamp. Geometry behind it cannot shadow this hit.
        if (fx.rt_refl2.y > 0.5 && d > 2.0 * eps) {
            let segment = to_light - n * eps;
            let len = length(segment);
            if (rt_occluded(pos + n * eps, segment / len, len - eps)) {
                continue;
            }
        }
        acc += rt_brdf(albedo, f0, metallic, roughness, n, v, to_light / max(d, 1e-4)) * light.color.rgb * atten;
    }
    if (view.env_params.w > 0.5) {
        let irradiance = textureSampleLevel(rt_env_irradiance, fx_env_sampler, view.env_rotation * n, 0.0).rgb;
        let spec = rt_env_specular(reflect(dir, n), roughness) * f0;
        acc += albedo * (1.0 - metallic) * irradiance * view.env_params.x + spec;
    }
    return acc + emissive;
}

// Radiance seen along a ray: the shaded hit, or the sky.
fn rt_radiance(origin: vec3<f32>, dir: vec3<f32>, tmax: f32) -> vec3<f32> {
    let h = rt_trace(origin, dir, 0.0, tmax, RT_MASK_ALL, 0u);
    if (!h.hit) {
        return rt_env_specular(dir, 0.0);
    }
    return min(rt_shade(h, origin, dir), vec3<f32>(RT_MAX_RADIANCE));
}

// The pixel's world position (camera-relative offset added to the camera) and view direction.
struct RtPixel {
    valid: bool,
    pos: vec3<f32>,
    dir: vec3<f32>,
    dist: f32,
    view_pos: vec3<f32>,
}

fn rt_pixel(frag: vec2<f32>) -> RtPixel {
    var px: RtPixel;
    let suv = frag / fx_scene_size();
    let d = fx_depth(suv);
    px.valid = !fx_is_sky(d);
    if (!px.valid) {
        return px;
    }
    let p = fx_view_pos(suv, d);
    let rot = fx_view_rot();
    let off = transpose(rot) * p;
    px.view_pos = p;
    px.dist = length(p);
    px.dir = off / max(px.dist, 1e-6);
    px.pos = view.camera_pos.xyz + off;
    return px;
}

// ------------------------------------------------------------------------------------------
// Reflections: replaces fs_ssr (the same blur and apply passes follow).
// ------------------------------------------------------------------------------------------

fn rt_reflection(frag: vec2<f32>) -> vec3<f32> {
    let px = rt_pixel(frag);
    if (!px.valid) {
        return vec3<f32>(0.0);
    }
    let g = textureLoad(fx_gbuf, vec2<i32>(frag), 0);
    let f0 = g.a;
    let rough = g.b;
    let max_r = fx.rt_refl.z;
    let rough_fade = 1.0 - smoothstep(0.6 * max_r, max_r, rough);
    if (f0 <= 0.0 || rough_fade <= 0.0) {
        return vec3<f32>(0.0);
    }
    let n = fx_oct_decode(g.rg);
    let v = -px.dir;
    let ndv = clamp(dot(n, v), 1e-4, 1.0);
    let mirror = reflect(px.dir, n);
    let eps = 0.0015 * px.dist + 0.01;
    let origin = px.pos + n * eps;
    let samples = u32(fx.rt_refl.x);
    let tmax = fx.rt_refl.y;
    let basis = rt_basis(n);
    let alpha = max(rough * rough, 1e-3);
    var sum = vec3<f32>(0.0);
    for (var s = 0u; s < samples; s++) {
        var r = mirror;
        if (rough > 0.02) {
            // GGX half-vector sample around the normal.
            let u = rt_rand2(frag, s);
            let cos_t = sqrt((1.0 - u.x) / (1.0 + (alpha * alpha - 1.0) * u.x));
            let sin_t = sqrt(max(1.0 - cos_t * cos_t, 0.0));
            let phi = 6.283185307179586 * u.y;
            let hl = vec3<f32>(sin_t * cos(phi), sin_t * sin(phi), cos_t);
            let hw = basis * hl;
            let rr = reflect(px.dir, hw);
            r = select(mirror, rr, dot(rr, n) > 0.0);
        }
        // Fireflies: one very hot sample of a few would speckle the blurred result.
        sum += min(rt_radiance(origin, r, tmax), vec3<f32>(24.0));
    }
    var hit = sum / f32(samples);
    // Lamps and neon (above display white) reflect more strongly: the wet road's glare.
    let peak = max(hit.r, max(hit.g, hit.b));
    hit = hit * (1.0 + fx.rt_refl2.x * smoothstep(1.0, 4.0, peak));
    let ab = textureSampleLevel(fx_brdf_lut, fx_env_sampler, vec2<f32>(ndv, clamp(rough, 0.0, 1.0)), 0.0).rg;
    let spec_w = f0 * ab.x + ab.y;
    let env = rt_env_specular(mirror, rough);
    return rough_fade * fx.rt_refl.w * spec_w * (hit - env);
}

@fragment
fn fs_rt_refl(in: FullscreenOut) -> @location(0) vec4<f32> {
    return vec4<f32>(rt_reflection(in.pos.xy), 1.0);
}

// ------------------------------------------------------------------------------------------
// Ambient occlusion: replaces fs_ao (same target, same blur and apply passes).
// ------------------------------------------------------------------------------------------

@fragment
fn fs_rt_ao(in: FullscreenOut) -> @location(0) vec4<f32> {
    let frag = floor(in.pos.xy) + vec2<f32>(0.5);
    let px = rt_pixel(frag);
    if (!px.valid) {
        return vec4<f32>(1.0);
    }
    let suv = frag / fx_scene_size();
    // The true (normal-mapped) surface normal from the G-buffer; depth derivatives where there is
    // none (unlit pixels, no G-buffer pass).
    let g = textureLoad(fx_gbuf, vec2<i32>(frag), 0);
    var n: vec3<f32>;
    if (g.a > 0.0) {
        n = fx_oct_decode(g.rg);
    } else {
        n = normalize(transpose(fx_view_rot()) * fx_normal(suv, px.view_pos));
    }
    let rays = u32(fx.rt_ao.x);
    let radius = fx.rt_ao.y;
    let eps = 0.0015 * px.dist + 0.01;
    let origin = px.pos + n * eps;
    let basis = rt_basis(n);
    var vis = 0.0;
    for (var i = 0u; i < rays; i++) {
        let dir = basis * rt_cosine_hemisphere(rt_rand2(frag, i));
        // Back faces are skipped: an origin that ended up inside its own (closed) mesh sees the
        // inside of it, which must not read as occlusion.
        let h = rt_trace(origin, dir, 0.5 * eps, radius, RT_MASK_OPAQUE, RAY_FLAG_CULL_BACK_FACING);
        if (h.hit) {
            // Close hits occlude fully, distant ones fade (a smooth falloff to the radius).
            let x = clamp(h.t / radius, 0.0, 1.0);
            vis += x * x;
        } else {
            vis += 1.0;
        }
    }
    var ao = vis / f32(rays);
    let max_d = fx.ao_b.x;
    ao = mix(ao, 1.0, smoothstep(0.7 * max_d, max_d, px.dist));
    // Never pure black: a fully enclosed pixel keeps a sliver of its light.
    ao = max(ao, 0.08);
    return vec4<f32>(ao, ao, ao, 1.0);
}

// ------------------------------------------------------------------------------------------
// Sun shadow: the visibility of the shadow-casting (else the first) directional light, by
// cone-jittered shadow rays; written for the apply pass, which swaps it for the shadow map's.
// ------------------------------------------------------------------------------------------

@fragment
fn fs_rt_shadow(in: FullscreenOut) -> @location(0) vec4<f32> {
    let frag = floor(in.pos.xy) + vec2<f32>(0.5);
    let px = rt_pixel(frag);
    if (!px.valid || view.counts.x == 0u) {
        return vec4<f32>(1.0);
    }
    let sun = textureLoad(fx_sun, vec2<i32>(frag), 0);
    if (max(sun.r, max(sun.g, sun.b)) <= 0.0) {
        // Unlit by the sun (facing away, unlit material, no G-buffer): nothing to correct.
        return vec4<f32>(1.0);
    }
    let g = textureLoad(fx_gbuf, vec2<i32>(frag), 0);
    let n = fx_oct_decode(g.rg);
    let index = select(0u, min(view.shadow_info.y, 3u), view.shadow_info.x != 0u);
    let l = -view.dir_lights[index].direction.xyz;
    let rays = u32(fx.rt_shadow.x);
    let tan_half = fx.rt_shadow.y;
    let tmax = fx.rt_shadow.z;
    let eps = 0.0015 * px.dist + 0.01;
    let origin = px.pos + n * eps + l * eps;
    let basis = rt_basis(l);
    var lit = 0.0;
    for (var i = 0u; i < rays; i++) {
        let u = rt_rand2(frag, i);
        // A point of the sun disc (a cone around the light direction).
        let r = sqrt(u.x) * tan_half;
        let phi = 6.283185307179586 * u.y;
        let dir = normalize(l + basis[0] * (r * cos(phi)) + basis[1] * (r * sin(phi)));
        lit += select(1.0, 0.0, rt_occluded(origin, dir, tmax));
    }
    let vis = lit / f32(rays);
    return vec4<f32>(vis, vis, vis, 1.0);
}

// ------------------------------------------------------------------------------------------
// Temporal accumulation of the traced reflection (raw in `fx_refl`, last frame in `fx_hist`):
// the history is reprojected with the previous view-projection; while the camera moves it is
// clamped to the neighbourhood of the new samples (disocclusions and stale glare), while it
// stands still it is trusted, so a 1-2 sample image converges to a smooth one.
// ------------------------------------------------------------------------------------------

@fragment
fn fs_rt_accum(in: FullscreenOut) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.pos.xy);
    let dims = vec2<i32>(textureDimensions(fx_refl));
    let cur = textureLoad(fx_refl, px, 0).rgb;
    let p = rt_pixel(in.pos.xy);
    if (fx.rt_hist.x < 0.5 || !p.valid) {
        return vec4<f32>(cur, 1.0);
    }
    let clip = fx.rt_prev_vp * vec4<f32>(p.pos, 1.0);
    if (clip.w <= 1e-4) {
        return vec4<f32>(cur, 1.0);
    }
    let ndc = clip.xy / clip.w;
    let vuv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    if (any(vuv < vec2<f32>(0.0)) || any(vuv > vec2<f32>(1.0))) {
        return vec4<f32>(cur, 1.0);
    }
    let suv = (vuv * view.viewport.zw + view.viewport.xy) / fx_scene_size();
    var h = textureSampleLevel(fx_hist, fx_samp, suv, 0.0).rgb;
    if (fx.rt_hist.z > 0.5) {
        var lo = cur;
        var hi = cur;
        for (var y = -2; y <= 2; y++) {
            for (var x = -2; x <= 2; x++) {
                let q = clamp(px + vec2<i32>(x, y), vec2<i32>(0), dims - vec2<i32>(1));
                let c = textureLoad(fx_refl, q, 0).rgb;
                lo = min(lo, c);
                hi = max(hi, c);
            }
        }
        let pad = 0.05 * (hi - lo) + vec3<f32>(0.02);
        h = clamp(h, lo - pad, hi + pad);
    }
    return vec4<f32>(mix(h, cur, fx.rt_hist.y), 1.0);
}
