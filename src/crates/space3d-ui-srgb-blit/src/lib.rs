#![warn(missing_docs)]
//! Draws the bytes of an sRGB texture into a linear one of the same size.
//!
//! wgpu copies between a format and its sRGB twin, but WebGL2 and GLES 3 cannot: their
//! `glCopyTexSubImage2D` from `SRGB8_ALPHA8` into `RGBA8` fails with `GL_INVALID_OPERATION`,
//! which wgpu does not report, and the target stays empty. Here a full-screen triangle loads
//! the source texel of each pixel and writes it out sRGB-encoded, alpha unchanged, so the
//! target holds the same bytes as the source.

use std::collections::HashMap;

const SHADER: &str = r#"
@group(0) @binding(0) var source: texture_2d<f32>;

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
}

// Loading from an sRGB texture decodes to linear; this encodes it back.
@fragment
fn fs_main(@builtin(position) pixel: vec4<f32>) -> @location(0) vec4<f32> {
    let c = textureLoad(source, vec2<i32>(pixel.xy), 0);
    let low = c.rgb * 12.92;
    let high = 1.055 * pow(c.rgb, vec3<f32>(1.0 / 2.4)) - 0.055;
    return vec4<f32>(select(high, low, c.rgb <= vec3<f32>(0.0031308)), c.a);
}
"#;

const LABEL: Option<&str> = Some("space3d ui srgb blit");

/// The shader and one pipeline per target format. Make one per device and keep it.
pub struct SrgbBlit {
    shader: wgpu::ShaderModule,
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
}

/// The draw of one source into one target, made by [`SrgbBlit::draw`].
pub struct SrgbDraw {
    pipeline: wgpu::RenderPipeline,
    source: wgpu::BindGroup,
    target: wgpu::TextureView,
}

impl SrgbBlit {
    /// Create the shader and layouts on `device`.
    pub fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: LABEL,
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: LABEL,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: LABEL,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        Self {
            shader,
            layout,
            pipeline_layout,
            pipelines: HashMap::new(),
        }
    }

    /// Whether `source` can be drawn: it has `TEXTURE_BINDING` usage, and is an uncompressed,
    /// single-sampled 2D texture of one layer.
    pub fn supports(source: &wgpu::Texture) -> bool {
        source.usage().contains(wgpu::TextureUsages::TEXTURE_BINDING)
            && !source.format().is_compressed()
            && source.dimension() == wgpu::TextureDimension::D2
            && source.depth_or_array_layers() == 1
            && source.sample_count() == 1
    }

    /// The draw of mip 0 of `source` (which [`Self::supports`]) into `target`: a view of a
    /// `RENDER_ATTACHMENT` texture of the same size, in the source's format without the sRGB
    /// suffix. Make it once for a pair: encoding it then needs nothing but the render pass.
    pub fn draw(&mut self, device: &wgpu::Device, source: &wgpu::Texture, target: &wgpu::TextureView) -> SrgbDraw {
        let view = source.create_view(&wgpu::TextureViewDescriptor {
            label: LABEL,
            dimension: Some(wgpu::TextureViewDimension::D2),
            mip_level_count: Some(1),
            array_layer_count: Some(1),
            ..Default::default()
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: LABEL,
            layout: &self.layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            }],
        });
        SrgbDraw {
            pipeline: self.pipeline(device, target.texture().format()),
            source: bind_group,
            target: target.clone(),
        }
    }

    fn pipeline(&mut self, device: &wgpu::Device, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
        let (shader, layout) = (&self.shader, &self.pipeline_layout);
        self.pipelines
            .entry(format)
            .or_insert_with(|| {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: LABEL,
                    layout: Some(layout),
                    vertex: wgpu::VertexState {
                        module: shader,
                        entry_point: Some("vs_main"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: shader,
                        entry_point: Some("fs_main"),
                        compilation_options: Default::default(),
                        targets: &[Some(format.into())],
                    }),
                    primitive: Default::default(),
                    depth_stencil: None,
                    multisample: Default::default(),
                    multiview_mask: None,
                    cache: space3d_pipeline_cache::of(device).as_ref(),
                })
            })
            .clone()
    }
}

impl SrgbDraw {
    /// Record the draw: the target then holds the source's bytes as they are at this point of
    /// `encoder`.
    pub fn encode(&self, encoder: &mut wgpu::CommandEncoder) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: LABEL,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    // The triangle covers every pixel.
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.source, &[]);
        pass.draw(0..3, 0..1);
    }
}
