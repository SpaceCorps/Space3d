//! Build full-screen pipelines and record the passes of a planned post group.

use super::*;

impl PostState {
    /// Build the composite pipeline for an output target of `format` (`manual_srgb`: the shader
    /// encodes sRGB) ahead of use (`Renderer::prewarm`), with FXAA (Medium), the bloom chains and
    /// the auto-exposure metering of this device's path.
    pub fn prewarm(&mut self, device: &wgpu::Device, format: wgpu::TextureFormat, manual_srgb: bool) {
        let kind = OutputKind::of(format, manual_srgb);
        self.composite_pipeline(device, format, kind, None);
        // FXAA (Medium, the default quality) and the composite into its LDR intermediate.
        self.composite_pipeline(device, LDR_FORMAT, OutputKind::Srgb, None);
        if let Some((path, format)) = MeterPath::of(&self.frame_caps) {
            self.meters.prewarm(device, path, format);
        }
        self.fxaa_pipeline(device, FxaaQuality::Medium, format, kind);
        // The additive chain's format and the energy-conserving one's (see `plan_bloom`).
        for format in [self.caps.bloom_format, self.caps.hdr_format].into_iter().flatten() {
            self.bloom.pipelines(device, format);
        }
    }

    /// The composite pipeline for `format`, `kind` and the grading hook `hook` (created on first
    /// use). A hook composite is validated with naga and built inside error scopes; if it fails
    /// (now, or later when the scopes answer asynchronously) the hook is reported and the plain
    /// composite is used. Returns the key of the pipeline to draw with.
    fn composite_pipeline(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        kind: OutputKind,
        hook: Option<HookKey>,
    ) -> (wgpu::TextureFormat, OutputKind, Option<HookKey>) {
        let key = (format, kind, hook);
        if self.composite.contains_key(&key) {
            return key;
        }
        let Some((handle, version)) = hook else {
            let (module, layout) = (&self.module, &self.layout);
            let p = fullscreen_pipeline(device, layout, module, "fs_composite", format, kind);
            self.composite.insert(key, p);
            return key;
        };
        let Some((_, source)) = self.hooks.get(&handle).filter(|(v, _)| *v == version) else {
            return self.composite_pipeline(device, format, kind, None);
        };
        let module = match self.hook_modules.get(&(handle, version)) {
            Some(m) => Ok(m.clone()),
            None => {
                let src = composite_source_with(Some(source));
                grading::validate_hook_module(&src).map(|()| {
                    device.create_shader_module(wgpu::ShaderModuleDescriptor {
                        label: Some(source.name.as_str()),
                        source: wgpu::ShaderSource::Wgsl(Cow::Owned(src)),
                    })
                })
            }
        };
        let module = match module {
            Ok(m) => m,
            Err(e) => {
                self.hook_failed((handle, version), e);
                return self.composite_pipeline(device, format, kind, None);
            }
        };
        // Backend translation failures are internal errors, not validation errors.
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
        let p = fullscreen_pipeline(device, &self.layout, &module, "fs_composite", format, kind);
        let (internal, validation) = (internal.pop(), validation.pop());
        let mut error = Box::pin(async move {
            match internal.await {
                Some(e) => Some(e.to_string()),
                None => validation.await.map(|e| e.to_string()),
            }
        });
        match futures::FutureExt::now_or_never(&mut error) {
            Some(Some(e)) => {
                self.hook_failed((handle, version), e);
                return self.composite_pipeline(device, format, kind, None);
            }
            Some(None) => {}
            None => self.hook_pending.push(((handle, version), space3d_tasks::spawn(error))),
        }
        self.hook_modules.insert((handle, version), module);
        self.composite.insert(key, p);
        key
    }

    /// The FXAA pipeline for a quality, `format` and `kind` (created on first use).
    fn fxaa_pipeline(
        &mut self,
        device: &wgpu::Device,
        q: FxaaQuality,
        format: wgpu::TextureFormat,
        kind: OutputKind,
    ) -> &wgpu::RenderPipeline {
        let (modules, layout) = (&mut self.fxaa_modules, &self.layout);
        self.fxaa.entry((q, format, kind)).or_insert_with(|| {
            let module = modules.get(device, q);
            fullscreen_pipeline(device, layout, module, "fs_fxaa", format, kind)
        })
    }

    /// Record meter → bloom → composite (→ FXAA) for one post group into the frame encoder: auto
    /// exposure (PO2), bloom (PO1), the composite with the lens effects (PO3), grading (PO4)
    /// and the distortion apply (PO5), FXAA (PO3).
    pub fn encode_group(&mut self, cx: &mut PostEncode<'_>, input: &PostGroupInput<'_>) {
        if self.params_bg.is_none() {
            return;
        }
        let group = self.groups.get(input.index).copied().unwrap_or_default();
        // Auto exposure first: the bloom prefilter and the composite read E.
        let exposure = group.meter.and_then(|plan| {
            let scene = (input.scene, input.scene_generation);
            let e = self
                .meters
                .encode(cx, input.camera, plan, scene, group.scene_rect, input.replay)?;
            for i in 0..self.meters.pooled().len() {
                let (generation, bytes) = self.meters.pooled()[i];
                self.count_target(cx.stats, input.replay, generation, bytes);
            }
            if self.read_exposure
                && !input.replay
                && let Some((texture, format)) = self.meters.texture(input.camera)
            {
                self.readback
                    .record(cx.encoder, input.camera, texture, format, group.compensation);
            }
            Some(e)
        });
        let bloom = group.bloom.and_then(|plan| {
            let scene = (input.scene, input.scene_generation);
            let e = exposure.as_ref().map_or((&self.dummy, 0), |(view, g)| (view, *g));
            let timing = cx.timing;
            let timestamps = timing
                .span("post.bloom", Some(input.camera))
                .map(|(query_set, begin, end)| bloom::ChainTimestamps {
                    query_set,
                    begin: Some(begin),
                    end: Some(end),
                });
            let (view, generation) = self.bloom.encode(cx, scene, &plan, e, self.frame, timestamps)?;
            self.count_target(cx.stats, input.replay, generation, plan.bytes());
            Some((view, generation))
        });
        // With FXAA the composite writes the LDR intermediate L (pooled, the output's size, the
        // same rect) and the FXAA pass writes the output.
        let kind = OutputKind::of(input.output_format, input.output_manual_srgb);
        // (a float output keeps its range through the intermediate too)
        let (ldr_format, ldr_kind, ldr_texel) = match kind {
            OutputKind::Linear => (wgpu::TextureFormat::Rgba16Float, OutputKind::Linear, 8),
            _ => (LDR_FORMAT, OutputKind::Srgb, 4),
        };
        let ldr = group.fxaa.map(|_| {
            let desc = PoolDesc {
                size: input.output_size,
                format: ldr_format,
                mips: 1,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            };
            let index = cx.pool.acquire(cx.device, desc);
            let texture = cx.pool.get(index);
            let bytes = ldr_texel * input.output_size.0 as u64 * input.output_size.1 as u64;
            let (view, generation) = (texture.view.clone(), texture.generation);
            self.count_target(cx.stats, input.replay, generation, bytes);
            (view, generation)
        });
        let (composite_format, composite_kind) = match ldr {
            Some(_) => (ldr_format, ldr_kind),
            None => (input.output_format, kind),
        };
        let composite_key = self.composite_pipeline(cx.device, composite_format, composite_kind, group.hook);
        let lut = group
            .lut
            .and_then(|h| self.luts.get(&h))
            .map(|l| (l.view.clone(), l.generation));
        if let Some(q) = group.fxaa {
            self.fxaa_pipeline(cx.device, q, input.output_format, kind);
        }
        let Some((params_bg, _, _)) = &self.params_bg else {
            return;
        };
        let frame = self.frame;
        let (inputs_bgl, dummy) = (&self.inputs_bgl, &self.dummy);
        let distortion_target = input.distortion.and_then(|_| self.distortion.get(&input.camera));
        let distortion = distortion_target.map_or(0, |t| t.generation);
        if let Some(t) = distortion_target
            && !input.replay
        {
            // Rgba8Unorm: 4 bytes per texel.
            cx.stats.target_bytes += 4 * t.size.0 as u64 * t.size.1 as u64;
        }
        // Exposure and bloom sample the original scene. The full-screen composite
        // samples the reconstructed HDR texture in normalized UVs before UI.
        let source = input.resolved.unwrap_or((input.scene, input.scene_generation));
        let key = (
            source.1,
            distortion,
            bloom.as_ref().map_or(0, |(_, g)| *g),
            exposure.as_ref().map_or(0, |(_, g)| *g),
            lut.as_ref().map_or(0, |(_, g)| *g),
        );
        let entry = |binding, view| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(view),
        };
        let inputs = &mut self.inputs_bgs.entry(key).or_insert_with(|| {
            let bg = cx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("space3d post inputs"),
                layout: inputs_bgl,
                entries: &[
                    entry(0, source.0),
                    entry(1, bloom.as_ref().map_or(dummy, |(view, _)| view)),
                    entry(2, exposure.as_ref().map_or(dummy, |(view, _)| view)),
                    entry(3, lut.as_ref().map_or(dummy, |(view, _)| view)),
                    entry(4, input.distortion.unwrap_or(dummy)),
                    // Never L: the composite renders into it.
                    entry(5, dummy),
                ],
            });
            (bg, frame)
        });
        inputs.1 = frame;
        let output_load = if input.output_clear {
            wgpu::LoadOp::Clear(wgpu::Color::BLACK)
        } else {
            wgpu::LoadOp::Load
        };
        let offsets = [(input.index * self.slot) as u32, self.seeds.offset(input.index, frame)];
        let (composite_target, composite_load) = match &ldr {
            Some((view, _)) => (view, wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)),
            None => (input.output, output_load),
        };
        let pipeline = &self.composite[&composite_key];
        let pass = FullscreenPass {
            label: "space3d composite",
            scope: ("post.composite", input.camera),
            target: composite_target,
            load: composite_load,
            viewport: input.output_viewport,
            scissor: input.output_rect,
        };
        pass.draw(cx, pipeline, params_bg, offsets, &inputs.0);
        let (Some(q), Some((view, generation))) = (group.fxaa, &ldr) else {
            return;
        };
        let fxaa_bg = &mut self.fxaa_bgs.entry(*generation).or_insert_with(|| {
            let bg = cx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("space3d fxaa inputs"),
                layout: inputs_bgl,
                entries: &[
                    entry(0, dummy),
                    entry(1, dummy),
                    entry(2, dummy),
                    entry(3, dummy),
                    entry(4, dummy),
                    entry(5, view),
                ],
            });
            (bg, frame)
        });
        fxaa_bg.1 = frame;
        let pipeline = &self.fxaa[&(q, input.output_format, kind)];
        let pass = FullscreenPass {
            label: "space3d fxaa",
            scope: ("post.fxaa", input.camera),
            target: input.output,
            load: output_load,
            viewport: input.output_viewport,
            scissor: input.output_rect,
        };
        pass.draw(cx, pipeline, params_bg, offsets, &fxaa_bg.0);
    }

    /// Count a pooled texture's memory in `RenderStats::target_bytes` once per frame (post
    /// groups of one size share it; replays count nothing).
    fn count_target(&mut self, stats: &mut RenderStats, replay: bool, generation: u64, bytes: u64) {
        if replay || self.counted.contains(&generation) {
            return;
        }
        let capacity = self.counted.capacity();
        self.counted.push(generation);
        stats.cpu_reallocations += u32::from(self.counted.capacity() != capacity);
        stats.target_bytes += bytes;
    }
}

/// A full-screen post pass: its target, load op and the post group's rect.
struct FullscreenPass<'a> {
    label: &'static str,
    /// GPU timing label and camera.
    scope: (&'static str, Entity),
    target: &'a wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
    viewport: [f32; 4],
    scissor: [u32; 4],
}

impl FullscreenPass<'_> {
    /// Record the pass: one full-screen triangle with the group's parameters and seeds
    /// (`offsets`) and `inputs`.
    fn draw(
        &self,
        cx: &mut PostEncode<'_>,
        pipeline: &wgpu::RenderPipeline,
        params: &wgpu::BindGroup,
        offsets: [u32; 2],
        inputs: &wgpu::BindGroup,
    ) {
        let mut pass = cx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(self.label),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: self.target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: self.load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            timestamp_writes: cx.timing.render(self.scope.0, Some(self.scope.1)),
            ..Default::default()
        });
        let [x, y, w, h] = self.viewport;
        pass.set_viewport(x, y, w, h, 0.0, 1.0);
        let [sx, sy, sw, sh] = self.scissor;
        pass.set_scissor_rect(sx, sy, sw, sh);
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, params, &offsets);
        pass.set_bind_group(1, inputs, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        cx.stats.render_passes += 1;
        cx.stats.fullscreen_passes += 1;
        cx.stats.post_passes += 1;
    }
}

/// A post pipeline: the full-screen triangle and fragment `entry` of `module`, writing `format`
/// with the output kind `kind` (`S3D_POST_OUT`).
pub(super) fn fullscreen_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    entry: &str,
    format: wgpu::TextureFormat,
    kind: OutputKind,
) -> wgpu::RenderPipeline {
    let constants = [("S3D_POST_OUT", kind.id())];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(entry),
        layout: Some(layout),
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
            entry_point: Some(entry),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &constants,
                ..Default::default()
            },
            targets: &[Some(format.into())],
        }),
        multiview_mask: None,
        cache: space3d_pipeline_cache::of(device).as_ref(),
    })
}
