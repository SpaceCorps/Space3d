//! Texture upload formats.
use space3d_core::ImageData;
/// Texture sampling filter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FilterMode {
    /// Bilinear + trilinear mips.
    #[default]
    Linear,
    /// Pixel-art style.
    Nearest,
    /// Linear minification, magnification and mip filtering with a maximum anisotropy
    /// ratio (clamped to 1..=16). Devices lacking anisotropy use linear filtering.
    Anisotropic(u16),
}

/// Texture addressing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AddressMode {
    /// Tile.
    #[default]
    Repeat,
    /// Clamp to edge.
    Clamp,
}

/// Sampler settings stored with a texture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SamplerSettings {
    /// Filter.
    pub filter: FilterMode,
    /// Addressing (u and v).
    pub address: AddressMode,
}

/// Raw texture upload description (any wgpu format, incl. BC7/ASTC/ETC2 when supported).
#[derive(Clone, Debug, PartialEq)]
pub struct TextureSource {
    /// Width of mip 0 in texels.
    pub width: u32,
    /// Height of mip 0 in texels.
    pub height: u32,
    /// Array layers (atlas pages / animation frames). 1 for plain textures.
    pub layers: u32,
    /// Pixel format.
    pub format: wgpu::TextureFormat,
    /// Mips stored in `data` (layer-major: every mip of layer 0, then layer 1, ...).
    pub mip_level_count: u32,
    /// Tightly packed texel data.
    pub data: Vec<u8>,
    /// Generate the remaining mip chain on the GPU (uncompressed renderable formats only).
    pub generate_mipmaps: bool,
    /// Sampler.
    pub sampler: SamplerSettings,
}

impl TextureSource {
    /// sRGB RGBA8 image with GPU-generated mipmaps.
    pub fn from_image(image: ImageData) -> Self {
        Self {
            width: image.width,
            height: image.height,
            layers: 1,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            mip_level_count: 1,
            data: image.pixels,
            generate_mipmaps: true,
            sampler: SamplerSettings::default(),
        }
    }

    /// sRGB RGBA8 texture array (all layers must share the size).
    pub fn from_layers(layers: &[ImageData]) -> Option<Self> {
        let first = layers.first()?;
        if layers
            .iter()
            .any(|l| l.width != first.width || l.height != first.height)
        {
            return None;
        }
        let mut data = Vec::with_capacity(first.pixels.len() * layers.len());
        for l in layers {
            data.extend_from_slice(&l.pixels);
        }
        Some(Self {
            width: first.width,
            height: first.height,
            layers: layers.len() as u32,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            mip_level_count: 1,
            data,
            generate_mipmaps: true,
            sampler: SamplerSettings::default(),
        })
    }

    /// Non-color RGBA8 data (normal / metallic-roughness / occlusion maps) as `Rgba8Unorm` with
    /// GPU mipmaps ([`Self::from_image`] stays sRGB).
    pub fn from_image_linear(image: ImageData) -> Self {
        Self {
            format: wgpu::TextureFormat::Rgba8Unorm,
            ..Self::from_image(image)
        }
    }

    /// A non-color RGBA8 texture array (`Rgba8Unorm`; all layers must share the size).
    pub fn from_layers_linear(layers: &[ImageData]) -> Option<Self> {
        Self::from_layers(layers).map(|s| Self {
            format: wgpu::TextureFormat::Rgba8Unorm,
            ..s
        })
    }

    /// A linear float image as `Rgba16Float` (f32 → f16, round to nearest even), without mips.
    pub fn from_hdr(image: &space3d_core::HdrImageData) -> Self {
        let mut data = Vec::with_capacity(image.pixels.len() * 8);
        for px in &image.pixels {
            for c in px {
                data.extend_from_slice(&space3d_instance_layout::f32_to_f16(*c).to_le_bytes());
            }
        }
        Self {
            width: image.width,
            height: image.height,
            layers: 1,
            format: wgpu::TextureFormat::Rgba16Float,
            mip_level_count: 1,
            data,
            generate_mipmaps: false,
            sampler: SamplerSettings::default(),
        }
    }

    /// Full mip count for this size.
    pub fn full_mip_count(&self) -> u32 {
        32 - self.width.max(self.height).max(1).leading_zeros()
    }
}
