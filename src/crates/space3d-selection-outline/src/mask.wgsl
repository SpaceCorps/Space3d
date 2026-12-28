// Which pixels belong to an outlined mesh: a channel for each `Mark`.

struct In {
    @location(0) position: vec3<f32>,
    @location(4) x: vec4<f32>,
    @location(5) y: vec4<f32>,
    @location(6) z: vec4<f32>,
    @location(7) w: vec4<f32>,
    @location(8) mark: vec4<f32>,
}

struct Out {
    @builtin(position) clip: vec4<f32>,
    @location(0) mark: vec4<f32>,
}

@vertex
fn vs(in: In) -> Out {
    var out: Out;
    out.clip = mat4x4<f32>(in.x, in.y, in.z, in.w) * vec4<f32>(in.position, 1.0);
    out.mark = in.mark;
    return out;
}

@fragment
fn fs(in: Out) -> @location(0) vec4<f32> {
    return in.mark;
}
