// Burj Khalifa: steel fins floodlit from each step, few warm windows, dark plant floors, and a
// light show that runs up the facade while the fountain plays.
// Vertex color: r the step's top, g its foot (both km), b its place in the spiral.

fn vertex_hook(v: VertexInput, inst: InstanceInput, out: VsOut) -> VsOut {
    return dubai_waver(out);
}

fn fragment_hook(in: VsOut, color: vec4<f32>) -> vec4<f32> {
    let top = in.color.r * 1000.0;
    let foot = in.color.g * 1000.0;
    let p = in.uv / vec2<f32>(1.45, 3.7);
    // Before the first return: browsers allow derivatives in uniform control flow only.
    let width = fwidth(p);
    if (abs(in.normal.y) > 0.5) {
        return vec4<f32>(0.10, 0.085, 0.06, 1.0);
    }
    let y = in.uv.y;
    let cell = floor(p);
    let f = p - cell;
    let detail = 1.0 - smoothstep(0.4, 1.2, max(width.x, width.y));
    // Fins: a bright edge every bay.
    let fin = mix(0.30, smoothstep(0.30, 0.10, abs(f.x - 0.5)), 1.0 - smoothstep(0.35, 0.9, width.x));
    // Floodlights at the foot of every step and a softer wash from above.
    let rise = max(y - foot, 0.0);
    let flood = 0.10 + 0.95 * exp(-rise / 26.0) + 0.45 * exp(-max(top - y, 0.0) / 9.0);
    let steel = vec3<f32>(0.80, 0.86, 1.0);
    var c = steel * flood * (0.10 + 0.55 * fin) * 0.62;
    // Apartments and offices.
    let h = dubai_hash(cell + in.color.b * 731.0);
    let window = step(0.80, h) * smoothstep(0.12, 0.2, f.y) * smoothstep(0.12, 0.2, 1.0 - f.y) * (1.0 - fin);
    c += vec3<f32>(1.0, 0.66, 0.34) * mix(0.05, window * 1.15, detail) * 0.8;
    // The plant floors, about every thirty storeys.
    let plant = 0.12 + 0.88 * smoothstep(4.0, 6.0, abs(fract(y / 118.0 + 0.32) - 0.5) * 118.0);
    // The show: bands of color climbing the tower.
    let t = view.globals.x;
    let band = pow(0.5 + 0.5 * sin(y * 0.022 - t * 1.4), 6.0);
    let hue = 0.5 + 0.5 * cos(vec3<f32>(0.0, 2.1, 4.2) + t * 0.13 + y * 0.002);
    c += hue * band * view.globals.y * (0.12 + 0.55 * fin);
    return vec4<f32>(c * plant, 1.0);
}
