//! GPU pipeline cache, shader layout and validation.
use space3d_instance_layout as instance;
use space3d_render_data::{handles, material, shader, vertex as arena};
pub mod output;
pub mod pipeline;

/// `struct DirLight`, `struct PointLight`, `struct View` (the exact forward layout, graphics
/// spec §3.3) and `@group(0) @binding(0) var<uniform> view: View;`. Node shaders must not
/// redefine those names.
pub const VIEW_WGSL: &str = concat!(
    include_str!("shaders/common/view.wgsl"),
    "\n@group(0) @binding(0) var<uniform> view: View;\n"
);
