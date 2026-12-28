//! Bake pipelines, layouts, samplers and command recording.

use super::*;

/// Pipelines, layouts and samplers of the bake steps (created with the first cubemap; compute
/// ones with the first compute step).
pub struct Baker {
    fragment: wgpu::ShaderModule,
    cube_bgl: wgpu::BindGroupLayout,
    flat_bgl: wgpu::BindGroupLayout,
    cube_layout: wgpu::PipelineLayout,
    flat_layout: wgpu::PipelineLayout,
    /// Cube sources: linear, clamped (cube sampling is seamless).
    cube_sampler: wgpu::Sampler,
    /// 2D sources (panoramas): repeated across the longitude seam, clamped at the poles.
    flat_sampler: wgpu::Sampler,
    pipelines: FastMap<(Entry, wgpu::TextureFormat), wgpu::RenderPipeline>,
    /// Compute: per storage format, the module and the (cube, 2D) source layouts.
    compute: FastMap<wgpu::TextureFormat, ComputeLayouts>,
    compute_pipelines: FastMap<(Entry, wgpu::TextureFormat), wgpu::ComputePipeline>,
    /// Uniform offset alignment of the device.
    stride: u64,
}

/// The compute module and layouts of one storage format.
struct ComputeLayouts {
    module: wgpu::ShaderModule,
    cube_bgl: wgpu::BindGroupLayout,
    flat_bgl: wgpu::BindGroupLayout,
    cube_layout: wgpu::PipelineLayout,
    flat_layout: wgpu::PipelineLayout,
}

/// Bind group layout of bake steps: params, the source (cube at 1 or 2D at 3), the sampler, and
/// for compute steps the output (4).
fn bake_bgl(
    device: &wgpu::Device,
    flat: bool,
    visibility: wgpu::ShaderStages,
    storage: Option<wgpu::TextureFormat>,
) -> wgpu::BindGroupLayout {
    let mut entries = vec![
        wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<BakeParams>() as u64),
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: if flat { 3 } else { 1 },
            visibility,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: if flat {
                    wgpu::TextureViewDimension::D2
                } else {
                    wgpu::TextureViewDimension::Cube
                },
                multisampled: false,
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 2,
            visibility,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        },
    ];
    if let Some(format) = storage {
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: 4,
            visibility,
            ty: wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::WriteOnly,
                format,
                view_dimension: wgpu::TextureViewDimension::D2Array,
            },
            count: None,
        });
    }
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("space3d ibl bake"),
        entries: &entries,
    })
}

fn pipeline_layout(device: &wgpu::Device, bgl: &wgpu::BindGroupLayout) -> wgpu::PipelineLayout {
    device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("space3d ibl bake"),
        bind_group_layouts: &[Some(bgl)],
        immediate_size: 0,
    })
}

/// WGSL name of a storage format of [`storage_format`].
fn storage_wgsl(format: wgpu::TextureFormat) -> &'static str {
    match format {
        wgpu::TextureFormat::Rgba16Float => "rgba16float",
        wgpu::TextureFormat::Rg11b10Ufloat => "rg11b10ufloat",
        _ => "rgba8unorm",
    }
}

impl Baker {
    pub fn new(device: &wgpu::Device) -> Self {
        let fragment = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("space3d ibl bake"),
            source: wgpu::ShaderSource::Wgsl(
                format!(
                    "{}\n{}\n{}",
                    space3d_render_data::FULLSCREEN_WGSL,
                    include_str!("shaders/ibl_bake.wgsl"),
                    include_str!("shaders/ibl_bake_fragment.wgsl")
                )
                .into(),
            ),
        });
        let fs = wgpu::ShaderStages::FRAGMENT;
        let cube_bgl = bake_bgl(device, false, fs, None);
        let flat_bgl = bake_bgl(device, true, fs, None);
        let linear = wgpu::SamplerDescriptor {
            label: Some("space3d ibl bake"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        };
        Self {
            cube_layout: pipeline_layout(device, &cube_bgl),
            flat_layout: pipeline_layout(device, &flat_bgl),
            fragment,
            cube_bgl,
            flat_bgl,
            cube_sampler: device.create_sampler(&linear),
            flat_sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                address_mode_u: wgpu::AddressMode::Repeat,
                ..linear
            }),
            pipelines: FastMap::default(),
            compute: FastMap::default(),
            compute_pipelines: FastMap::default(),
            stride: (device.limits().min_uniform_buffer_offset_alignment as u64).max(64),
        }
    }

    fn compute_layouts(&mut self, device: &wgpu::Device, format: wgpu::TextureFormat) -> &ComputeLayouts {
        self.compute.entry(format).or_insert_with(|| {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("space3d ibl bake (compute)"),
                source: wgpu::ShaderSource::Wgsl(
                    format!(
                        "{}\n{}",
                        include_str!("shaders/ibl_bake.wgsl"),
                        include_str!("shaders/ibl_bake_compute.wgsl").replace("S3D_BAKE_FORMAT", storage_wgsl(format))
                    )
                    .into(),
                ),
            });
            let cs = wgpu::ShaderStages::COMPUTE;
            let cube_bgl = bake_bgl(device, false, cs, Some(format));
            let flat_bgl = bake_bgl(device, true, cs, Some(format));
            ComputeLayouts {
                cube_layout: pipeline_layout(device, &cube_bgl),
                flat_layout: pipeline_layout(device, &flat_bgl),
                module,
                cube_bgl,
                flat_bgl,
            }
        })
    }

    /// Turn a plan into a job: one uniform buffer with every step's parameters, one bind group
    /// per source view for render steps and one per compute step (its output view).
    pub fn finish(&mut self, device: &wgpu::Device, plan: Plan) -> Job {
        use wgpu::util::DeviceExt;
        if plan.steps.is_empty() {
            return Job::default();
        }
        let size = std::mem::size_of::<BakeParams>();
        let mut contents = vec![0u8; self.stride as usize * plan.steps.len()];
        for (i, s) in plan.steps.iter().enumerate() {
            let at = i * self.stride as usize;
            contents[at..at + size].copy_from_slice(bytemuck::bytes_of(&s.params));
        }
        let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("space3d ibl bake params"),
            contents: &contents,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let mut render_groups: Vec<Option<wgpu::BindGroup>> = vec![None; plan.sources.len()];
        let mut steps = Vec::with_capacity(plan.steps.len());
        for (i, s) in plan.steps.into_iter().enumerate() {
            let flat = s.entry.flat();
            if matches!(s.output, Output::Compute(..)) {
                self.compute_layouts(device, s.format);
            }
            let source = &plan.sources[s.source];
            let sampler = if flat { &self.flat_sampler } else { &self.cube_sampler };
            let mut entries = vec![
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &buffer,
                        offset: 0,
                        size: wgpu::BufferSize::new(size as u64),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: if flat { 3 } else { 1 },
                    resource: wgpu::BindingResource::TextureView(source),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ];
            let bind_group = match &s.output {
                Output::Render(_) => render_groups[s.source]
                    .get_or_insert_with(|| {
                        device.create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("space3d ibl bake"),
                            layout: if flat { &self.flat_bgl } else { &self.cube_bgl },
                            entries: &entries,
                        })
                    })
                    .clone(),
                Output::Compute(view, _) => {
                    entries.push(wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(view),
                    });
                    let layouts = &self.compute[&s.format];
                    device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("space3d ibl bake (compute)"),
                        layout: if flat { &layouts.flat_bgl } else { &layouts.cube_bgl },
                        entries: &entries,
                    })
                }
            };
            steps.push(Step {
                entry: s.entry,
                format: s.format,
                bind_group,
                offset: (i as u64 * self.stride) as u32,
                output: s.output,
            });
        }
        Job { steps, next: 0 }
    }

    fn pipeline(&mut self, device: &wgpu::Device, entry: Entry, format: wgpu::TextureFormat) -> &wgpu::RenderPipeline {
        let (module, cube_layout, flat_layout) = (&self.fragment, &self.cube_layout, &self.flat_layout);
        self.pipelines.entry((entry, format)).or_insert_with(|| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("space3d ibl bake"),
                layout: Some(if entry.flat() { flat_layout } else { cube_layout }),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs_fullscreen"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some(entry.fragment()),
                    compilation_options: Default::default(),
                    targets: &[Some(format.into())],
                }),
                multiview_mask: None,
                cache: space3d_pipeline_cache::of(device).as_ref(),
            })
        })
    }

    fn compute_pipeline(
        &mut self,
        device: &wgpu::Device,
        entry: Entry,
        format: wgpu::TextureFormat,
    ) -> &wgpu::ComputePipeline {
        if !self.compute_pipelines.contains_key(&(entry, format)) {
            let layouts = self.compute_layouts(device, format);
            let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("space3d ibl bake (compute)"),
                layout: Some(if entry.flat() {
                    &layouts.flat_layout
                } else {
                    &layouts.cube_layout
                }),
                module: &layouts.module,
                entry_point: Some(entry.compute()),
                compilation_options: Default::default(),
                cache: space3d_pipeline_cache::of(device).as_ref(),
            });
            self.compute_pipelines.insert((entry, format), pipeline);
        }
        &self.compute_pipelines[&(entry, format)]
    }

    /// Record up to `max` steps of `job`: a render pass per fragment step, one compute pass
    /// per run of compute steps. Returns the steps recorded.
    pub fn record(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        job: &mut Job,
        max: u32,
        timer: &mut PassTimer<'_>,
    ) -> u32 {
        let mut n = 0;
        while n < max && !job.done() {
            if let Output::Render(target) = &job.steps[job.next].output {
                let step = &job.steps[job.next];
                let pipeline = self.pipeline(device, step.entry, step.format);
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("space3d ibl bake"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: target,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    timestamp_writes: timer.render(),
                    ..Default::default()
                });
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, &step.bind_group, &[step.offset]);
                pass.draw(0..3, 0..1);
                drop(pass);
                job.next += 1;
                n += 1;
                continue;
            }
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("space3d ibl bake"),
                timestamp_writes: timer.compute(),
            });
            while n < max && !job.done() {
                let step = &job.steps[job.next];
                let Output::Compute(_, groups) = step.output else {
                    break;
                };
                pass.set_pipeline(self.compute_pipeline(device, step.entry, step.format));
                pass.set_bind_group(0, &step.bind_group, &[step.offset]);
                pass.dispatch_workgroups(groups[0], groups[1], groups[2]);
                job.next += 1;
                n += 1;
            }
        }
        if job.done() {
            // Release the views, bind groups and parameters of a finished job.
            *job = Job::default();
        }
        n
    }
}
