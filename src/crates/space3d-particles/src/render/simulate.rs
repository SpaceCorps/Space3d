//! Simulation replay and draw-item construction on the chosen backend.

use super::{
    BridgeInput, GpuInput, GpuSim, PARTICLE_SIZE, PackInput, Particle, ParticleBackend, ParticleEffects,
    ParticleRuntime, ParticleSettings, ParticlesNode, PrepareContext, RenderNodes, Simulated, StripInput, Time, layers,
    pack, pack_bridges, resolve_backend, strips, update_poses, wgpu,
};

impl ParticlesNode {
    /// Replay the log on the frame's backend and build the draw items; publishes nothing.
    pub(super) fn simulate(&mut self, ctx: &mut PrepareContext<'_>, rebuilt: bool) -> Option<Simulated> {
        let settings = ctx.resources.get::<ParticleSettings>().cloned().unwrap_or_default();
        if !ctx.resources.contains::<ParticleRuntime>() {
            return None;
        }
        if settings.soft_particles != self.soft {
            self.soft = settings.soft_particles;
            if let Some(nodes) = ctx.resources.get_mut::<RenderNodes>() {
                nodes.invalidate();
            }
        }
        // Device lost: the CPU backend carries on until the renderer is recreated.
        let compute = ctx.graphics.compute && !ctx.frame.device_lost;
        let backend = resolve_backend(settings.backend, Some(compute));
        if settings.backend == ParticleBackend::Gpu && backend == ParticleBackend::Cpu && !self.warned_gpu_backend {
            self.warned_gpu_backend = true;
            tracing::warn!("ParticleBackend::Gpu needs compute shaders and indirect draws; simulating on the CPU");
        }
        let switched = self.backend.is_some_and(|b| b != backend);
        if switched && backend == ParticleBackend::Cpu {
            // The GPU pool cannot be read back without waiting: the live particles are dropped.
            self.sim.pool.fill(Particle::default());
        }
        self.backend = Some(backend);
        let dt = ctx
            .resources
            .get::<Time>()
            .map_or(0.0, |t| t.fixed_delta_secs() * settings.time_scale.max(0.0));
        let extrapolate = if settings.extrapolate {
            ctx.frame.alpha * dt
        } else {
            0.0
        };
        // The runtime moves out for the frame (no allocation), so the context stays free for
        // uploads and compute passes.
        let mut rt = std::mem::take(&mut ctx.resources.get_mut::<ParticleRuntime>()?.rt);
        let mut out = Simulated {
            settings,
            reallocs: 0,
            ticks: 0,
            alive: 0,
            alive_frame: None,
            dispatches: 0,
            bytes: 0,
        };
        let layers = &self.layers;
        // Textured layers whose texture is not ready yet wait (distortion layers are drawn
        // like the others, in the Distortion slot).
        let ready = |l: &layers::LayerInfo| {
            l.texture
                .is_none_or(|k| self.gpu.as_ref().is_some_and(|g| g.tex_bind(k).is_some()))
        };
        let layer_of = |e: &crate::runtime::Entry| layers.layer(e.effect, e.layer).filter(|l| ready(l)).map(|l| l.pack);
        match backend {
            ParticleBackend::Gpu => {
                if self.gpu_sim.as_ref().is_none_or(|g| g.renderer != ctx.frame.renderer) {
                    self.gpu_sim = Some(GpuSim::new(ctx.device, ctx.frame.renderer));
                }
                update_poses(&mut self.poses, &mut self.moved, &rt, ctx.world);
                let gpu = self.gpu_sim.as_mut().expect("created above");
                let carry = switched.then_some(&self.sim.pool[..]);
                gpu.prepare(
                    ctx,
                    &mut rt,
                    &layer_of,
                    &GpuInput {
                        poses: &self.poses,
                        extrapolate,
                        dt,
                        max_catchup: out.settings.max_catchup_ticks,
                        carry,
                    },
                    &mut self.items,
                    |id| layers.info[id as usize].sorted,
                );
                let s = gpu.stats;
                (out.ticks, out.dispatches, out.bytes, out.reallocs) = (s.ticks, s.dispatches, s.bytes, s.created);
                if let Some((frame, alive)) = gpu.readback.latest {
                    (out.alive, out.alive_frame) = (alive, Some(frame));
                }
                // The simulated particles draw from the GPU pool; the bridges are direct draws.
                self.instances.clear();
            }
            _ => {
                out.reallocs += self.sim.replay(rt.replay_input(), out.settings.max_catchup_ticks);
                out.ticks = self.sim.ticks;
                update_poses(&mut self.poses, &mut self.moved, &rt, ctx.world);
                let has_local = rt.entries.iter().any(|e| e.live && e.sim.local);
                if switched
                    || !self.packed_once
                    || self.sim.ticks > 0
                    || rebuilt
                    || has_local
                    || extrapolate != self.last_extrapolation
                {
                    self.packed_once = true;
                    self.last_extrapolation = extrapolate;
                    pack(
                        &PackInput {
                            rt: &rt,
                            pool: &self.sim.pool,
                            poses: &self.poses,
                            extrapolate,
                        },
                        &layer_of,
                        &mut self.pool_order,
                        &mut self.instances,
                        &mut self.items,
                    );
                    self.packed = (self.instances.len(), self.items.len());
                    self.dirty = true;
                    self.pack_gen += 1;
                } else {
                    // Last frame's bridges go; this frame's follow the same pack.
                    self.instances.truncate(self.packed.0);
                    self.items.truncate(self.packed.1);
                }
                out.alive = self.packed.0 as u32;
                out.alive_frame = Some(ctx.frame.frame);
            }
        }
        // Render-time bridges: world-space emission from each moved emitter's last tick pose
        // to its render pose (both backends; CPU-generated, direct draws).
        let bridges_span = tracing::trace_span!("system", name = "particles.prepare.bridges").entered();
        let bridged = pack_bridges(
            &BridgeInput {
                rt: &rt,
                poses: &self.poses,
                moved: &self.moved,
                dt,
                age: extrapolate,
            },
            &layer_of,
            &mut self.bridge_order,
            &mut self.instances,
            &mut self.items,
        );
        drop(bridges_span);
        if bridged > 0 || self.bridged > 0 {
            self.dirty = true;
            self.pack_gen += 1;
        }
        self.bridged = bridged;
        // Ribbons and beams: rebuilt every frame there are any (they follow the render poses).
        let had = !self.strip_points.is_empty();
        self.segments = 0;
        if let Some(effects) = ctx.resources.get::<ParticleEffects>()
            && (self.layers.has_strips() || had)
        {
            let start = self.items.len();
            self.segments = strips::build(
                &StripInput {
                    rt: &rt,
                    effects,
                    layers: &self.layers,
                    poses: &self.poses,
                    world: ctx.world,
                    extrapolate,
                    budget: out.settings.max_ribbon_segments,
                },
                &mut self.strip_scratch,
                &mut self.strip_points,
                &mut self.items,
            );
            // Strips whose texture is not ready yet wait.
            let (gpu, info) = (self.gpu.as_ref(), &self.layers.info);
            let mut k = start;
            while k < self.items.len() {
                let tex = info[self.items[k].layer as usize].texture;
                if tex.is_some_and(|t| gpu.is_none_or(|g| g.tex_bind(t).is_none())) {
                    self.items.remove(k);
                } else {
                    k += 1;
                }
            }
            self.strips_dirty |= had || !self.strip_points.is_empty();
        }
        out.reallocs += rt.reallocations;
        rt.reallocations = 0;
        if let Some(r) = ctx.resources.get_mut::<ParticleRuntime>() {
            r.rt = rt;
        }
        Some(out)
    }

    /// The backend of the last frame and a copy of its pool (tests; waits for the GPU).
    pub(crate) fn read_pool(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> Option<(ParticleBackend, Vec<Particle>)> {
        match self.backend? {
            ParticleBackend::Gpu => {
                let pool = self.gpu_sim.as_ref()?.pool_buffer()?;
                let size = pool.size();
                let staging = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("space3d particles pool readback (tests)"),
                    size,
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let mut encoder = device.create_command_encoder(&Default::default());
                encoder.copy_buffer_to_buffer(pool, 0, &staging, 0, size);
                queue.submit([encoder.finish()]);
                let slice = staging.slice(..);
                slice.map_async(wgpu::MapMode::Read, |_| {});
                device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
                let data = slice.get_mapped_range().ok()?;
                let pool: Vec<Particle> =
                    bytemuck::cast_slice(&data[..(size / PARTICLE_SIZE * PARTICLE_SIZE) as usize]).to_vec();
                Some((ParticleBackend::Gpu, pool))
            }
            b => Some((b, self.sim.pool.clone())),
        }
    }
}
