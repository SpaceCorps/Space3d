// Office and apartment towers: a grid of windows from the wall's UVs (metres), some of them lit.
// Vertex color: rgb the facade, a the building's seed.

fn vertex_hook(v: VertexInput, inst: InstanceInput, out: VsOut) -> VsOut {
    return dubai_waver(out);
}

fn fragment_hook(in: VsOut, color: vec4<f32>) -> vec4<f32> {
    let seed = in.color.a;
    let p = in.uv / vec2<f32>(3.0 + 2.2 * fract(seed * 7.0), 3.9);
    let width = fwidth(p);
    if (abs(in.normal.y) > 0.5) {
        return vec4<f32>(color.rgb * 0.5 + vec3<f32>(0.006, 0.005, 0.005), 1.0);
    }
    let cell = floor(p);
    let f = p - cell;
    // Windows that get smaller than a pixel become their average instead of sparkling, along
    // each axis on its own (a wall seen edge-on keeps its floors).
    let detail = 1.0 - smoothstep(vec2<f32>(0.4), vec2<f32>(1.2), width);
    let soft = clamp(width, vec2<f32>(0.02), vec2<f32>(0.5));
    // Three kinds of facade: single windows, bands of glass, and tall bays.
    let kind = fract(seed * 29.0);
    let margin = vec2<f32>(select(0.16, 0.03, kind > 0.55), select(0.16, 0.04, kind > 0.8));
    var pane = smoothstep(margin - soft, margin + soft, f) * smoothstep(margin - soft, margin + soft, 1.0 - f);
    pane = mix(vec2<f32>(0.62), pane, detail);
    let busy = 0.07 + 0.30 * pow(fract(seed * 13.0), 1.5);
    let h = dubai_hash(cell + floor(seed * 977.0));
    // Whole floors stay lit in some offices.
    let row = dubai_hash(vec2<f32>(cell.y, floor(seed * 613.0)));
    let floor_lit = step(0.95, row) * 0.7;
    let single = max(step(1.0 - busy, h), floor_lit) * (0.25 + 1.0 * fract(h * 57.0) * fract(h * 57.0));
    let along = busy * (0.35 + 0.5 * row) + floor_lit * 0.4;
    let on = mix(mix(busy * 0.5, along, detail.y), single, detail.x * detail.y);
    let cool = step(0.72, fract(h * 31.0 + seed)) * detail.x;
    let light = mix(vec3<f32>(1.0, 0.62, 0.30), vec3<f32>(0.72, 0.86, 1.0), cool);
    // Street light washes the lowest floors.
    let height = abs(in.world_pos.y);
    let street = exp(-height / 16.0) * 0.30 + exp(-height / 70.0) * 0.03;
    let wash = in.color.rgb * vec3<f32>(1.0, 0.68, 0.38) * street;
    return vec4<f32>(color.rgb + light * on * pane.x * pane.y + wash, 1.0);
}
