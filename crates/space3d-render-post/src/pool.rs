//! Transient render targets shared by post groups within a frame.

/// What a pooled texture is: textures with equal descriptions are interchangeable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PoolDesc {
    pub size: (u32, u32),
    pub format: wgpu::TextureFormat,
    pub mips: u32,
    pub usage: wgpu::TextureUsages,
}

/// A pooled texture: the texture, a view of every mip (created once) and of the whole chain.
pub struct PoolTexture {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub mips: Vec<wgpu::TextureView>,
    /// Unique per created texture: bind groups sampling it are cached by it.
    pub generation: u64,
}

struct PoolEntry {
    desc: PoolDesc,
    texture: PoolTexture,
    in_use: bool,
    last_used: u64,
}

/// The one texture pool of the frame (post bloom chains, the LDR intermediate, the downlevel
/// log-luminance chain): textures are handed out in request order, released at the end of the
/// post group that acquired them and evicted after 3 frames without use. The steady state
/// creates none.
#[derive(Default)]
pub struct TexturePool {
    entries: Vec<PoolEntry>,
    frame: u64,
    generation: u64,
    created: u32,
}

impl TexturePool {
    /// Start frame `frame` (eviction age).
    pub fn begin_frame(&mut self, frame: u64) {
        self.frame = frame;
    }

    /// A free texture matching `desc` (created if there is none); returns its index for
    /// [`Self::get`]. Held until [`Self::release_all`].
    pub fn acquire(&mut self, device: &wgpu::Device, desc: PoolDesc) -> usize {
        let frame = self.frame;
        if let Some(i) = self.entries.iter().position(|e| !e.in_use && e.desc == desc) {
            let e = &mut self.entries[i];
            e.in_use = true;
            e.last_used = frame;
            return i;
        }
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            texture_binding_view_dimension: None,
            label: Some("space3d pooled texture"),
            size: wgpu::Extent3d {
                width: desc.size.0.max(1),
                height: desc.size.1.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: desc.mips.max(1),
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: desc.format,
            usage: desc.usage,
            view_formats: &[],
        });
        let mips = (0..desc.mips.max(1))
            .map(|m| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    base_mip_level: m,
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        self.generation += 1;
        self.created += 1;
        self.entries.push(PoolEntry {
            desc,
            texture: PoolTexture {
                view: texture.create_view(&Default::default()),
                texture,
                mips,
                generation: self.generation,
            },
            in_use: true,
            last_used: frame,
        });
        self.entries.len() - 1
    }

    /// The texture acquired as `index`.
    pub fn get(&self, index: usize) -> &PoolTexture {
        &self.entries[index].texture
    }

    /// Release every acquired texture (end of a post group).
    pub fn release_all(&mut self) {
        for e in &mut self.entries {
            e.in_use = false;
        }
    }

    /// Drop textures unused for 3 frames.
    pub fn evict(&mut self) {
        let frame = self.frame;
        self.entries.retain(|e| e.in_use || e.last_used + 3 > frame);
    }

    /// Textures created since the last call (`RenderStats::textures_created`).
    pub fn take_created(&mut self) -> u32 {
        std::mem::take(&mut self.created)
    }
}
