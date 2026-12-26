//! What draws the outline ([`Drawing`]).

use crate::{Look, Mark};
use bytemuck::{Pod, Zeroable};
use space3d_core::glam::Mat4;
use space3d_render::{MESH_VERTEX_LAYOUT, MeshRef, OverlayTarget, RenderOverlay, wgpu};

const MASK: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Smooth edges.
const SAMPLES: u32 = 4;
/// The widest line, in pixels: each pixel looks at all others so far away.
const MOST_WIDTH: f32 = 6.0;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct Instance {
    to_clip: [[f32; 4]; 4],
    mark: [f32; 4],
}

impl Instance {
    pub(crate) fn new(to_clip: Mat4, mark: Mark) -> Self {
        let mark = match mark {
            Mark::Selected => [1.0, 0.0, 0.0, 0.0],
            Mark::Child => [0.0, 1.0, 0.0, 0.0],
            Mark::Hovered => [0.0, 0.0, 1.0, 0.0],
        };
        Self {
            to_clip: to_clip.to_cols_array_2d(),
            mark,
        }
    }
}

const INSTANCE_SIZE: u64 = size_of::<Instance>() as u64;
const INSTANCE_LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: INSTANCE_SIZE,
    step_mode: wgpu::VertexStepMode::Instance,
    attributes: &wgpu::vertex_attr_array![4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4, 8 => Float32x4],
};

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct LookUniform {
    colors: [[f32; 4]; 3],
    line: [f32; 4],
}

/// The overlay.
#[derive(Default)]
pub(crate) struct Drawing {
    pub(crate) look: Look,
    /// One for each of `meshes`.
    pub(crate) instances: Vec<Instance>,
    pub(crate) meshes: Vec<MeshRef>,
    gpu: Option<Gpu>,
}

struct Gpu {
    mask_pipeline: wgpu::RenderPipeline,
    instances: wgpu::Buffer,
    look: wgpu::Buffer,
    layout: wgpu::BindGroupLayout,
    edge_shader: wgpu::ShaderModule,
    /// For each format of a target that was drawn to.
    edge_pipelines: Vec<(wgpu::TextureFormat, wgpu::RenderPipeline)>,
    mask: Option<Mask>,
}

/// The mask for targets of one size.
struct Mask {
    size: (u32, u32),
    multisampled: wgpu::TextureView,
    resolved: wgpu::TextureView,
    bind_group: wgpu::BindGroup,
}

impl RenderOverlay for Drawing {
    fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &OverlayTarget,
    ) {
        if self.meshes.is_empty() || target.size.0 == 0 || target.size.1 == 0 {
            return;
        }
        let gpu = self.gpu.get_or_insert_with(|| Gpu::new(device));
        let bytes: &[u8] = bytemuck::cast_slice(&self.instances);
        if gpu.instances.size() < bytes.len() as u64 {
            gpu.instances = instance_buffer(device, (bytes.len() as u64).next_power_of_two());
        }
        queue.write_buffer(&gpu.instances, 0, bytes);
        let width = (self.look.width * target.scale_factor.max(0.5)).clamp(1.0, MOST_WIDTH);
        let look = LookUniform {
            colors: [self.look.selected, self.look.child, self.look.hovered],
            line: [width, f32::from(u8::from(target.shader_encodes_srgb())), 0.0, 0.0],
        };
        queue.write_buffer(&gpu.look, 0, bytemuck::bytes_of(&look));
        gpu.make_edge_pipeline(device, target.format);
        gpu.make_mask(device, target.size);
        if let Some(mask) = &gpu.mask {
            gpu.draw_mask(encoder, mask, &self.meshes);
        }
    }

    fn render(&self, pass: &mut wgpu::RenderPass<'static>, target: &OverlayTarget) {
        let Some(gpu) = self.gpu.as_ref().filter(|_| !self.meshes.is_empty()) else {
            return;
        };
        let pipeline = gpu.edge_pipelines.iter().find(|(format, _)| *format == target.format);
        let mask = gpu.mask.as_ref().filter(|mask| mask.size == target.size);
        if let (Some((_, pipeline)), Some(mask)) = (pipeline, mask) {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &mask.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

fn instance_buffer(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("outline instances"),
        size,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl Gpu {
    fn new(device: &wgpu::Device) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("outline"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        Self {
            mask_pipeline: mask_pipeline(device),
            instances: instance_buffer(device, INSTANCE_SIZE * 16),
            look: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("outline look"),
                size: size_of::<LookUniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            layout,
            edge_shader: device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("outline edge"),
                source: wgpu::ShaderSource::Wgsl(include_str!("edge.wgsl").into()),
            }),
            edge_pipelines: Vec::new(),
            mask: None,
        }
    }

    fn make_edge_pipeline(&mut self, device: &wgpu::Device, format: wgpu::TextureFormat) {
        if self.edge_pipelines.iter().any(|(made, _)| *made == format) {
            return;
        }
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("outline edge"),
            bind_group_layouts: &[Some(&self.layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("outline edge"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &self.edge_shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &self.edge_shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        self.edge_pipelines.push((format, pipeline));
    }

    fn make_mask(&mut self, device: &wgpu::Device, size: (u32, u32)) {
        if self.mask.as_ref().is_some_and(|mask| mask.size == size) {
            return;
        }
        let texture = |samples: u32, more: wgpu::TextureUsages| {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("outline mask"),
                size: wgpu::Extent3d {
                    width: size.0,
                    height: size.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format: MASK,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | more,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            texture.create_view(&Default::default())
        };
        let resolved = texture(1, wgpu::TextureUsages::TEXTURE_BINDING);
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("outline"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&resolved),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.look.as_entire_binding(),
                },
            ],
        });
        self.mask = Some(Mask {
            size,
            multisampled: texture(SAMPLES, wgpu::TextureUsages::empty()),
            resolved,
            bind_group,
        });
    }

    fn draw_mask(&self, encoder: &mut wgpu::CommandEncoder, mask: &Mask, meshes: &[MeshRef]) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("outline mask"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &mask.multisampled,
                depth_slice: None,
                resolve_target: Some(&mask.resolved),
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Discard,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.mask_pipeline);
        for (i, mesh) in meshes.iter().enumerate() {
            // (Neither a base vertex nor a first instance: WebGL2 has none.)
            let vertices = mesh.base_vertex.max(0) as u64 * MESH_VERTEX_LAYOUT.array_stride;
            pass.set_vertex_buffer(0, mesh.vertex_buffer.slice(vertices..));
            let at = i as u64 * INSTANCE_SIZE;
            pass.set_vertex_buffer(1, self.instances.slice(at..at + INSTANCE_SIZE));
            pass.set_index_buffer(mesh.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(mesh.first_index..mesh.first_index + mesh.index_count, 0, 0..1);
        }
    }
}

fn mask_pipeline(device: &wgpu::Device) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("outline mask"),
        source: wgpu::ShaderSource::Wgsl(include_str!("mask.wgsl").into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("outline mask"),
        bind_group_layouts: &[],
        immediate_size: 0,
    });
    // Whatever covers a pixel counts.
    let most = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Max,
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("outline mask"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[Some(MESH_VERTEX_LAYOUT), Some(INSTANCE_LAYOUT)],
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState {
            count: SAMPLES,
            ..Default::default()
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: MASK,
                blend: Some(wgpu::BlendState {
                    color: most,
                    alpha: most,
                }),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}
