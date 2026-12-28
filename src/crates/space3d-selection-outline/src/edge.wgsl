// A line along the outside of what the mask covers.

struct Look {
    // One for each channel of the mask, the strongest first; not premultiplied, sRGB.
    colors: array<vec4<f32>, 3>,
    // x: width in pixels, y: 1 when the target takes sRGB values as they are.
    line: vec4<f32>,
}

@group(0) @binding(0) var mask: texture_2d<f32>;
@group(0) @binding(1) var<uniform> look: Look;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
}

fn linear_of(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

@fragment
fn fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let here = vec2<i32>(at.xy);
    let last = vec2<i32>(textureDimensions(mask)) - vec2<i32>(1);
    let own = textureLoad(mask, here, 0).rgb;
    let reach = i32(ceil(look.line.x));
    var near = vec3<f32>(0.0);
    for (var y = -reach; y <= reach; y++) {
        for (var x = -reach; x <= reach; x++) {
            let covered = textureLoad(mask, clamp(here + vec2<i32>(x, y), vec2<i32>(0), last), 0).rgb;
            let part = clamp(look.line.x + 1.0 - length(vec2<f32>(f32(x), f32(y))), 0.0, 1.0);
            near = max(near, covered * part);
        }
    }
    let part = near * (vec3<f32>(1.0) - own);
    // Only the strongest: another would shine through its soft edge.
    var out = vec4<f32>(0.0);
    var stronger = 0.0;
    for (var i = 0; i < 3; i++) {
        let color = look.colors[i];
        let alpha = part[i] * color.a * step(stronger, 0.0);
        stronger += part[i];
        let rgb = select(linear_of(color.rgb), color.rgb, look.line.y > 0.5);
        out += vec4<f32>(rgb * alpha, alpha);
    }
    return out;
}
