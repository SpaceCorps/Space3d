//! Shared shader output encoding.
/// How a fragment shader drawing into a pass must encode its color (see
/// `PassTarget::output`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum OutputEncoding {
    /// Linear, unclamped (float targets; sRGB-format targets encode in hardware).
    #[default]
    Linear,
    /// Clamp to 0..1 and encode sRGB in the shader (8-bit non-sRGB targets without an sRGB
    /// view).
    ManualSrgb,
    /// LDR fallback of a post camera: exposure × tonemapper in the shader, then linear (sRGB
    /// target).
    Tonemapped,
}

impl OutputEncoding {
    /// Value of the `S3D_OUTPUT` pipeline override and of `s3d_output`'s `encoding`: 0, 1, 2.
    pub const fn id(self) -> u32 {
        match self {
            Self::Linear => 0,
            Self::ManualSrgb => 1,
            Self::Tonemapped => 2,
        }
    }
}

/// WGSL without bindings: `S3D_OUTPUT_LINEAR` / `S3D_OUTPUT_MANUAL_SRGB` /
/// `S3D_OUTPUT_TONEMAPPED`, `S3D_TM_*`, `s3d_linear_to_srgb`, `s3d_srgb_to_linear`,
/// `s3d_luma`, `s3d_tonemap(op: u32, c: vec3<f32>) -> vec3<f32>` and
/// `s3d_output(c: vec4<f32>, encoding: u32, exposure: f32, op: u32) -> vec4<f32>`.
pub const OUTPUT_WGSL: &str = include_str!("shaders/common/output.wgsl");
