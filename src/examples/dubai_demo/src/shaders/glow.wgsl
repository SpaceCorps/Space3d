// Lamps, crowns and beacons: the vertex color is the light, coded as sqrt(light / 10) to fit
// 8 bits. Red ones blink slowly.

fn vertex_hook(v: VertexInput, inst: InstanceInput, out: VsOut) -> VsOut {
    return dubai_waver(out);
}

fn fragment_hook(in: VsOut, color: vec4<f32>) -> vec4<f32> {
    let red = step(0.9, in.color.r);
    let blink = 0.25 + 0.75 * smoothstep(0.2, 0.8, 0.5 + 0.5 * sin(view.globals.x * 2.2 + in.world_pos.x * 0.01));
    return vec4<f32>(in.color.rgb * in.color.rgb * 10.0 * mix(1.0, blink, red), 1.0);
}
