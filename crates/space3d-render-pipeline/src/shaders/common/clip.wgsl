// Space3d clip positions: spliced into forward.wgsl and part of `VIEW_WGSL` (both declare `view`).
//
// `view.view_proj * world` adds products of coordinates counted from the world's origin. A few
// kilometres away the f32 sums are off by a tenth of a millimetre and more, clip z and clip w
// each by itself, and by something else for every camera position. In front of a near plane of
// 0.1 that is worth centimetres of depth, so surfaces close behind each other flicker while the
// camera moves. Counted from the camera the numbers are small, and so are the errors.

// Clip position of an offset from the camera (in world axes).
fn s3d_clip_from_eye(offset: vec3<f32>) -> vec4<f32> {
    let p = view.view[0].xyz * offset.x + view.view[1].xyz * offset.y + view.view[2].xyz * offset.z;
    return view.proj * vec4<f32>(p, 1.0);
}

// Clip position of a world position: what a `vertex_hook` that moves a vertex sets `out.clip` to.
fn s3d_clip(world: vec3<f32>) -> vec4<f32> {
    return s3d_clip_from_eye(world - view.camera_pos.xyz);
}

// Device depth (clip z / clip w) runs from 1 at the near plane to this at the far one, and this is
// what it is where nothing was drawn. So `vec4<f32>(ndc, S3D_FAR_DEPTH, 1.0)` lies behind everything.
const S3D_FAR_DEPTH: f32 = 0.0;

// The world direction (not normalized) in which a view sees the point `ndc` (x, y in -1..1, y up),
// from `view.inv_proj_rot`: as exact at any distance from the origin.
fn s3d_ray(ndc: vec2<f32>) -> vec3<f32> {
    let near = view.inv_proj_rot * vec4<f32>(ndc, 1.0, 1.0);
    let far = view.inv_proj_rot * vec4<f32>(ndc, S3D_FAR_DEPTH, 1.0);
    return far.xyz / far.w - near.xyz / near.w;
}
