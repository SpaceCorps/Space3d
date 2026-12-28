// Shared by the example's materials. `view.globals`: x seconds, y the fountain's strength.

const DUBAI_WATER: f32 = -1.5;

fn dubai_hash(p: vec2<f32>) -> f32 {
    var q = fract(vec3<f32>(p.xyx) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

fn dubai_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = p - i;
    let w = f * f * (3.0 - 2.0 * f);
    let low = mix(dubai_hash(i), dubai_hash(i + vec2<f32>(1.0, 0.0)), w.x);
    let high = mix(dubai_hash(i + vec2<f32>(0.0, 1.0)), dubai_hash(i + 1.0), w.x);
    return mix(low, high, w.y);
}

// The ripples' slope at a point of the lake.
fn dubai_ripple(p: vec2<f32>) -> f32 {
    let t = view.globals.x;
    return sin(p.y * 0.55 + p.x * 0.13 + t * 1.5) * 0.5
        + sin(p.y * 1.27 - p.x * 0.31 + t * 2.3) * 0.3
        + sin(p.y * 0.21 + p.x * 0.4 - t * 0.9) * 0.4;
}

// Where the line of sight to a mirrored point passes the lake's surface.
fn dubai_on_water(p: vec3<f32>) -> vec2<f32> {
    let eye = view.camera_pos.xyz;
    let k = (eye.y - DUBAI_WATER) / max(eye.y - p.y, 0.01);
    return mix(eye.xz, p.xz, clamp(k, 0.0, 1.0));
}

// Mirror images (everything below the water) waver with the ripples.
fn dubai_waver(o: VsOut) -> VsOut {
    var out = o;
    if (out.world_pos.y < DUBAI_WATER - 0.5) {
        out.clip.x += dubai_ripple(dubai_on_water(out.world_pos)) * 0.0026 * out.clip.w;
    }
    return out;
}
