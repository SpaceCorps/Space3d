// The lines of the ground grid, worked out for every pixel from where it is on the ground.

const S3D_GRID_LINE: vec3<f32> = vec3<f32>(0.3, 0.31, 0.33);
const S3D_GRID_X: vec3<f32> = vec3<f32>(0.8, 0.09, 0.09);
const S3D_GRID_Z: vec3<f32> = vec3<f32>(0.08, 0.25, 0.9);

// A little nearer than it is, or a floor at the same height would flicker through it: by a 250th of
// the distance, which cannot be told by eye.
fn vertex_hook(v: VertexInput, inst: InstanceInput, out: VsOut) -> VsOut {
    var o = out;
    if (view.depth.z > 0.5) {
        o.clip.z = o.clip.z - 1e-4;
    } else {
        o.clip.z = o.clip.z + view.proj[3][2] * 0.004;
    }
    return o;
}

// How much of a line there is at a place on the ground, with a line every `cell` units. `pixel` is
// how much of the ground a pixel covers. Lines go away before they are so dense that they become a
// grey carpet.
fn s3d_grid_lines(at: vec2<f32>, pixel: vec2<f32>, cell: f32) -> f32 {
    let p = at / cell;
    let w = pixel / cell;
    let off = abs(fract(p - vec2<f32>(0.5)) - vec2<f32>(0.5)) / w;
    let line = clamp(vec2<f32>(1.0) - off, vec2<f32>(0.0), vec2<f32>(1.0));
    let room = vec2<f32>(1.0) - smoothstep(vec2<f32>(0.06), vec2<f32>(0.35), w);
    let seen = line * room;
    return max(seen.x, seen.y);
}

fn fragment_hook(in: VsOut, color: vec4<f32>) -> vec4<f32> {
    let at = in.world_pos.xz;
    let pixel = max(fwidth(at), vec2<f32>(1e-6));
    let fine = s3d_grid_lines(at, pixel, 1.0) * 0.4;
    let coarse = max(s3d_grid_lines(at, pixel, 10.0), s3d_grid_lines(at, pixel, 100.0)) * 0.75;
    // x: near the z axis (where x is 0), y: near the x axis.
    let axes = clamp(vec2<f32>(1.4) - abs(at) / pixel, vec2<f32>(0.0), vec2<f32>(1.0));
    var rgb = mix(S3D_GRID_LINE, S3D_GRID_Z, axes.x);
    rgb = mix(rgb, S3D_GRID_X, axes.y);
    let alpha = max(max(fine, coarse), max(axes.x, axes.y) * 0.95);
    // The same numbers as `REACH_PER_HEIGHT` and its bounds.
    let reach = clamp(abs(view.camera_pos.y) * 30.0, 100.0, 100000.0);
    let near = 1.0 - smoothstep(0.3, 1.0, length(at - view.camera_pos.xz) / reach);
    return vec4<f32>(rgb * color.rgb, alpha * near * color.a);
}
