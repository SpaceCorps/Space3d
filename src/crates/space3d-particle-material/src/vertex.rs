//! The packed types shared by the CPU packer, the GPU scatter kernel and draw pipelines.

/// A render instance (40 bytes, per-instance vertex attributes): written by the CPU pack (or
/// the GPU backend's scatter kernel), read by the sprite vertex shader only.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ParticleInstance {
    /// `Float32x4`: world position, signed size (negative: mirrored).
    pub pos_size: [f32; 4],
    /// `Float16x4`: world velocity (the plane normal for plane facings), age / life.
    pub vel_age: [u16; 4],
    /// `Float16x4`: linear tint (HDR), alpha (coverage for premultiplied layers).
    pub tint: [u16; 4],
    /// `Uint32x2`: x = rotation (f32 bits, wrapped to ±π; for flipbooks played at frames per
    /// second two halves: rotation, age in seconds), y = random bits.
    pub rot_frame: [u32; 2],
}

/// Bytes per render instance.
pub const INSTANCE_SIZE: u64 = std::mem::size_of::<ParticleInstance>() as u64;

/// A point of a strip (40 bytes, per-instance vertex attributes, read twice per segment).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct StripPoint {
    /// `Float32x4`: world position, u.
    pub pos_u: [f32; 4],
    /// `Float16x4`: tangent, t (the LUT coordinate).
    pub tan_t: [u16; 4],
    /// `Float16x4`: linear tint (× fade, flicker), alpha.
    pub tint: [u16; 4],
    /// `Uint32x2`: x = flags | width multiplier (f16) << 16, y = random bits.
    pub misc: [u32; 2],
}

/// Bytes per strip point.
pub const POINT_SIZE: u64 = std::mem::size_of::<StripPoint>() as u64;

/// The per-instance vertex layout of `ParticleInstance`.
pub(super) const INSTANCE_ATTRIBUTES: [wgpu::VertexAttribute; 4] =
    wgpu::vertex_attr_array![0 => Float32x4, 1 => Float16x4, 2 => Float16x4, 3 => Uint32x2];
/// The two per-instance layouts of a strip segment: its first point, and the next one (the same
/// buffer, bound one point further).
pub(super) const STRIP_A_ATTRIBUTES: [wgpu::VertexAttribute; 4] =
    wgpu::vertex_attr_array![0 => Float32x4, 1 => Float16x4, 2 => Float16x4, 3 => Uint32x2];
pub(super) const STRIP_B_ATTRIBUTES: [wgpu::VertexAttribute; 4] =
    wgpu::vertex_attr_array![4 => Float32x4, 5 => Float16x4, 6 => Float16x4, 7 => Uint32x2];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertex_attributes_follow_the_packed_fields() {
        use std::mem::offset_of;
        let instance = [
            offset_of!(ParticleInstance, pos_size),
            offset_of!(ParticleInstance, vel_age),
            offset_of!(ParticleInstance, tint),
            offset_of!(ParticleInstance, rot_frame),
        ];
        let strip = [
            offset_of!(StripPoint, pos_u),
            offset_of!(StripPoint, tan_t),
            offset_of!(StripPoint, tint),
            offset_of!(StripPoint, misc),
        ];
        assert_eq!(INSTANCE_ATTRIBUTES.map(|a| a.offset as usize), instance);
        assert_eq!(STRIP_A_ATTRIBUTES.map(|a| a.offset as usize), strip);
        assert_eq!(STRIP_B_ATTRIBUTES.map(|a| a.offset as usize), strip);
        assert_eq!(STRIP_A_ATTRIBUTES.map(|a| a.shader_location), [0, 1, 2, 3]);
        assert_eq!(STRIP_B_ATTRIBUTES.map(|a| a.shader_location), [4, 5, 6, 7]);
    }

    /// The instance layout matches the vertex attributes: 40 bytes, WebGL2-safe formats.
    #[test]
    fn instance_layout() {
        assert_eq!(INSTANCE_SIZE, 40);
        let offsets: Vec<u64> = INSTANCE_ATTRIBUTES.iter().map(|a| a.offset).collect();
        assert_eq!(offsets, [0, 16, 24, 32]);
        assert_eq!(POINT_SIZE, 40);
        let offsets: Vec<u64> = STRIP_B_ATTRIBUTES.iter().map(|a| a.offset).collect();
        assert_eq!(offsets, [0, 16, 24, 32]);
    }
}
