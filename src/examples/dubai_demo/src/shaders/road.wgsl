// Roads and their traffic. UV: metres across from the middle and along. Vertex color: r the half
// width (100 m), g how busy, b the direction of +V (turns). Cars are drawn here, not simulated.

fn fragment_hook(in: VsOut, color: vec4<f32>) -> vec4<f32> {
    let half = in.color.r * 100.0;
    let u = in.uv.x;
    let v = in.uv.y;
    let across = abs(u);
    let pixel = max(fwidth(u), fwidth(v));
    var c = vec3<f32>(0.016, 0.0155, 0.017);
    // Lamp light from both kerbs.
    let l = (fract(v / 34.0) - 0.5) * 34.0;
    let k = half - across;
    c += vec3<f32>(1.0, 0.62, 0.30) * (0.025 + 0.15 * exp(-(l * l + k * k) / 80.0));
    // Lane lines, and the reserve in the middle.
    let lane_width = 3.6;
    let lane = (across - 1.4) / lane_width;
    let wu = max(fwidth(lane), 0.001);
    let line = (1.0 - smoothstep(0.03, 0.03 + wu, abs(fract(lane + 0.5) - 0.5))) * step(0.4, fract(v / 9.0));
    c += vec3<f32>(0.14) * line * (1.0 - smoothstep(0.1, 0.4, wu));
    // Cars: right-hand traffic, faster toward the middle.
    let index = floor(lane);
    let way = select(-1.0, 1.0, u > 0.0);
    if (index >= 0.0 && (index + 1.0) * lane_width + 1.4 < half) {
        let speed = (27.0 - 2.2 * index) * (0.45 + 0.55 * in.color.g);
        let gap = 30.0;
        let s = (v * way + view.globals.x * speed) / gap + index * 0.37;
        let h = dubai_hash(vec2<f32>(floor(s), index * way * 7.0 + 3.0));
        if (h < 0.35 + 0.45 * in.color.g) {
            let car = (fract(s) - 0.3 - 0.4 * fract(h * 17.0)) * gap;
            let side = (fract(lane) - 0.5) * lane_width;
            // Two lamps close by; one blob, never smaller than a pixel, from far away.
            let lamp = abs(side) - 0.7;
            let near = exp(-lamp * lamp * 9.0 - car * car * 1.4);
            let size = 0.8 + pixel * pixel * 0.35;
            let far = exp(-(side * side * 0.8 + car * car * 0.25) / size) * min(1.0, 2.2 / size + 0.25);
            let lights = mix(near, far, smoothstep(0.15, 0.6, pixel));
            // Seen from ahead a car is white, from behind red.
            let turn = in.color.b * 6.2831853;
            let heading = -way * vec2<f32>(cos(turn), sin(turn));
            let toward = step(0.0, dot(heading, view.camera_pos.xz - in.world_pos.xz));
            let beam = exp(-side * side * 0.4 + min(car, 0.0) * 0.14) * step(car, 0.0);
            c += mix(vec3<f32>(3.6, 0.26, 0.12), vec3<f32>(4.4, 3.9, 3.1), toward) * lights;
            c += vec3<f32>(1.0, 0.9, 0.75) * beam * mix(0.05, 0.12, toward);
        }
    }
    return vec4<f32>(c, 1.0);
}
