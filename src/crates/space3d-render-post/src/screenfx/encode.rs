//! Record the screen-space and ray-traced effects for one post group.

use super::*;

impl ScreenFx {
    /// Record the effects of one post group; returns the HDR color the post chain reads instead
    /// of `S` (pooled: valid until the pool is released after the group) and its generation.
    pub fn encode(&mut self, cx: &mut FxEncode<'_>, input: &FxInput<'_>) -> Option<(wgpu::TextureView, u64)> {
        let mut plan = input.plan;
        if plan.traces() && input.rt.is_none() {
            plan = plan.without_rt(&input.settings);
        }
        if !plan.any() || self.slots >= SLOTS {
            return None;
        }
        let ao_dims = if plan.rt_ao {
            input.scene_size
        } else {
            ao_size(&input.settings.ssao, input.scene_size)
        };
        let mut params = GpuFx::new(&input.settings, plan, input.rect, ao_dims, input.frame);
        if params.lens[0] > 0.0 {
            let current = MotionSample {
                frame: input.frame,
                rect: input.rect,
                view_proj: input.view_proj,
            };
            match self.motion.insert(input.camera, current) {
                Some(prev)
                    if prev.frame + 1 == input.frame
                        && prev.rect == input.rect
                        && prev.view_proj != input.view_proj
                        && prev.view_proj.is_finite() =>
                {
                    params.lens_prev_vp = prev.view_proj.to_cols_array_2d();
                }
                _ => params.lens[0] = 0.0,
            }
        }
        // Temporal accumulation of the traced reflections: the history of this camera.
        let mut hist_pair: Option<(wgpu::TextureView, wgpu::TextureView)> = None;
        if plan.rt_refl {
            let size = input.scene_size;
            let fresh = self.history.get(&input.camera).is_none_or(|h| h.size != size);
            if fresh {
                let make = || {
                    cx.device
                        .create_texture(&wgpu::TextureDescriptor {
                            texture_binding_view_dimension: None,
                            label: Some("space3d rt reflection history"),
                            size: wgpu::Extent3d {
                                width: size.0.max(1),
                                height: size.1.max(1),
                                depth_or_array_layers: 1,
                            },
                            mip_level_count: 1,
                            sample_count: 1,
                            dimension: wgpu::TextureDimension::D2,
                            format: REFL_FORMAT,
                            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                            view_formats: &[],
                        })
                        .create_view(&Default::default())
                };
                self.history.insert(
                    input.camera,
                    ReflHistory {
                        size,
                        views: [make(), make()],
                        prev: 0,
                        prev_vp: input.view_proj,
                        last_used: input.frame,
                        valid: false,
                    },
                );
                cx.stats.target_bytes += 16 * size.0 as u64 * size.1 as u64;
            }
            let h = self.history.get_mut(&input.camera).expect("inserted");
            // A history older than a frame (the camera skipped some) is not reprojected.
            let continuous = h.valid && h.last_used + 1 >= input.frame;
            let moved = h.prev_vp != input.view_proj;
            params.rt_prev_vp = h.prev_vp.to_cols_array_2d();
            params.rt_hist = [
                if continuous { 1.0 } else { 0.0 },
                if moved { 0.35 } else { 0.1 },
                if moved { 1.0 } else { 0.0 },
                0.0,
            ];
            hist_pair = Some((h.views[h.prev].clone(), h.views[1 - h.prev].clone()));
            h.prev = 1 - h.prev;
            h.prev_vp = input.view_proj;
            h.last_used = input.frame;
            h.valid = true;
        }
        let offset = self.slots * SLOT;
        self.slots += 1;
        cx.queue.write_buffer(&self.params, offset, bytemuck::bytes_of(&params));
        let offsets = [input.view_offset];
        let fx_offset = [offset as u32];
        let camera = Some(input.camera);

        // SSAO: raw AO into A, blurred H into B, blurred V back into A.
        let mut ao_view: Option<wgpu::TextureView> = None;
        if plan.ao {
            let desc = PoolDesc {
                size: ao_dims,
                format: AO_FORMAT,
                mips: 1,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            };
            let a = cx.pool.acquire(cx.device, desc);
            let b = cx.pool.acquire(cx.device, desc);
            let (a_view, a_gen) = {
                let t = cx.pool.get(a);
                (t.view.clone(), t.generation)
            };
            let (b_view, b_gen) = {
                let t = cx.pool.get(b);
                (t.view.clone(), t.generation)
            };
            self.count(cx.stats, a_gen, ao_bytes(ao_dims));
            self.count(cx.stats, b_gen, ao_bytes(ao_dims));
            let scale = |r: [u32; 4]| -> [u32; 4] {
                if ao_dims == input.scene_size {
                    return r;
                }
                let x = r[0] / 2;
                let y = r[1] / 2;
                let x1 = (r[0] + r[2]).div_ceil(2).min(ao_dims.0);
                let y1 = (r[1] + r[3]).div_ceil(2).min(ao_dims.1);
                [x, y, x1.saturating_sub(x).max(1), y1.saturating_sub(y).max(1)]
            };
            let rect = scale(input.rect);
            // The traced AO reads true surface normals from the G-buffer when it exists (the
            // depth-derived normal of a small mesh is noise); unlit pixels fall back to depth.
            let ao_gbuf = if plan.rt_ao {
                self.gbuffer(input.camera)
                    .cloned()
                    .unwrap_or_else(|| self.black.clone())
            } else {
                self.black.clone()
            };
            let run = |this: &mut Self,
                       cx: &mut FxEncode<'_>,
                       kind: Kind,
                       label: &'static str,
                       scope: &'static str,
                       src: &wgpu::TextureView,
                       dst: &wgpu::TextureView| {
                this.pipeline(cx.device, kind, AO_FORMAT);
                let bg = this.inputs(
                    cx.device,
                    input.scene,
                    src,
                    &ao_gbuf,
                    &this.black,
                    (&this.black, &this.white, &this.black),
                    input.rt.filter(|_| kind.traced()),
                );
                this.draw(
                    cx,
                    (label, scope, camera),
                    &this.pipelines[&(kind, AO_FORMAT)],
                    dst,
                    (ao_dims, rect, wgpu::LoadOp::Clear(wgpu::Color::WHITE)),
                    (input.view_bind_group, input.depth_bind_group, &bg),
                    (offsets, fx_offset),
                );
            };
            let white = self.white.clone();
            if plan.rt_ao {
                run(self, cx, Kind::RtAo, "space3d rt ao", "post.rt_ao", &white, &a_view);
                cx.stats.rt_passes += 1;
            } else {
                run(self, cx, Kind::Ao, "space3d ssao", "post.ssao", &white, &a_view);
            }
            if params.ao_b[3] > 0.0 {
                run(
                    self,
                    cx,
                    Kind::BlurH,
                    "space3d ssao blur h",
                    if plan.rt_ao { "post.rt_blur" } else { "post.ssao_blur" },
                    &a_view,
                    &b_view,
                );
                run(
                    self,
                    cx,
                    Kind::BlurV,
                    "space3d ssao blur v",
                    if plan.rt_ao { "post.rt_blur" } else { "post.ssao_blur" },
                    &b_view,
                    &a_view,
                );
            }
            ao_view = Some(a_view);
        }

        // Ray-traced sun shadows: the traced visibility into A (R8, full resolution), blurred H into
        // B and V back into A with the depth-aware AO blur (its own parameter slot: the scene
        // size and a small radius); the apply pass swaps it for the shadow map's visibility.
        let mut vis_view: Option<wgpu::TextureView> = None;
        let mut sun_view: Option<wgpu::TextureView> = None;
        if plan.rt_shadow
            && let Some(sun) = self.sun(input.camera).cloned()
            && self.slots < SLOTS
        {
            let mut blur = params;
            blur.ao_b[3] = if params.rt_shadow[0] > 1.0 { 4.0 } else { 3.0 };
            blur.ao_size = [
                input.scene_size.0 as f32,
                input.scene_size.1 as f32,
                1.0 / input.scene_size.0 as f32,
                1.0 / input.scene_size.1 as f32,
            ];
            let blur_offset = self.slots * SLOT;
            self.slots += 1;
            cx.queue
                .write_buffer(&self.params, blur_offset, bytemuck::bytes_of(&blur));
            let blur_offsets = [blur_offset as u32];
            let desc = PoolDesc {
                size: input.scene_size,
                format: AO_FORMAT,
                mips: 1,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            };
            let a = cx.pool.acquire(cx.device, desc);
            let b = cx.pool.acquire(cx.device, desc);
            let (a_view, a_gen) = {
                let t = cx.pool.get(a);
                (t.view.clone(), t.generation)
            };
            let (b_view, b_gen) = {
                let t = cx.pool.get(b);
                (t.view.clone(), t.generation)
            };
            self.count(cx.stats, a_gen, ao_bytes(input.scene_size));
            self.count(cx.stats, b_gen, ao_bytes(input.scene_size));
            let gbuf = self
                .gbuffer(input.camera)
                .cloned()
                .unwrap_or_else(|| self.black.clone());
            #[allow(clippy::type_complexity)]
            let steps: [(
                Kind,
                &'static str,
                &'static str,
                Option<&wgpu::TextureView>,
                &wgpu::TextureView,
                [u32; 1],
            ); 3] = [
                (
                    Kind::RtShadow,
                    "space3d rt shadow",
                    "post.rt_shadow",
                    None,
                    &a_view,
                    fx_offset,
                ),
                (
                    Kind::BlurH,
                    "space3d rt shadow blur h",
                    "post.rt_blur",
                    Some(&a_view),
                    &b_view,
                    blur_offsets,
                ),
                (
                    Kind::BlurV,
                    "space3d rt shadow blur v",
                    "post.rt_blur",
                    Some(&b_view),
                    &a_view,
                    blur_offsets,
                ),
            ];
            for (kind, label, scope, src, dst, offsets_fx) in steps {
                self.pipeline(cx.device, kind, AO_FORMAT);
                let white = self.white.clone();
                let bg = self.inputs(
                    cx.device,
                    input.scene,
                    src.unwrap_or(&white),
                    &gbuf,
                    &self.black,
                    (&sun, &self.white, &self.black),
                    input.rt.filter(|_| kind.traced()),
                );
                self.draw(
                    cx,
                    (label, scope, camera),
                    &self.pipelines[&(kind, AO_FORMAT)],
                    dst,
                    (input.scene_size, input.rect, wgpu::LoadOp::Clear(wgpu::Color::WHITE)),
                    (input.view_bind_group, input.depth_bind_group, &bg),
                    (offsets, offsets_fx),
                );
                cx.stats.rt_passes += 1;
            }
            vis_view = Some(a_view);
            sun_view = Some(sun);
        }

        // SSR: the reflection's contribution into A (signed HDR), blurred H into B, V into A.
        let mut refl_view: Option<wgpu::TextureView> = None;
        if plan.ssr || plan.rt_refl {
            let desc = PoolDesc {
                size: input.scene_size,
                format: REFL_FORMAT,
                mips: 1,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            };
            let a = cx.pool.acquire(cx.device, desc);
            // (The traced reflection always runs the blur pair: radius 0 passes the accumulated
            // history through to the pooled target the apply pass reads.)
            let denoise = params.ssr_b[3] > 0.0 || plan.rt_refl;
            let b = denoise.then(|| cx.pool.acquire(cx.device, desc));
            let bytes = 8 * input.scene_size.0 as u64 * input.scene_size.1 as u64;
            let (a_view, a_gen) = {
                let t = cx.pool.get(a);
                (t.view.clone(), t.generation)
            };
            self.count(cx.stats, a_gen, bytes);
            let gbuf = self
                .gbuffer(input.camera)
                .cloned()
                .unwrap_or_else(|| self.black.clone());
            let clear = wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT);
            let run = |this: &mut Self,
                       cx: &mut FxEncode<'_>,
                       kind: Kind,
                       scope: &'static str,
                       src: &wgpu::TextureView,
                       dst: &wgpu::TextureView| {
                this.pipeline(cx.device, kind, REFL_FORMAT);
                let bg = this.inputs(
                    cx.device,
                    input.scene,
                    src,
                    &gbuf,
                    &this.black,
                    (&this.black, &this.white, &this.black),
                    input.rt.filter(|_| kind.traced()),
                );
                this.draw(
                    cx,
                    ("space3d ssr", scope, camera),
                    &this.pipelines[&(kind, REFL_FORMAT)],
                    dst,
                    (input.scene_size, input.rect, clear),
                    (input.view_bind_group, input.depth_bind_group, &bg),
                    (offsets, fx_offset),
                );
            };
            let white = self.white.clone();
            if plan.rt_refl {
                run(self, cx, Kind::RtRefl, "post.rt_reflect", &white, &a_view);
                cx.stats.rt_passes += 1;
            } else {
                run(self, cx, Kind::Ssr, "post.ssr", &white, &a_view);
            }
            // Accumulate: raw (A) + reprojected history -> the current history target.
            let mut blur_src = a_view.clone();
            if let Some((prev, cur)) = &hist_pair {
                self.pipeline(cx.device, Kind::RtAccum, REFL_FORMAT);
                let bg = self.inputs(
                    cx.device,
                    input.scene,
                    &self.white,
                    &gbuf,
                    &a_view,
                    (&self.black, &self.white, prev),
                    input.rt,
                );
                self.draw(
                    cx,
                    ("space3d rt reflection accumulate", "post.rt_accum", camera),
                    &self.pipelines[&(Kind::RtAccum, REFL_FORMAT)],
                    cur,
                    (input.scene_size, input.rect, clear),
                    (input.view_bind_group, input.depth_bind_group, &bg),
                    (offsets, fx_offset),
                );
                cx.stats.rt_passes += 1;
                blur_src = cur.clone();
            }
            if let Some(b) = b {
                let (b_view, b_gen) = {
                    let t = cx.pool.get(b);
                    (t.view.clone(), t.generation)
                };
                self.count(cx.stats, b_gen, bytes);
                let blur_scope = if plan.rt_refl { "post.rt_blur" } else { "post.ssr_blur" };
                run(self, cx, Kind::ReflBlurH, blur_scope, &blur_src, &b_view);
                run(self, cx, Kind::ReflBlurV, blur_scope, &b_view, &a_view);
            }
            refl_view = Some(a_view);
        }

        // Apply: S -> S'.
        let desc = PoolDesc {
            size: input.scene_size,
            format: input.scene_format,
            mips: 1,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        };
        let out = cx.pool.acquire(cx.device, desc);
        let (out_view, out_gen) = {
            let t = cx.pool.get(out);
            (t.view.clone(), t.generation)
        };
        let texel = input.scene_format.block_copy_size(None).unwrap_or(8) as u64;
        self.count(
            cx.stats,
            out_gen,
            texel * input.scene_size.0 as u64 * input.scene_size.1 as u64,
        );
        self.pipeline(cx.device, Kind::Apply, input.scene_format);
        let bg = self.inputs(
            cx.device,
            input.scene,
            ao_view.as_ref().unwrap_or(&self.white),
            // The apply pass reuses the G-buffer binding for indirect radiance.
            self.gbuffers
                .get(&input.camera)
                .filter(|g| g.last_used == self.frame)
                .and_then(|g| g.indirect.as_ref())
                .unwrap_or(&self.black),
            refl_view.as_ref().unwrap_or(&self.black),
            (
                sun_view.as_ref().unwrap_or(&self.black),
                vis_view.as_ref().unwrap_or(&self.white),
                &self.black,
            ),
            None,
        );
        self.draw(
            cx,
            ("space3d screen fx apply", "post.screenfx", camera),
            &self.pipelines[&(Kind::Apply, input.scene_format)],
            &out_view,
            (
                input.scene_size,
                input.rect,
                wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
            ),
            (input.view_bind_group, input.depth_bind_group, &bg),
            (offsets, fx_offset),
        );
        // The pool and the scene textures count generations separately: tag this one so a
        // composite bind group cached for a scene texture is never taken for it.
        Some((out_view, out_gen | FX_GENERATION))
    }

    fn count(&mut self, stats: &mut RenderStats, generation: u64, bytes: u64) {
        if !self.counted.contains(&generation) {
            self.counted.push(generation);
            stats.target_bytes += bytes;
        }
    }

    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    fn draw(
        &self,
        cx: &mut FxEncode<'_>,
        (label, scope, camera): (&'static str, &'static str, Option<Entity>),
        pipeline: &wgpu::RenderPipeline,
        target: &wgpu::TextureView,
        (size, rect, load): ((u32, u32), [u32; 4], wgpu::LoadOp<wgpu::Color>),
        (view_bg, depth_bg, inputs): (&wgpu::BindGroup, &wgpu::BindGroup, &wgpu::BindGroup),
        (view_offsets, fx_offsets): ([u32; 1], [u32; 1]),
    ) {
        let mut pass = cx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(label),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            timestamp_writes: cx.timing.render(scope, camera),
            ..Default::default()
        });
        pass.set_viewport(0.0, 0.0, size.0 as f32, size.1 as f32, 0.0, 1.0);
        let [x, y, w, h] = rect;
        pass.set_scissor_rect(x, y, w, h);
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, view_bg, &view_offsets);
        pass.set_bind_group(1, depth_bg, &[]);
        pass.set_bind_group(2, inputs, &fx_offsets);
        pass.draw(0..3, 0..1);
        drop(pass);
        cx.stats.render_passes += 1;
        cx.stats.fullscreen_passes += 1;
        cx.stats.post_passes += 1;
        cx.stats.screen_fx_passes += 1;
    }
}

fn ao_bytes(size: (u32, u32)) -> u64 {
    size.0 as u64 * size.1 as u64
}
