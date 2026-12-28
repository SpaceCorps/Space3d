// The land: gardens and paving around the lake, side streets between the towers, and the lights
// of the districts out to the horizon. Vertex color: r the promenade's paving.

// A lamp-lit street every `every` metres, `half` wide: x the street, y its lamps. `w` is
// the size of a pixel across it.
fn dubai_street(at: f32, along: f32, every: f32, half: f32, w: f32) -> vec2<f32> {
    let d = abs(fract(at / every) - 0.5) * every;
    let body = 1.0 - smoothstep(half - w, half + w, d);
    let l = (fract(along / 27.0) - 0.5) * 27.0;
    return vec2<f32>(body, exp(-(l * l) / 60.0) * exp(-d * d / 90.0));
}

fn fragment_hook(in: VsOut, color: vec4<f32>) -> vec4<f32> {
    let p = in.world_pos.xz;
    // Before the first return: browsers allow derivatives in uniform control flow only.
    let pixel = fwidth(p);
    if (abs(in.normal.y) < 0.5) {
        return vec4<f32>(0.13, 0.082, 0.042, 1.0);
    }
    let warm = vec3<f32>(1.0, 0.60, 0.28);
    let grain = dubai_noise(p * 0.05) * 0.6 + dubai_noise(p * 0.4) * 0.4;
    var c = vec3<f32>(0.012, 0.010, 0.0085) * (0.5 + 0.9 * grain);
    let inside = 1.0 - smoothstep(0.98, 1.0, length((p - vec2<f32>(0.0, 120.0)) / vec2<f32>(390.0, 420.0)));
    // Inside the boulevard: lawns, and garden lamps that keep no grid.
    let q = p / 31.0;
    let at = floor(q);
    let jitter = vec2<f32>(dubai_hash(at), dubai_hash(at + 71.0)) * 0.6 + 0.2;
    let d = fract(q) - jitter;
    let lamp = exp(-dot(d, d) * 40.0) * step(0.45, dubai_hash(at + 19.0));
    let garden = vec3<f32>(0.0065, 0.0085, 0.0045) * (0.5 + grain) + mix(warm, vec3<f32>(0.8, 0.9, 0.4), 0.3) * lamp * 0.10;
    // Outside: side streets on the towers' grid.
    let across = dubai_street(p.x, p.y, 82.0, 5.0, pixel.x);
    let down = dubai_street(p.y, p.x, 82.0, 5.0, pixel.y);
    let street = warm * (max(across.x, down.x) * 0.030 + (across.y + down.y) * 0.11) * (0.35 + 0.65 * dubai_noise(p * 0.004));
    c = mix(c + street, garden, inside);
    // The promenade, paved in rings.
    let paving = in.color.r;
    c = mix(c, vec3<f32>(0.17, 0.115, 0.065) * (0.7 + 0.5 * dubai_noise(p * 0.22)), paving);
    // Beyond the towers: the low city as points of light, denser in some districts.
    let far = smoothstep(1300.0, 1800.0, length(p));
    if (far > 0.0) {
        let s = p / 34.0;
        let cell = floor(s);
        let w = max(max(pixel.x, pixel.y) / 34.0, 0.02);
        let h = dubai_hash(cell);
        let district = smoothstep(0.25, 0.75, dubai_noise(p * 0.0021 + 4.0));
        let point = step(0.6, h) * (1.0 - smoothstep(0.0, 0.10 + w, length(fract(s) - 0.3 - 0.4 * fract(h * 47.0))));
        let light = mix(point * 1.5, 0.05, smoothstep(0.35, 1.3, w)) * (0.12 + district);
        c = mix(c, c * 0.5, far);
        c += mix(warm, vec3<f32>(0.8, 0.9, 1.0), step(0.92, h)) * light * far;
    }
    return vec4<f32>(c, 1.0);
}
