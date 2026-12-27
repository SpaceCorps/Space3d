// Unjittered current-to-previous pixel displacements for DLSS.
struct Params {
    current: mat4x4f,
    previous: mat4x4f,
    reprojection: mat4x4f,
    size: vec2f,
    jitter: vec2f,
}
@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var depth: texture_depth_2d;

@vertex fn triangle(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(vec2f(f32((i<<1u)&2u), f32(i&2u))*2.0-1.0, 0.0, 1.0);
}
fn motion(pos: vec2f, old: vec4f) -> vec2f {
    if old.w <= 1e-6 { return vec2f(0.0); }
    let previous = (old.xy / old.w * vec2f(0.5,-0.5) + 0.5) * p.size;
    return clamp(previous - (pos - p.jitter), -p.size, p.size);
}
@fragment fn reproject(@builtin(position) pos: vec4f) -> @location(0) vec2f {
    let z = textureLoad(depth, vec2i(pos.xy), 0);
    let uv = (pos.xy - p.jitter) / p.size;
    let clip = vec4f((uv-0.5)*vec2f(2.0,-2.0),z,1.0);
    return motion(pos.xy, p.reprojection * clip);
}
struct Vertex {
    @builtin(position) pos: vec4f,
    @location(0) old: vec4f,
}
@vertex fn mesh(@location(0) pos:vec3f,
    @location(1) a:vec4f, @location(2) b:vec4f, @location(3) c:vec4f, @location(4) d:vec4f,
    @location(5) e:vec4f, @location(6) f:vec4f, @location(7) g:vec4f, @location(8) h:vec4f) -> Vertex {
    let clip = p.current * (mat4x4f(a,b,c,d) * vec4f(pos,1.0));
    let offset = p.jitter * vec2f(2.0,-2.0) / p.size;
    return Vertex(clip + vec4f(offset * clip.w,0.0,0.0),p.previous * (mat4x4f(e,f,g,h) * vec4f(pos,1.0)));
}
@fragment fn rigid(v: Vertex) -> @location(0) vec2f {
    // Match surfaces that actually wrote depth; do not overwrite foreground motion.
    if abs(textureLoad(depth,vec2i(v.pos.xy),0)-v.pos.z)>0.0000005 { discard; }
    return motion(v.pos.xy,v.old);
}
