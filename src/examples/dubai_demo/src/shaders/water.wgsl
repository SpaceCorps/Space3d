// The lake's surface: see-through where one looks along it (the mirrored city shows as its
// reflection), dark and deep where one looks down, with glints from the fountain.

fn fragment_hook(in: VsOut, color: vec4<f32>) -> vec4<f32> {
    let p = in.world_pos.xz;
    let eye = view.camera_pos.xyz - in.world_pos;
    let away = length(eye);
    let up = eye.y / away;
    let r = dubai_ripple(p) * 0.5 + dubai_noise(p * 0.9 + view.globals.x * 0.7) - 0.5;
    let calm = 1.0 - smoothstep(150.0, 700.0, away);
    let tilt = clamp(up + r * 0.10 * calm, 0.0, 1.0);
    let mirror = 0.22 + 0.66 * pow(1.0 - tilt, 2.5);
    var c = vec3<f32>(0.002, 0.009, 0.013);
    // The lit fountain colors the water around it.
    let d = length((p - vec2<f32>(0.0, 262.0)) / vec2<f32>(150.0, 62.0));
    let glow = exp(-d * d * 1.6) * view.globals.y;
    c += vec3<f32>(0.16, 0.125, 0.085) * glow * (0.7 + 0.3 * smoothstep(-0.4, 0.8, r));
    return vec4<f32>(c, 1.0 - mirror * (1.0 - 0.2 * glow));
}
