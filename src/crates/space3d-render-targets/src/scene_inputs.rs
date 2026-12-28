//! Scene depth bindings, resolve inputs and their frame lifetimes.
use space3d_render_data::handles::FastMap;
use space3d_render_resources::node::FrameLayouts;

/// A group-1 bind group with a depth texture bound.
struct DepthEntry {
    bind_group: wgpu::BindGroup,
    generation: u64,
    last_used: u64,
}

/// Group 1 bind groups ([`FrameLayouts::scene`]): the far dummy (`DepthAccess::None`) and one
/// per depth texture read this frame (created on first use, dropped 3 frames after the last);
/// and the depth resolve's bind groups. The exposure binding is the 0 EV dummy until auto
/// exposure exists.
pub struct SceneInputs {
    exposure: wgpu::TextureView,
    /// Nearest, clamped: how scene depth is sampled (binding 2).
    sampler: wgpu::Sampler,
    /// Group 1 with the far dummy.
    pub none: wgpu::BindGroup,
    by_depth: FastMap<wgpu::TextureView, DepthEntry>,
    resolves: FastMap<wgpu::TextureView, (wgpu::BindGroup, u64)>,
    generation: u64,
    frame: u64,
}

/// A 1×1 `R32Float` texture holding `value`.
fn constant_texture(device: &wgpu::Device, queue: &wgpu::Queue, label: &str, value: f32) -> wgpu::TextureView {
    use wgpu::util::DeviceExt;
    device
        .create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                texture_binding_view_dimension: None,
                label: Some(label),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &value.to_le_bytes(),
        )
        .create_view(&Default::default())
}

fn scene_bind_group(
    device: &wgpu::Device,
    layouts: &FrameLayouts,
    depth: &wgpu::TextureView,
    exposure: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("space3d scene inputs"),
        layout: &layouts.scene,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(depth),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(exposure),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

impl SceneInputs {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, layouts: &FrameLayouts) -> Self {
        let far_depth = constant_texture(
            device,
            queue,
            "space3d far depth",
            space3d_render_pipeline::pipeline::FAR_DEPTH,
        );
        let exposure = constant_texture(device, queue, "space3d exposure (0 EV)", 0.0);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("space3d scene depth"),
            ..Default::default()
        });
        let none = scene_bind_group(device, layouts, &far_depth, &exposure, &sampler);
        Self {
            exposure,
            sampler,
            none,
            by_depth: FastMap::default(),
            resolves: FastMap::default(),
            generation: 0,
            frame: 0,
        }
    }

    pub fn begin_frame(&mut self, frame: u64) {
        self.frame = frame;
    }

    /// Group 1 with `depth` bound (a single-sample `Depth32Float` view) and its generation.
    pub fn with_depth(
        &mut self,
        device: &wgpu::Device,
        layouts: &FrameLayouts,
        depth: &wgpu::TextureView,
    ) -> (&wgpu::BindGroup, u64) {
        let frame = self.frame;
        if !self.by_depth.contains_key(depth) {
            self.generation += 1;
            let bind_group = scene_bind_group(device, layouts, depth, &self.exposure, &self.sampler);
            self.by_depth.insert(
                depth.clone(),
                DepthEntry {
                    bind_group,
                    generation: self.generation,
                    last_used: frame,
                },
            );
        }
        let e = self.by_depth.get_mut(depth).expect("inserted");
        e.last_used = frame;
        (&e.bind_group, e.generation)
    }

    /// The depth resolve's bind group reading the multisampled `depth`.
    pub fn resolve(
        &mut self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        depth: &wgpu::TextureView,
    ) -> &wgpu::BindGroup {
        let frame = self.frame;
        if !self.resolves.contains_key(depth) {
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("space3d depth resolve"),
                layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(depth),
                }],
            });
            self.resolves.insert(depth.clone(), (bg, frame));
        }
        let e = self.resolves.get_mut(depth).expect("inserted");
        e.1 = frame;
        &e.0
    }

    /// Drop the bind groups of depth textures not read for 3 frames (they keep their
    /// textures alive).
    pub fn evict(&mut self) {
        let frame = self.frame;
        self.by_depth.retain(|_, e| e.last_used + 3 > frame);
        self.resolves.retain(|_, e| e.1 + 3 > frame);
    }
}
