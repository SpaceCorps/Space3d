// One jet of the fountain: a unit quad (x −1..1, y 0..1) turned toward the camera around the
// jet's axis. The instance's Y axis is as long as the jet is high.

fn vertex_hook(v: VertexInput, inst: InstanceInput, out: VsOut) -> VsOut {
    var o = out;
    let model = instance_model(inst);
    let foot = model[3].xyz;
    let axis = model[1].xyz;
    let height = length(axis);
    let to_eye = view.camera_pos.xyz - foot;
    let side = normalize(cross(axis / max(height, 0.001), to_eye) + vec3<f32>(0.0001, 0.0, 0.0));
    // The water spreads as it rises.
    let y = v.position.y;
    let spread = 0.35 + (0.4 + height * 0.024) * y;
    let world = foot + axis * y + side * v.position.x * spread;
    o.world_pos = world;
    o.clip = view.view_proj * vec4<f32>(world, 1.0);
    o.custom = vec4<f32>(v.position.x, y, height, foot.x * 0.37 + foot.z * 0.71);
    return dubai_waver(o);
}

fn fragment_hook(in: VsOut, color: vec4<f32>) -> vec4<f32> {
    let x = in.custom.x;
    let y = in.custom.y;
    let height = in.custom.z;
    let t = view.globals.x;
    let body = 1.0 - x * x;
    // Drops flying up through the jet.
    let n = dubai_noise(vec2<f32>(x * 2.4 + in.custom.w, y * height * 0.30 - t * 9.0))
        * 0.6 + dubai_noise(vec2<f32>(x * 6.0 + in.custom.w, y * height * 0.8 - t * 15.0)) * 0.4;
    let crown = 1.0 - smoothstep(0.55 + 0.35 * n, 1.0, y);
    let core = mix(1.0, smoothstep(0.25, 0.8, n), 0.35 + 0.5 * y);
    // Lit from the nozzle.
    let light = 0.30 + 1.1 * exp(-y * height / 22.0);
    let shown = smoothstep(0.3, 2.0, height);
    let c = vec3<f32>(1.0, 0.86, 0.66) * body * body * crown * core * light * shown;
    return vec4<f32>(c * 0.85, 1.0);
}
