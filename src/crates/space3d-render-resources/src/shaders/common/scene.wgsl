// Space3d scene inputs of a pass (`scene_wgsl`), group 1. Requires `VIEW_WGSL` first.
// `S3D_SCENE_DEPTH` is prepended by the renderer: false binds a 1×1 far-depth dummy.

@group(1) @binding(0) var s3d_scene_depth_tex: texture_2d<f32>;   // Depth32Float as unfilterable float
@group(1) @binding(1) var s3d_exposure_tex: texture_2d<f32>;      // 1×1, EV in .r
// Nearest, clamped. GLES 3.0 (WebGL2) depth textures are incomplete (read as 0) unless sampled
// with nearest filtering, and `textureLoad` uses the texture's own (linear) filter state there.
@group(1) @binding(2) var s3d_scene_sampler: sampler;

// Whether real scene depth is bound.
fn s3d_depth_valid() -> bool {
    return S3D_SCENE_DEPTH;
}

// 0..1 across the view's viewport from a fragment position (pixels of the pass target).
fn s3d_scene_uv(frag_xy: vec2<f32>) -> vec2<f32> {
    return (frag_xy - view.viewport.xy) / view.viewport.zw;
}

// Device depth of the scene at pixel `px`: 1 at the near plane, `S3D_FAR_DEPTH` where nothing was
// drawn (and everywhere without depth).
fn s3d_scene_depth(px: vec2<i32>) -> f32 {
    let size = vec2<f32>(textureDimensions(s3d_scene_depth_tex));
    return textureSampleLevel(s3d_scene_depth_tex, s3d_scene_sampler, (vec2<f32>(px) + 0.5) / size, 0.0).x;
}

// Positive view-space distance of the scene at pixel `px` (perspective and orthographic).
fn s3d_view_depth_at(px: vec2<i32>) -> f32 {
    let uv = s3d_scene_uv(vec2<f32>(px) + 0.5);
    let v = view.inv_proj * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, s3d_scene_depth(px), 1.0);
    return -v.z / v.w;
}

// Positive view-space distance of a world position (counted from the camera, see `s3d_clip`).
fn s3d_view_depth_of(world: vec3<f32>) -> f32 {
    return s3d_view_depth_from_eye(world - view.camera_pos.xyz);
}

// The same of an offset from the camera (in world axes).
fn s3d_view_depth_from_eye(offset: vec3<f32>) -> f32 {
    return -dot(vec3<f32>(view.view[0].z, view.view[1].z, view.view[2].z), offset);
}

// Soft fade of a fragment at view distance `frag_view_depth` against the scene: 0 on contact,
// 1 at `softness` in front of it (1 without depth or softness).
fn s3d_soft_fade(px: vec2<i32>, frag_view_depth: f32, softness: f32) -> f32 {
    if (!s3d_depth_valid() || softness <= 0.0) {
        return 1.0;
    }
    return clamp((s3d_view_depth_at(px) - frag_view_depth) / softness, 0.0, 1.0);
}

// Manual depth test (passes without depth attached): true when the scene is nearer.
fn s3d_scene_occluded(px: vec2<i32>, frag_device_depth: f32) -> bool {
    return s3d_depth_valid() && frag_device_depth < s3d_scene_depth(px);
}

// The view's post exposure in stops (0 without auto exposure).
fn s3d_exposure_ev() -> f32 {
    return textureLoad(s3d_exposure_tex, vec2<i32>(0), 0).r;
}
