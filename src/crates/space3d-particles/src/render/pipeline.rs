//! Renderer-specific layouts, samplers and lazily built pipelines.

use super::{
    DISTORTION_BLEND, DrawKind, Gpu, GpuDrawParams, GpuParticleView, INSTANCE_ATTRIBUTES, INSTANCE_SIZE,
    PARTICLE_BLEND, POINT_SIZE, PipelineKey, STRIP_A_ATTRIBUTES, STRIP_B_ATTRIBUTES, TexBind, TexKey, TexVariant,
    shader_for, uniform_stride, wgpu,
};

impl Gpu {
    pub(super) fn new(
        device: &wgpu::Device,
        renderer: u64,
        view: &wgpu::BindGroupLayout,
        scene: &wgpu::BindGroupLayout,
    ) -> Self {
        let align = device.limits().min_uniform_buffer_offset_alignment.max(16) as u64;
        let uniform = |binding, size: u64| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: wgpu::BufferSize::new(size),
            },
            count: None,
        };
        let bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("space3d particles"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                uniform(2, std::mem::size_of::<GpuParticleView>() as u64),
                uniform(3, std::mem::size_of::<GpuDrawParams>() as u64),
            ],
        });
        let tex_layout = |dim, label| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: dim,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            })
        };
        let tex_layouts = [
            tex_layout(wgpu::TextureViewDimension::D2, "space3d particles texture"),
            tex_layout(wgpu::TextureViewDimension::D2Array, "space3d particles texture array"),
        ];
        let layout = |tex: Option<&wgpu::BindGroupLayout>| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("space3d particles"),
                bind_group_layouts: &[Some(view), Some(scene), Some(&bind_layout), tex],
                immediate_size: 0,
            })
        };
        let pipeline_layouts = [
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("space3d particles"),
                bind_group_layouts: &[Some(view), Some(scene), Some(&bind_layout)],
                immediate_size: 0,
            }),
            layout(Some(&tex_layouts[0])),
            layout(Some(&tex_layouts[1])),
        ];
        let tex_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("space3d particles textures"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("space3d particles LUT"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            renderer,
            draw_stride: uniform_stride(std::mem::size_of::<GpuDrawParams>(), align),
            view_stride: uniform_stride(std::mem::size_of::<GpuParticleView>(), align),
            bind_layout,
            pipeline_layouts,
            tex_layouts,
            tex_sampler,
            builtins: Vec::new(),
            tex_binds: Vec::new(),
            strips: None,
            sampler,
            lut: None,
            lut_version: None,
            draws: None,
            draws_version: None,
            views: None,
            view_mirror: Vec::new(),
            instances: None,
            sorted: None,
            bind_group: None,
            pipelines: Vec::new(),
            bytes: Vec::new(),
        }
    }

    /// The pipeline for `key` (built on first use).
    pub(super) fn pipeline(&mut self, device: &wgpu::Device, key: PipelineKey) -> usize {
        if let Some(i) = self.pipelines.iter().position(|(k, _)| *k == key) {
            return i;
        }
        let (target, kind, tex) = key;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("space3d particles"),
            source: wgpu::ShaderSource::Wgsl(shader_for(target.output, target.depth_access, kind, tex).into()),
        });
        let layout = &self.pipeline_layouts[match tex {
            TexVariant::None => 0,
            TexVariant::D2 => 1,
            TexVariant::Array => 2,
        }];
        let sprite = [Some(wgpu::VertexBufferLayout {
            array_stride: INSTANCE_SIZE,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &INSTANCE_ATTRIBUTES,
        })];
        let strip = [
            Some(wgpu::VertexBufferLayout {
                array_stride: POINT_SIZE,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &STRIP_A_ATTRIBUTES,
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: POINT_SIZE,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &STRIP_B_ATTRIBUTES,
            }),
        ];
        let (vs, fs, buffers): (_, _, &[Option<wgpu::VertexBufferLayout<'_>>]) = match kind {
            DrawKind::Sprite => ("vs_sprite", "fs_sprite", &sprite),
            DrawKind::Strip => ("vs_strip", "fs_strip", &strip),
            DrawKind::Distortion => ("vs_distortion", "fs_distortion", &sprite),
        };
        // Distortion sprites add their offsets (One/One) into the distortion buffer.
        let blend = match kind {
            DrawKind::Distortion => DISTORTION_BLEND,
            _ => PARTICLE_BLEND,
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(match kind {
                DrawKind::Sprite => "space3d particles sprite",
                DrawKind::Strip => "space3d particles strip",
                DrawKind::Distortion => "space3d particles distortion",
            }),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some(vs),
                compilation_options: Default::default(),
                buffers,
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            // Blended: test against the scene depth, never write it.
            depth_stencil: target.depth_stencil(wgpu::CompareFunction::LessEqual, false),
            multisample: target.multisample(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(fs),
                compilation_options: Default::default(),
                targets: &[Some(target.color_target(Some(blend)))],
            }),
            multiview_mask: None,
            cache: None,
        });
        self.pipelines.push((key, pipeline));
        self.pipelines.len() - 1
    }

    /// The bind group of texture `key` (and whether it is an array), if ready.
    pub(super) fn tex_bind(&self, key: TexKey) -> Option<&TexBind> {
        self.tex_binds.iter().find(|b| b.key == key)
    }
}
