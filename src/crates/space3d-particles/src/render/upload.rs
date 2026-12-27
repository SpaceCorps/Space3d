//! Texture bindings and uploads for the planned particle frame.

use super::{
    Gpu, GpuDrawParams, GpuParticleView, INSTANCE_SIZE, POINT_SIZE, ParticlesNode, PrepareContext, TexBind, TexKey,
    ensure_buffer, textures, wgpu,
};

impl ParticlesNode {
    /// Create or refresh the GPU resources and upload what changed; returns the bytes uploaded
    /// and the buffers or textures (re)created.
    /// Create the GPU state for this renderer, the built-in textures the layers use and the
    /// bind groups of every texture they sample (before the draws are planned, so a texture
    /// drawn on the first frame is ready then). Returns the textures and bind groups created.
    pub(super) fn prepare_textures(&mut self, ctx: &mut PrepareContext<'_>) -> u32 {
        let device = ctx.device;
        if self.gpu.as_ref().is_none_or(|g| g.renderer != ctx.frame.renderer) {
            self.gpu = Some(Gpu::new(
                device,
                ctx.frame.renderer,
                &ctx.layouts.view,
                &ctx.layouts.scene,
            ));
            self.dirty = true;
            self.strips_dirty = true;
        }
        let Some(gpu) = self.gpu.as_mut() else {
            return 0;
        };
        let mut created = 0;
        for info in &self.layers.info {
            let Some(key) = info.texture else {
                continue;
            };
            let (view, sampler, layered, version) = match key {
                TexKey::Builtin(kind) => {
                    if gpu.tex_bind(key).is_some() {
                        continue;
                    }
                    if !gpu.builtins.iter().any(|b| b.kind == kind) {
                        gpu.builtins.push(textures::create_builtin(device, ctx.queue, kind));
                        created += 1;
                    }
                    let b = gpu.builtins.iter().find(|b| b.kind == kind).expect("created above");
                    (b.view.clone(), gpu.tex_sampler.clone(), b.layered, 0)
                }
                TexKey::Handle(h) => {
                    let Some(t) = ctx.texture(h) else {
                        continue;
                    };
                    if gpu
                        .tex_bind(key)
                        .is_some_and(|b| b.version == t.version && b.layered == t.layered)
                    {
                        continue;
                    }
                    (t.view, t.sampler, t.layered, t.version)
                }
            };
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("space3d particles texture"),
                layout: &gpu.tex_layouts[layered as usize],
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                ],
            });
            created += 1;
            let bind = TexBind {
                key,
                version,
                layered,
                group,
            };
            match gpu.tex_binds.iter_mut().find(|b| b.key == key) {
                Some(b) => *b = bind,
                None => gpu.tex_binds.push(bind),
            }
        }
        created
    }

    pub(super) fn upload(&mut self, ctx: &mut PrepareContext<'_>) -> (u64, u32) {
        let device = ctx.device;
        let Some(gpu) = self.gpu.as_mut() else {
            return (0, 0);
        };
        let (mut bytes, mut created) = (0u64, 0u32);
        let mut rebind = gpu.bind_group.is_none();

        // The curve LUT (only when the effects changed).
        if gpu.lut_version != self.layers.version {
            let rows = self.layers.rows.max(1);
            if gpu.lut.as_ref().is_none_or(|l| l.2 != rows) {
                let texture = device.create_texture(&wgpu::TextureDescriptor {
                    texture_binding_view_dimension: None,
                    label: Some("space3d particles LUT"),
                    size: wgpu::Extent3d {
                        width: crate::effect::LUT_WIDTH,
                        height: rows,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba16Float,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                let view = texture.create_view(&Default::default());
                gpu.lut = Some((texture, view, rows));
                created += 1;
                rebind = true;
            }
            if let Some((texture, _, rows)) = &gpu.lut {
                let data: &[u8] = bytemuck::cast_slice(&self.layers.lut);
                ctx.queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    data,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(crate::effect::LUT_WIDTH * 8),
                        rows_per_image: Some(*rows),
                    },
                    wgpu::Extent3d {
                        width: crate::effect::LUT_WIDTH,
                        height: *rows,
                        depth_or_array_layers: 1,
                    },
                );
                bytes += data.len() as u64;
            }
            gpu.lut_version = self.layers.version;
        }

        // Draw parameters, one aligned slot per render layer.
        let (draw_stride, view_stride) = (gpu.draw_stride, gpu.view_stride);
        if gpu.draws_version != self.layers.version {
            let n = self.layers.params.len().max(1) as u64;
            if ensure_buffer(
                device,
                &mut gpu.draws,
                n * draw_stride,
                wgpu::BufferUsages::UNIFORM,
                "space3d particles draws",
            ) {
                created += 1;
                rebind = true;
            }
            gpu.bytes.clear();
            for p in &self.layers.params {
                gpu.bytes.extend_from_slice(bytemuck::bytes_of(p));
                gpu.bytes
                    .resize(gpu.bytes.len().next_multiple_of(draw_stride as usize), 0);
            }
            if let (Some((buffer, _)), false) = (&gpu.draws, gpu.bytes.is_empty()) {
                ctx.upload(buffer, 0, &gpu.bytes);
                bytes += gpu.bytes.len() as u64;
            }
            gpu.draws_version = self.layers.version;
        }

        // Per-view flags (only the views whose flags changed).
        let n = self.view_uniforms.len().max(1) as u64;
        if ensure_buffer(
            device,
            &mut gpu.views,
            n * view_stride,
            wgpu::BufferUsages::UNIFORM,
            "space3d particles views",
        ) {
            created += 1;
            rebind = true;
            gpu.view_mirror.clear();
        }
        if let Some((buffer, _)) = &gpu.views {
            for (i, u) in self.view_uniforms.iter().enumerate() {
                if gpu.view_mirror.get(i) != Some(u) {
                    ctx.upload(buffer, i as u64 * view_stride, bytemuck::bytes_of(u));
                    bytes += std::mem::size_of::<GpuParticleView>() as u64;
                    if i < gpu.view_mirror.len() {
                        gpu.view_mirror[i] = *u;
                    } else {
                        gpu.view_mirror.push(*u);
                    }
                }
            }
        }

        // Instances (only after a repack).
        if self.dirty {
            let size = self.instances.len() as u64 * INSTANCE_SIZE;
            if ensure_buffer(
                device,
                &mut gpu.instances,
                size,
                wgpu::BufferUsages::VERTEX,
                "space3d particles instances",
            ) {
                created += 1;
            }
            if let (Some((buffer, _)), true) = (&gpu.instances, size > 0) {
                ctx.upload(buffer, 0, bytemuck::cast_slice(&self.instances));
                bytes += size;
            }
            self.dirty = false;
        }

        // CPU-sorted instances of `ByDistance` layers (only when they changed).
        let sorted: &[u8] = bytemuck::cast_slice(&self.sorted_instances);
        if sorted != bytemuck::cast_slice::<_, u8>(&self.sorted_uploaded) {
            let size = sorted.len() as u64;
            if ensure_buffer(
                device,
                &mut gpu.sorted,
                size,
                wgpu::BufferUsages::VERTEX,
                "space3d particles sorted instances",
            ) {
                created += 1;
            }
            if let (Some((buffer, _)), true) = (&gpu.sorted, size > 0) {
                ctx.upload(buffer, 0, sorted);
                bytes += size;
            }
            self.sorted_uploaded.clear();
            self.sorted_uploaded.extend_from_slice(&self.sorted_instances);
        }

        // Ribbon and beam points (rebuilt every frame there are any).
        if self.strips_dirty {
            let size = self.strip_points.len() as u64 * POINT_SIZE;
            if ensure_buffer(
                device,
                &mut gpu.strips,
                size,
                wgpu::BufferUsages::VERTEX,
                "space3d particles strips",
            ) {
                created += 1;
            }
            if let (Some((buffer, _)), true) = (&gpu.strips, size > 0) {
                ctx.upload(buffer, 0, bytemuck::cast_slice(&self.strip_points));
                bytes += size;
            }
            self.strips_dirty = false;
        }

        if rebind && let (Some((_, lut, _)), Some((draws, _)), Some((views, _))) = (&gpu.lut, &gpu.draws, &gpu.views) {
            gpu.bind_group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("space3d particles"),
                layout: &gpu.bind_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(lut),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&gpu.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: views,
                            offset: 0,
                            size: wgpu::BufferSize::new(std::mem::size_of::<GpuParticleView>() as u64),
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: draws,
                            offset: 0,
                            size: wgpu::BufferSize::new(std::mem::size_of::<GpuDrawParams>() as u64),
                        }),
                    },
                ],
            }));
        }
        (bytes, created)
    }
}
