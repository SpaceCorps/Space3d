//! Plan the passes and parameters required by each post group.

use super::*;

impl PostState {
    /// Step 6: what a post group needs (bloom, auto exposure, FXAA, distortion, depth). Writes
    /// the group's composite parameters (slot = call order this frame); `assets`: the LUT
    /// textures and grading hook shaders.
    pub fn plan_group(
        &mut self,
        world: &World,
        assets: &RenderAssets,
        group: &PostGroupPlan,
        reallocs: &mut u32,
    ) -> PostGroupNeeds {
        // The Distortion phase's writers are nodes: the frame finds them (`group.distortion`).
        let _ = world;
        let s = &group.settings;
        let effects = !group.passthrough && s.enabled;
        let scene_rect = clip_rect(group.scene_rect, group.scene_size);
        let meter = self.plan_exposure(group, scene_rect, reallocs);
        let bloom = self.plan_bloom(group, meter.is_some(), reallocs);
        // FXAA runs in every mode (display space), never in the passthrough group.
        let fxaa = match s.anti_aliasing {
            AntiAliasing::Fxaa(q) if effects => Some(q),
            _ => None,
        };
        let g = &s.color_grading;
        let lut = g
            .lut
            .filter(|_| effects)
            .and_then(|l| self.plan_lut(assets, &l, reallocs));
        let hook = g
            .shader
            .filter(|_| effects)
            .and_then(|h| self.plan_hook(assets, h, reallocs));
        let capacity = self.groups.capacity();
        self.groups.push(GroupPost {
            bloom,
            fxaa,
            meter,
            scene_rect,
            lut: lut.map(|(handle, _, _)| handle),
            hook,
            compensation: s.exposure,
        });
        *reallocs += u32::from(self.groups.capacity() != capacity);
        let params = GpuPost::new(
            group,
            CompositePlan {
                bloom: bloom.is_some(),
                fxaa: fxaa.is_some(),
                auto_exposure: meter.is_some(),
                lut: lut.map(|(_, n, srgb)| (n, srgb)),
            },
        );
        // Nothing in it changes per frame: a still scene uploads nothing.
        self.params
            .write_at(self.planned * self.slot, bytemuck::bytes_of(&params), reallocs);
        let capacity = self.seeds.current.capacity();
        self.seeds
            .current
            .push(SeedKey::of(params.flags[0], &group.settings.film_grain));
        *reallocs += u32::from(self.seeds.current.capacity() != capacity);
        self.planned += 1;
        PostGroupNeeds {
            bloom: bloom.is_some(),
            auto_exposure: meter.is_some(),
            fxaa: fxaa.is_some(),
            distortion: !group.passthrough && group.settings.enabled && group.settings.distortion.enabled,
            ..Default::default()
        }
    }

    /// The auto-exposure metering of a post group this frame (`rect`: its rect in `S`,
    /// clipped): auto exposure enabled, in Hdr mode (off in the Ldr fallback, warned once; never
    /// in the passthrough group) where `GraphicsCaps::exposure_format` exists. Cameras without
    /// it report their manual exposure to `camera_exposure` (with `read_exposure`).
    fn plan_exposure(&mut self, group: &PostGroupPlan, rect: [u32; 4], reallocs: &mut u32) -> Option<MeterPlan> {
        let s = &group.settings;
        let wanted = !group.passthrough && s.enabled && s.auto_exposure.enabled;
        let path = if !wanted {
            None
        } else if group.mode != FrameMode::Hdr {
            if !self.warned_ldr_exposure {
                self.warned_ldr_exposure = true;
                tracing::warn!("auto exposure is off in the Ldr fallback (no float render targets or HdrMode::Ldr)");
            }
            None
        } else {
            let path = MeterPath::of(&self.frame_caps);
            if path.is_none() && !self.warned_exposure_format {
                self.warned_exposure_format = true;
                tracing::warn!("auto exposure is off: the device renders no float exposure format");
            }
            path
        };
        let Some(path) = path else {
            self.meters.disable(group.camera);
            if self.read_exposure && !group.passthrough {
                self.readback.set(group.camera, s.exposure);
            }
            return None;
        };
        self.metered += 1;
        Some(
            self.meters
                .plan(group.camera, rect, &s.auto_exposure, path, self.delta, reallocs),
        )
    }

    /// A post group's LUT this frame: `(texture, N, sRGB)` for a single-layer N²×N strip that is
    /// uploaded (others are ignored, warned once) with a positive contribution.
    fn plan_lut(
        &mut self,
        assets: &RenderAssets,
        lut: &ColorLut,
        reallocs: &mut u32,
    ) -> Option<(TextureHandle, u32, bool)> {
        if lut.contribution.is_nan() || lut.contribution <= 0.0 {
            return None;
        }
        let t = crate::node::texture_ref(assets, lut.texture)?;
        let n = lut.size;
        if t.layered || !(2..=lut::MAX_SIZE).contains(&n) || t.size != (n * n, n) {
            if !self.warned_luts.contains(&lut.texture) {
                tracing::warn!(
                    size = n,
                    texture = ?t.size,
                    "color grading LUT ignored: the texture must be one N²×N strip of `ColorLut::size` N (2..=64)"
                );
                let capacity = self.warned_luts.capacity();
                self.warned_luts.push(lut.texture);
                *reallocs += u32::from(self.warned_luts.capacity() != capacity);
            }
            return None;
        }
        let tick = self.tick;
        let srgb = t.format.has_srgb_suffix();
        match self.luts.get_mut(&lut.texture) {
            Some(e) if e.version == t.version => e.last_used = tick,
            _ => {
                self.lut_generation += 1;
                let capacity = self.luts.capacity();
                self.luts.insert(
                    lut.texture,
                    LutEntry {
                        version: t.version,
                        view: t.view,
                        generation: self.lut_generation,
                        srgb,
                        size: n,
                        last_used: tick,
                    },
                );
                *reallocs += u32::from(self.luts.capacity() != capacity);
            }
        }
        let e = &self.luts[&lut.texture];
        Some((lut.texture, e.size, e.srgb))
    }

    /// A post group's grading hook this frame: the shader's current version, unless that version
    /// failed to build (identity then).
    fn plan_hook(&mut self, assets: &RenderAssets, handle: ShaderHandle, reallocs: &mut u32) -> Option<HookKey> {
        let e = assets.shaders.get(handle.raw())?;
        match self.hooks.get(&handle) {
            Some((v, _)) if *v == e.version => {}
            _ => {
                let capacity = self.hooks.capacity();
                self.hooks.insert(handle, (e.version, e.shader.clone()));
                *reallocs += u32::from(self.hooks.capacity() != capacity);
                // Older versions' pipelines and modules.
                let version = e.version;
                self.composite
                    .retain(|(_, _, h), _| h.is_none_or(|(hh, v)| hh != handle || v == version));
                self.hook_modules.retain(|(hh, v), _| *hh != handle || *v == version);
            }
        }
        if self.hook_errors.get(&handle).is_some_and(|(v, _)| *v == e.version) {
            return None;
        }
        Some((handle, e.version))
    }

    /// The bloom chain of a post group this frame, its pass uniforms written: bloom enabled
    /// with a non-zero intensity, on a rect at least `min_rect_height` tall, in Hdr mode (off in the Ldr fallback, warned once; never in
    /// the passthrough group) where `GraphicsCaps::bloom_format` exists. `auto_exposure`: the
    /// prefilter also multiplies by 2^E.
    fn plan_bloom(&mut self, group: &PostGroupPlan, auto_exposure: bool, reallocs: &mut u32) -> Option<BloomPlan> {
        let s = &group.settings;
        let b = &s.bloom;
        if group.passthrough || !s.enabled || !b.enabled || b.intensity <= 0.0 {
            return None;
        }
        if group.mode != FrameMode::Hdr {
            if !self.warned_ldr_bloom {
                self.warned_ldr_bloom = true;
                tracing::warn!("bloom is off in the Ldr fallback (no float render targets or HdrMode::Ldr)");
            }
            return None;
        }
        // The energy-conserving composite promises the scene's mean: its chain is
        // `Rgba16Float`. `Rg11b10Ufloat` (5–6 mantissa bits) converts by truncation on some GPUs
        // (Apple), which over the chain's ~9 writes loses about 5 % of the energy (and more of
        // blue) — invisible in an additive glow, whose chain keeps the compact format.
        let format = match b.composite {
            BloomComposite::EnergyConserving => self.frame_caps.hdr_format,
            _ => self.frame_caps.bloom_format,
        }?;
        let rect = clip_rect(group.scene_rect, group.scene_size);
        if rect[3] < b.min_rect_height {
            return None;
        }
        let chain = bloom::chain_size((rect[2], rect[3]), b);
        let first_slot = self.bloom.slots;
        let (params, slot) = (&mut self.bloom.params, self.bloom.slot);
        let mut n = first_slot as usize;
        let exposure = (s.exposure.exp2(), auto_exposure);
        bloom::passes(group.scene_size, rect, &chain, b, exposure, |p| {
            params.write_at(n * slot, bytemuck::bytes_of(&p), reallocs);
            n += 1;
        });
        self.bloom.slots = n as u32;
        Some(BloomPlan {
            compact_storage: self.frame_caps.compact_hdr_storage,
            format,
            size: chain.size,
            mips: chain.mips,
            merged: chain.merged,
            half: chain.half,
            first_slot,
            scatter: b.scatter.clamp(0.0, 1.0),
        })
    }
}
