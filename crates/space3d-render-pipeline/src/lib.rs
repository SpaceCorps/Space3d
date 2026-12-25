//! GPU pipeline cache, shader layout and validation.
use space3d_instance_layout as instance;
use space3d_render_data::{handles, material, shader, vertex as arena};
pub mod output;
pub mod pipeline;

/// `struct DirLight`, `struct PointLight`, `struct View` (the exact forward layout, graphics
/// spec §3.3), `@group(0) @binding(0) var<uniform> view: View;` and the clip positions of points:
/// `s3d_clip(world)` and `s3d_clip_from_eye(offset)`, which stay exact far from the origin where
/// `view.view_proj * world` does not, `S3D_FAR_DEPTH` (the device depth behind everything) and
/// `s3d_ray(ndc)` (the world direction of a pixel). Node shaders must not redefine those names.
pub const VIEW_WGSL: &str = concat!(
    include_str!("shaders/common/view.wgsl"),
    "\n@group(0) @binding(0) var<uniform> view: View;\n\n",
    include_str!("shaders/common/clip.wgsl"),
);
