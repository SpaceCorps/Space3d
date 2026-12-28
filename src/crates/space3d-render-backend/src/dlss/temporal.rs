use super::*;
use crate::{DlssRequest, Material, Mesh3d, RenderAssets, Visibility};
use glam::{Mat4, Vec3};
use space3d_core::{Entity, GlobalTransform, World};
use wgpu::util::DeviceExt;

#[derive(Clone, Copy)]
pub(crate) struct Sample {
    pub camera: Entity,
    pub size: (u32, u32),
    jitter: [f32; 2],
    vp: Mat4,
    reset: bool,
}

impl Sample {
    pub fn projection(self, proj: Mat4) -> Mat4 {
        let [x, y] = self.jitter;
        Mat4::from_translation(Vec3::new(2. * x / self.size.0 as f32, -2. * y / self.size.1 as f32, 0.)) * proj
    }
}

pub(crate) struct Temporal {
    context: Dlss,
    sdk: Sdk,
    motion: Motion,
    last: Option<Sample>,
    generation: u64,
    failed: bool,
    pub pending: Vec<wgpu::CommandBuffer>,
}

impl Temporal {
    pub(crate) async fn start(
        request: DlssRequest,
        config: RendererConfig,
        target: Option<wgpu::SurfaceTarget<'static>>,
    ) -> Result<Renderer, RenderError> {
        let (mut renderer, context, sdk) =
            Dlss::initialize(Uuid::from_u128(request.0), config, target, Quality::Quality).await?;
        renderer.temporal = Some(Self {
            context,
            sdk,
            motion: Motion::new(renderer.device()),
            last: None,
            generation: u64::MAX,
            failed: false,
            pending: Vec::with_capacity(2),
        });
        Ok(renderer)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        world: &World,
        assets: &RenderAssets,
        frame: u64,
        camera: Entity,
        vp: Mat4,
        out: (u32, u32),
    ) -> Option<Sample> {
        if self.failed || !vp.inverse().is_finite() {
            return None;
        }
        let current = self.context.output.texture();
        if (current.width(), current.height()) != out {
            match Dlss::context(
                &self.sdk,
                device,
                queue,
                self.context.owner,
                out.into(),
                Quality::Quality,
            ) {
                Ok(ctx) => {
                    self.context = ctx;
                    self.generation -= 1;
                    self.last = None;
                }
                Err(e) => {
                    tracing::warn!("DLSS resize failed: {e}");
                    self.failed = true;
                    return None;
                }
            }
        }
        let [w, h] = self.context.input_size();
        let reset = self.context.previous.and_then(|n| n.checked_add(1)) != Some(frame)
            || self.last.is_none_or(|p| {
                p.camera != camera || {
                    // A large discontinuity in the center of the image is a camera cut.
                    let center = p.vp * vp.inverse() * glam::Vec4::new(0., 0., 0.999, 1.);
                    center.w <= 0. || center.x.abs().max(center.y.abs()) > center.w
                }
            });
        let sample = Sample {
            camera,
            size: (w, h),
            jitter: self.context.jitter(frame as u32),
            vp,
            reset,
        };
        self.motion.prepare(device, queue, world, assets, sample, self.last);
        Some(sample)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn resolve(
        &mut self,
        device: &wgpu::Device,
        adapter: &wgpu::Adapter,
        encoder: &mut wgpu::CommandEncoder,
        frame: u64,
        sample: Sample,
        color: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        replay: bool,
    ) -> Option<(wgpu::TextureView, u64)> {
        if self.failed {
            return None;
        }
        if !replay {
            let ctx = &mut self.context;
            self.motion.encode(device, encoder, depth, &ctx.motion);
            let commands = ctx.sr.render(
                DlssSuperResolutionRenderParameters {
                    color,
                    depth,
                    motion_vectors: &ctx.motion,
                    #[cfg(feature = "dlss")]
                    exposure: DlssSuperResolutionExposure::Automatic,
                    #[cfg(feature = "dlss")]
                    bias: None,
                    dlss_output: &ctx.output,
                    reset: sample.reset,
                    jitter_offset: sample.jitter,
                    #[cfg(feature = "dlss")]
                    partial_texture_size: Some(ctx.input_size()),
                    #[cfg(feature = "dlss")]
                    motion_vector_scale: Some([1., 1.]),
                },
                encoder,
                adapter,
            );
            let commands = match commands {
                Ok(c) => c,
                Err(err) => {
                    tracing::warn!("DLSS evaluation failed: {err}");
                    self.failed = true;
                    return None;
                }
            };
            // Finish staging uploads before submitting the whole sequence at frame end.
            let scene = std::mem::replace(encoder, device.create_command_encoder(&Default::default()));
            self.pending.extend([scene.finish(), commands]);
            if self.last.is_none() {
                tracing::info!(
                    "DLSS Quality active: {:?} -> {}x{}",
                    sample.size,
                    ctx.output.texture().width(),
                    ctx.output.texture().height()
                );
            }
            ctx.previous = Some(frame);
            self.last = Some(sample);
        }
        (self.context.previous == Some(frame)).then(|| (self.context.output.clone(), self.generation))
    }
}

impl Renderer {
    /// Input size of the most recently resolved DLSS frame, or None for a conventional frame.
    pub fn dlss_input(&self) -> Option<[u32; 2]> {
        let ctx = &self.temporal.as_ref()?.context;
        (ctx.previous == Some(self.frame_index)).then(|| ctx.input_size())
    }
}

type History = std::collections::HashMap<Entity, (crate::MeshHandle, Mat4)>;
struct Motion {
    camera: wgpu::RenderPipeline,
    object: wgpu::RenderPipeline,
    params: wgpu::Buffer,
    previous: History,
    current: History,
    moving: Vec<(crate::arena::ArenaAlloc, [Mat4; 2])>,
    transforms: Vec<[Mat4; 2]>,
    buffer: Option<wgpu::Buffer>,
    arena: Option<(wgpu::Buffer, wgpu::Buffer)>,
}

impl Motion {
    fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::include_wgsl!("motion.wgsl"));
        let pipeline = |objects: bool| {
            let attr0 = wgpu::vertex_attr_array![0=>Float32x3];
            let attr1 = wgpu::vertex_attr_array![1=>Float32x4,2=>Float32x4,3=>Float32x4,4=>Float32x4,5=>Float32x4,6=>Float32x4,7=>Float32x4,8=>Float32x4];
            let layouts = [
                wgpu::VertexBufferLayout {
                    array_stride: crate::arena::VERTEX_SIZE,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &attr0,
                },
                wgpu::VertexBufferLayout {
                    array_stride: 128,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &attr1,
                },
            ]
            .map(Some);
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("DLSS motion"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(if objects { "mesh" } else { "triangle" }),
                    buffers: if objects { &layouts } else { &[] },
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(if objects { "rigid" } else { "reproject" }),
                    targets: &[Some(wgpu::TextureFormat::Rg16Float.into())],
                    compilation_options: Default::default(),
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                cache: space3d_pipeline_cache::of(device).as_ref(),
                multiview_mask: None,
            })
        };
        Self {
            camera: pipeline(false),
            object: pipeline(true),
            params: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("DLSS reprojection"),
                contents: &[0; 208],
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            }),
            previous: Default::default(),
            current: Default::default(),
            moving: vec![],
            transforms: vec![],
            buffer: None,
            arena: None,
        }
    }

    fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        world: &World,
        assets: &RenderAssets,
        s: Sample,
        last: Option<Sample>,
    ) {
        let prev = if s.reset { s.vp } else { last.unwrap_or(s).vp };
        let mut data = [0f32; 52];
        for (dst, m) in data
            .as_chunks_mut::<16>()
            .0
            .iter_mut()
            .zip([s.vp, prev, prev * s.vp.inverse()])
        {
            dst.copy_from_slice(&m.to_cols_array());
        }
        data[48..].copy_from_slice(&[s.size.0 as f32, s.size.1 as f32, s.jitter[0], s.jitter[1]]);
        queue.write_buffer(&self.params, 0, bytemuck::cast_slice(&data));
        self.moving.clear();
        self.current.clear();
        for (id, m, gt, _, vis) in world
            .query::<(Entity, &Mesh3d, &GlobalTransform, &Material, Option<&Visibility>)>()
            .iter()
        {
            if vis == Some(&Visibility::Hidden) {
                continue;
            }
            self.current.insert(id, (m.0, gt.0));
            if !s.reset
                && let Some(&(mesh, old)) = self.previous.get(&id)
                && mesh == m.0
                && old != gt.0
                && let Some((gpu, _)) = assets.gpu_mesh(mesh)
            {
                self.moving.push((gpu.alloc, [gt.0, old]));
            }
        }
        std::mem::swap(&mut self.current, &mut self.previous);
        self.arena = assets.arena.vertex.clone().zip(assets.arena.index.clone());
        if self.moving.is_empty() {
            return;
        }
        self.moving.sort_unstable_by_key(|(a, _)| a.first_index);
        self.transforms.clear();
        self.transforms.extend(self.moving.iter().map(|(_, m)| *m));
        let bytes = bytemuck::cast_slice(&self.transforms);
        if self.buffer.as_ref().is_none_or(|b| b.size() < bytes.len() as u64) {
            self.buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("DLSS moving meshes"),
                size: bytes.len().next_power_of_two() as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        queue.write_buffer(self.buffer.as_ref().unwrap(), 0, bytes);
    }

    fn encode(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        depth: &wgpu::TextureView,
        target: &wgpu::TextureView,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("DLSS velocity"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        let bind = |pipe: &wgpu::RenderPipeline| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("DLSS depth and camera"),
                layout: &pipe.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.params.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(depth),
                    },
                ],
            })
        };
        pass.set_pipeline(&self.camera);
        pass.set_bind_group(0, &bind(&self.camera), &[]);
        pass.draw(0..3, 0..1);
        if let (Some((vb, ib)), Some(inst)) = (&self.arena, &self.buffer)
            && !self.moving.is_empty()
        {
            pass.set_pipeline(&self.object);
            pass.set_bind_group(0, &bind(&self.object), &[]);
            pass.set_vertex_buffer(0, vb.slice(..));
            pass.set_vertex_buffer(1, inst.slice(..));
            pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
            let mut first = 0;
            for batch in self.moving.chunk_by(|a, b| a.0.first_index == b.0.first_index) {
                let a = batch[0].0;
                let end = first + batch.len() as u32;
                pass.draw_indexed(
                    a.first_index..a.first_index + a.index_count,
                    a.base_vertex as i32,
                    first..end,
                );
                first = end;
            }
        }
    }
}
