// Interior mapping. Trace the view ray inside a room one bay wide and one
// floor high. Only the atlas emission changes, leaving the glass reflection,
// mullions and lowered blinds in the forward pass intact.
fn fragment_hook(in: VsOut, color: vec4<f32>) -> vec4<f32> {
    let light = s3d_sample_emissive(in.uv, in.layer).rgb * material.emissive.rgb;
    let eye = view.camera_pos.xyz - in.world_pos;
    let n = normalize(in.normal);
    let tangent = vec3<f32>(n.z, 0.0, -n.x);
    let cell_uv = in.uv * vec2<f32>(8.0, 16.0);
    let uv = fract(cell_uv);
    // Use the centre of the physical bay as a stable seed, including across
    // repeats of the atlas. v increases down the building.
    let centre = in.world_pos - 3.6 * (tangent * (uv.x - 0.5) - vec3<f32>(0.0, uv.y - 0.5, 0.0));
    let key = floor(centre * 2.0 + vec3<f32>(0.5));
    let seed = fract(dot(key, vec3<f32>(0.1031, 0.3373, 0.2179)));
    let ray = vec3<f32>(-dot(eye, tangent), eye.y, max(dot(eye, n), 0.001));
    let side = select(uv, 1.0 - uv, ray.xy > vec2<f32>(0.0));
    let t = side / max(abs(ray.xy), vec2<f32>(0.001));
    let back = (0.68 + seed * 0.56) / ray.z;
    let hit = min(back, min(t.x, t.y));
    let p = vec3<f32>(uv, 0.0) + ray * hit;
    let ceiling = t.y < min(t.x, back) && ray.y < 0.0;
    let strip = (1.0 - smoothstep(0.018, 0.055, abs(p.z - 0.42)))
        * (1.0 - smoothstep(0.23, 0.28, abs(p.x - 0.5)));
    let wall = select(0.48, 0.98, back <= min(t.x, t.y));
    let surface = select(wall, 0.64 + 3.5 * strip, ceiling);
    // The projected sill, cabinets and a partition are behind the pane.
    let at_desk = uv + ray.xy * min(hit, 0.32 / ray.z);
    let desk = smoothstep(0.65, 0.68, at_desk.y) * (1.0 - smoothstep(0.19, 0.22, abs(at_desk.x - seed)));
    let jamb = smoothstep(0.01, 0.09, abs(at_desk.x - 0.15 - seed * 0.7));
    let room = surface * (1.12 - 0.65 * p.y) * (1.0 - 0.86 * desk) * (0.34 + 0.66 * jamb);
    // Fade fine detail before rooms become subpixel.
    let detail = 1.0 - smoothstep(55.0, 175.0, length(eye));
    let gain = mix(0.72, room, detail) * (0.45 + 1.25 * seed);
    return vec4<f32>(max(color.rgb - light, vec3<f32>(0.0)) + light * gain, color.a);
}
