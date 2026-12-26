//! WGSL hooks into the engine's forward shader. `view.globals` is the game's clock: x seconds,
//! y wind strength.

/// Leaves that move in the wind and glow when the sun is behind them. The sway is worked out
/// from where a vertex sits in its plant (`STIFF` per material), because vertex alpha belongs
/// to the cut-out: the shadow pass reads it.
pub fn foliage(sway: f32, flutter: f32, glow: f32) -> String {
    format!(
        r#"
const MY_SWAY: f32 = {sway:?};
const MY_FLUTTER: f32 = {flutter:?};
const MY_GLOW: f32 = {glow:?};

fn vertex_hook(v: VertexInput, inst: InstanceInput, out: VsOut) -> VsOut {{
    var o = out;
    let t = view.globals.x;
    let wind = view.globals.y;
    let p = o.world_pos;
    // Farther from the root bends more.
    let reach = clamp((abs(v.position.y) + length(v.position.xz)) * MY_SWAY, 0.0, 1.0);
    // Gusts roll across the forest.
    let gust = 0.65 + 0.35 * sin(t * 0.37 + p.x * 0.045 + p.z * 0.031);
    let slow = sin(t * 1.1 + p.x * 0.11 + p.z * 0.17) + 0.5 * sin(t * 1.93 + p.z * 0.23);
    let quick = sin(t * 5.3 + p.x * 2.1 + p.y * 1.7) * sin(t * 4.1 + p.z * 1.9);
    let move_ = vec3<f32>(slow * 0.11, quick * 0.025, slow * 0.07) * reach
        + vec3<f32>(quick, quick * 0.7, -quick) * MY_FLUTTER * reach;
    o.world_pos = p + move_ * wind * gust;
    // Brush small leaves away from the player, keeping the roots planted.
    if (MY_SWAY > 0.4) {{
        let d = p.xz - view.camera_pos.xz;
        let push = (1.0 - smoothstep(0.12, 0.91, length(d))) * smoothstep(0.0, 0.75, v.position.y);
        o.world_pos += vec3<f32>(d.x, -0.28, d.y) * push;
    }}
    o.clip = view.view_proj * vec4<f32>(o.world_pos, 1.0);
    return o;
}}

fn fragment_hook(in: VsOut, color: vec4<f32>) -> vec4<f32> {{
    if (view.counts.x == 0u) {{
        return color;
    }}
    let sun = view.dir_lights[0];
    let l = -sun.direction.xyz;
    let to_eye = normalize(view.camera_pos.xyz - in.world_pos);
    let tex = sample_base(in.uv, in.layer).rgb;
    let albedo = tex * in.color.rgb * material.base_color.rgb;
    // Looking toward the sun through a leaf.
    let through = pow(max(dot(-to_eye, l), 0.0), 3.0);
    let lit = s3d_shadow_factor(in.world_pos, l, l);
    // Broad leaves transmit most when the light crosses the blade. Keep edge-on
    // leaves dark, and tint the transmitted light warmer than the shaded face.
    let n = normalize(in.normal);
    let incidence = abs(dot(n, l));
    // Thick veins and woody stems transmit less sunlight. Chlorophyll
    // passes yellow-green light most efficiently through the thin blades.
    let thickness = smoothstep(0.025,0.19,tex.g);
    let transmission=mix(0.42,1.45,thickness);
    let scatter = transmission * albedo * vec3<f32>(1.65, 1.38, 0.52) * sun.color.rgb
        * (0.08 + 1.35 * through) * lit * MY_GLOW * (0.35 + 0.65 * incidence);
    // A card can reflect the sun across dozens of blades at once. Limit
    // this broad glint to a diffuse response plus a soft waxy highlight.
    let diffuse = albedo * sun.color.rgb * incidence;
    let excess = max(color.rgb - diffuse, vec3<f32>(0.0));
    let peak = max(excess.r, max(excess.g, excess.b));
    let reflected = min(color.rgb, diffuse) + excess / (1.0 + 1.8 * peak);
    // Cool the waxy rim at glancing angles and break up the uniform
    // colour at the tips where the leaf thins.
    let rim=pow(1.0-clamp(abs(dot(n,to_eye)),0.0,1.0),4.0);
    let sheen = rim * albedo * vec3<f32>(0.26,0.57,0.39) * lit * thickness;
    return vec4<f32>(reflected * vec3<f32>(0.81, 1.0, 1.04) + scatter * 0.72 + sheen, color.a);
}}
"#
    )
}

/// The ground and the rocks: broad patches of tone so the tiling does not show, and a damp,
/// darker band down by the water.
pub const GROUND: &str = r#"
fn my_hash(p: vec2<f32>) -> f32 {
    var q = fract(p * vec2<f32>(123.34, 456.21));
    q += dot(q, q + vec2<f32>(45.32));
    return fract(q.x * q.y);
}

fn my_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (vec2<f32>(3.0) - 2.0 * f);
    return mix(
        mix(my_hash(i), my_hash(i + vec2<f32>(1.0, 0.0)), u.x),
        mix(my_hash(i + vec2<f32>(0.0, 1.0)), my_hash(i + vec2<f32>(1.0, 1.0)), u.x),
        u.y,
    );
}

fn fragment_hook(in: VsOut, color: vec4<f32>) -> vec4<f32> {
    let p = in.world_pos.xz;
    let broad = my_noise(p * 0.11) * 0.6 + my_noise(p * 0.47) * 0.4;
    let mottling = my_noise(p * 1.6) * 0.65 + my_noise(p * 5.3) * 0.35;
    var c = color.rgb * (0.42 + 0.68 * broad + 0.46 * mottling);
    c = mix(c, c * vec3<f32>(0.85, 1.12, 0.7), smoothstep(0.55, 0.8, my_noise(p * 0.19 + vec2<f32>(17.0))));
    let wet = 1.0 - smoothstep(-0.6, -0.15, in.world_pos.y);
    c *= 1.0 - 0.45 * wet;
    // A broken water film collects in shallow, level patches. Use the same
    // canopy probe as the stream so reflections follow the player's view.
    let pool = smoothstep(0.56, 0.625, 0.56 * broad + 0.44 * mottling)
        * smoothstep(0.98, 1.0, in.normal.y);
    let eye = normalize(view.camera_pos.xyz - in.world_pos);
    let ripple = vec2<f32>(mottling - 0.5, my_noise(p * 7.7) - 0.5) * 0.055;
    let n = normalize(vec3<f32>(ripple.x, 1.0, ripple.y));
    let reflection = textureSampleLevel(s3d_env_specular, s3d_env_sampler,
        view.env_rotation * reflect(-eye,n), 0.65).rgb * view.env_params.y;
    let fresnel = 0.025 + 0.59 * pow(1.0 - clamp(dot(eye,n),0.0,1.0),5.0);
    c = mix(c, c * 0.38 + reflection * vec3<f32>(0.87, 0.92, 1.05) * fresnel, pool);
    return vec4<f32>(c, color.a);
}
"#;

/// The stream: ripples drift with the current, and the surface turns into a mirror of the sky
/// at grazing angles.
pub const WATER: &str = r#"
fn vertex_hook(v: VertexInput, inst: InstanceInput, out: VsOut) -> VsOut {
    var o = out;
    let t = view.globals.x;
    o.uv = o.uv + vec2<f32>(t * 0.055, sin(t * 0.31) * 0.02 + t * 0.012);
    return o;
}

fn fragment_hook(in: VsOut, color: vec4<f32>) -> vec4<f32> {
    let to_eye = normalize(view.camera_pos.xyz - in.world_pos);
    let facing = clamp(to_eye.y, 0.0, 1.0);
    let deep = vec3<f32>(0.006, 0.016, 0.009);
    // Looking down one sees into the dark water; along it, the reflection stays.
    let c = mix(color.rgb, color.rgb * 0.55 + deep, facing);
    return vec4<f32>(c, color.a);
}
"#;

/// The crystal and the glowing things breathe.
pub const PULSE: &str = r#"
fn fragment_hook(in: VsOut, color: vec4<f32>) -> vec4<f32> {
    let t = view.globals.x;
    let k = 0.8 + 0.2 * sin(t * 1.7 + in.world_pos.x * 3.1 + in.world_pos.z * 2.3);
    return vec4<f32>(color.rgb * k, color.a);
}
"#;
