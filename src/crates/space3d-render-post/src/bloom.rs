//! Bloom (graphics spec §5.2 PO1; design-post §5.3): chain sizing, the per-pass uniforms, the
//! pipelines and the CPU mirror of the soft threshold. `shaders/post/bloom.wgsl` holds the
//! passes; [`super::PostState`] plans the chain per post group and records it before the
//! composite, which adds level 0 after exposure (graphics spec §1.9).
//!
//! A post group's chain is one pooled texture (`TexturePool`, per-level views) of
//! `GraphicsCaps::bloom_format`: level 0 has the reference chain's heights (half the rect at
//! 1080p, capped at `Bloom::max_mip_height`; [`chain_size`]); every further level halves it.
//! Passes: one prefilter (S → exactly half the rect: exposure, soft threshold and the firefly
//! limit per pixel, then a 3 × 3 tent),
//! an area resample of its output into level 0 when level 0 is smaller (720p, 1440p, 4K, …;
//! never larger: 900p or High's 720 cap at 1080p use the half rect as level 0), `mips − 1`
//! downsamples and `mips − 1` upsamples blended by `scatter` — 11 render passes for the default
//! 6 levels at 1080p, 10 (with the resample) for the 5 of 720p. A rect shorter than
//! `Bloom::min_rect_height` gets no chain. Long chains on discrete Vulkan GPUs
//! with compact storage batch their downsamples into one compute pass.

use super::PostEncode;
use super::api::Bloom;
use crate::gpu::{TrackedBuffer, Uploader};
use crate::handles::FastMap;
use crate::node::FULLSCREEN_WGSL;
use crate::output::OUTPUT_WGSL;
use crate::pool::PoolDesc;
use bytemuck::{Pod, Zeroable};
#[cfg(test)]
use glam::Vec3;
use std::borrow::Cow;

/// Source of the bloom passes (`shaders/post/bloom.wgsl`, after the output helpers and the
/// full-screen triangle).
pub(crate) const BLOOM_WGSL: &str = include_str!("shaders/bloom.wgsl");

pub(crate) fn bloom_source() -> String {
    format!("{OUTPUT_WGSL}\n{FULLSCREEN_WGSL}\n{BLOOM_WGSL}")
}

/// Most levels a chain has (`Bloom::mip_count` is clamped to 1..=8).
pub(crate) const MAX_MIPS: u32 = 8;

/// Uniform slots of a chain with `mips` levels: the prefilter, the resample (when `resample`),
/// the downsamples and the upsamples.
pub(crate) const fn pass_count(mips: u32, resample: bool) -> u32 {
    2 * mips - 1 + resample as u32
}

/// Matches `BloomPass` in bloom.wgsl: one aligned uniform slot per pass.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuBloomPass {
    /// Source rect in pixels of the source texture (prefilter: the post group's rect in `S`;
    /// chain passes: the whole source level).
    pub src_rect: [f32; 4],
    /// 1 / source width, 1 / source height, tap step in source pixels, exposure multiplier.
    pub src_texel: [f32; 4],
    /// Prefilter: the soft threshold t, t − k, 2k, 0.25 / k (k = t × soft_knee; all 0 but t
    /// for a hard cut). Resample: the destination pixel's box in source pixels (w, h, 0, 0).
    pub threshold: [f32; 4],
    /// x: multiply by 2^E (auto exposure). Resample: y, z = bilinear taps per axis.
    pub flags: [u32; 4],
}

/// A post group's bloom chain: level 0's size, the number of levels, how many of the reference
/// chain's finest levels level 0 stands for and the prefilter's own target ([`chain_size`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ChainSize {
    pub size: (u32, u32),
    pub mips: u32,
    /// Finest levels of the reference chain merged into level 0 (their weights too).
    pub merged: u32,
    /// The prefilter's target, exactly half the rect (rounded up), when level 0 has another
    /// size: an area resample turns it into level 0.
    pub half: Option<(u32, u32)>,
}

/// The chain of a post group whose rect in the scene texture is `rect` (pixels).
///
/// The reference chain has `mip_count` levels (1..=8) of heights `max_mip_height / 2^k`: what a
/// rect of height `2 × max_mip_height` or more gets (half its size, scaled down to the cap, so
/// the cost stays constant at 1440p and 4K). Level `k`'s blur spans the same fraction of the
/// rect at any resolution only if its height does not depend on the rect, so a smaller rect
/// keeps the reference heights too: it drops the `n` finest levels, where `2^n` is the power of
/// two nearest to `max_mip_height / (rect height / 2)`, and level 0 stands for them (resampled
/// to `max_mip_height / 2^n`, within √2 of half the rect, but never above half the rect: the
/// prefilter's resolution, so level 0 is never resampled up; their weights merge into it,
/// [`upsample_blend`]). The halo's size and energy relative to
/// the frame are then the same at 360p, 720p and 1080p (only the tight glow of the merged
/// levels widens), and smaller rects cost less. Levels are then dropped from the coarse end
/// while the smallest one has fewer than 2 pixels on its short side. Level `k` is
/// `max(1, level0 >> k)` (the texture's mip chain).
///
/// The prefilter's tent (3 × 3 pixels per destination pixel) weighs every source pixel alike
/// only at exactly 2× reduction: at 2.67× (720p, 1440p, 360p) or 4× (4K) a fixed footprint
/// leaves gaps, and a 1–2 px bright source gets a full, a double or no halo depending on its
/// position (moving, it blinks). So the prefilter always halves the rect exactly (`half`,
/// rounded up), and when level 0 has another size an area resample makes level 0 from it: each
/// level-0 pixel averages the pixels under its box, fractional ones by their overlap, so every
/// pixel keeps its energy wherever it sits. (Resampling S to twice level 0 before the prefilter
/// instead would keep its footprint at 1080p's fraction of the frame at 1440p and 4K, but a
/// small source split across resampled pixels then thresholds differently at every position:
/// its halo varied by half.)
pub(crate) fn chain_size(rect: (u32, u32), bloom: &Bloom) -> ChainSize {
    let (rw, rh) = (rect.0.max(1), rect.1.max(1));
    let cap = bloom.max_mip_height.max(1);
    let levels = bloom.mip_count.clamp(1, MAX_MIPS);
    let half = rh as f64 / 2.0;
    let merged = if half >= cap as f64 {
        0
    } else {
        ((cap as f64 / half).log2().round().max(0.0) as u32).min(levels - 1)
    };
    let height = ((cap as f64 / (1u64 << merged) as f64).round() as u32).max(1);
    let half_rect = (rw.div_ceil(2), rh.div_ceil(2));
    // Never above the prefilter's half-rect resolution: a bigger level 0 would be resampled up
    // from it, costing a larger target and a pass for no detail (High's 720 cap at 1080p). The
    // levels then stand within √2 of the reference heights (`merged` rounds to the nearest
    // power of two).
    let size = if height >= half_rect.1 {
        half_rect
    } else {
        (((rw as f64 * height as f64 / rh as f64).round() as u32).max(1), height)
    };
    let mut mips = levels - merged;
    while mips > 1 && (size.0 >> (mips - 1)).min(size.1 >> (mips - 1)) < 2 {
        mips -= 1;
    }
    ChainSize {
        size,
        mips,
        merged,
        half: (half_rect != size).then_some(half_rect),
    }
}

/// Bilinear taps per axis that average a box of `b` source pixels: it touches at most
/// `ceil(b) + 1` pixels (an aligned box `ceil(b)`, but rounding can shift it by a hair), two
/// per tap.
pub(crate) fn resample_taps(b: f32) -> u32 {
    ((b.ceil() + 1.0) / 2.0).ceil() as u32
}

/// Blend constant of the upsample into `target` (`dst = src × c + dst × (1 − c)`): `scatter`,
/// and `scatter^(merged + 1)` into level 0, so level 0 keeps the weights of the reference
/// chain's finest levels it stands for (Σ_{k ≤ merged} (1 − s)·s^k = 1 − s^(merged + 1)) and
/// every coarser level keeps its own, (1 − s)·s^k.
pub(crate) fn upsample_blend(scatter: f32, merged: u32, target: u32) -> f32 {
    let s = scatter.clamp(0.0, 1.0);
    if target == 0 { s.powi(merged as i32 + 1) } else { s }
}

/// Size of level `level` of a chain whose level 0 is `size`.
pub(crate) fn level_size(size: (u32, u32), level: u32) -> (u32, u32) {
    ((size.0 >> level).max(1), (size.1 >> level).max(1))
}

/// The soft threshold's uniform constants (t, t − k, 2k, 0.25 / k).
pub(crate) fn threshold_constants(threshold: f32, soft_knee: f32) -> [f32; 4] {
    let t = threshold.max(0.0);
    let k = t * soft_knee.clamp(0.0, 1.0);
    if k > 0.0 {
        [t, t - k, 2.0 * k, 0.25 / k]
    } else {
        [t, t, 0.0, 0.0]
    }
}

/// CPU mirror of `bloom_threshold` in bloom.wgsl: the part of the exposed color `c` that
/// blooms. Below `threshold − knee` nothing, above `threshold + knee` everything above the
/// threshold, a quadratic knee in between (continuous at both ends); scales the whole color by
/// the ratio on its brightest channel.
#[cfg(test)]
pub(crate) fn soft_threshold(c: Vec3, threshold: f32, soft_knee: f32) -> Vec3 {
    let [t, lo, knee2, quad] = threshold_constants(threshold, soft_knee);
    let br = c.max_element();
    let rq = (br - lo).clamp(0.0, knee2);
    let rq = quad * rq * rq;
    c * (rq.max(br - t) / br.max(1e-4))
}

/// Uniforms of every pass of a chain, in recording order: the prefilter, the resample into
/// level 0 (with `chain.half`), the downsamples (into level 1, 2, …) and the upsamples (into
/// level `mips − 2`, …, 0).
///
/// `rect` is the post group's rect in the scene texture of `scene_size`; `chain` the chain
/// ([`chain_size`]); `(exposure, auto)` the linear manual exposure multiplier (the compensation
/// with auto exposure) and whether the prefilter also multiplies by 2^E.
pub(crate) fn passes(
    scene_size: (u32, u32),
    rect: [u32; 4],
    chain: &ChainSize,
    bloom: &Bloom,
    (exposure, auto_exposure): (f32, bool),
    mut emit: impl FnMut(GpuBloomPass),
) {
    let (size, mips) = (chain.size, chain.mips);
    let texel = |(w, h): (u32, u32)| [1.0 / w.max(1) as f32, 1.0 / h.max(1) as f32];
    let [sx, sy] = texel(scene_size);
    // Half a destination texel, in source pixels (the 13-tap downsamples' step; the prefilter
    // always halves and loads its pixels).
    let step = |src_h: f32, dst_h: u32| 0.5 * src_h / dst_h.max(1) as f32;
    let prefiltered = chain.half.unwrap_or(size);
    emit(GpuBloomPass {
        src_rect: [rect[0] as f32, rect[1] as f32, rect[2] as f32, rect[3] as f32],
        src_texel: [sx, sy, step(rect[3] as f32, prefiltered.1), exposure],
        threshold: threshold_constants(bloom.threshold, bloom.soft_knee),
        flags: [u32::from(auto_exposure), 0, 0, u32::from(bloom.fast)],
    });
    if let Some((w, h)) = chain.half {
        // Each level-0 pixel's box in half-resolution pixels.
        let (bx, by) = (w as f32 / size.0.max(1) as f32, h as f32 / size.1.max(1) as f32);
        let [tx, ty] = texel((w, h));
        emit(GpuBloomPass {
            src_rect: [0.0, 0.0, w as f32, h as f32],
            src_texel: [tx, ty, 0.0, 1.0],
            threshold: [bx, by, 0.0, 0.0],
            flags: [0, resample_taps(bx), resample_taps(by), 0],
        });
    }
    let level = |l: u32| {
        let (w, h) = level_size(size, l);
        let [tx, ty] = texel((w, h));
        ([0.0, 0.0, w as f32, h as f32], tx, ty, h)
    };
    for l in 1..mips {
        let (src_rect, tx, ty, src_h) = level(l - 1);
        emit(GpuBloomPass {
            src_rect,
            src_texel: [tx, ty, step(src_h as f32, level_size(size, l).1), 1.0],
            ..GpuBloomPass::zeroed()
        });
    }
    for l in (0..mips - 1).rev() {
        let (src_rect, tx, ty, _) = level(l + 1);
        emit(GpuBloomPass {
            src_rect,
            src_texel: [tx, ty, 1.0, 1.0],
            ..GpuBloomPass::zeroed()
        });
    }
}

/// Which pass a bloom pipeline draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum BloomPassKind {
    Prefilter,
    Resample,
    Down,
    Up,
}

/// Downsamples share a compute pass on long compact HDR chains. Each dispatch
/// has its own usage scope, so a written mip can be sampled by the next one.
/// The prefilter and fixed-function upsample blending stay on the render path.
struct Downsample {
    pipeline: wgpu::ComputePipeline,
    levels: wgpu::BindGroupLayout,
}

impl Downsample {
    fn new(device: &wgpu::Device, params: &wgpu::BindGroupLayout) -> Self {
        let label = Some("space3d bloom down");
        let levels = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label,
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: wgpu::TextureFormat::Rg11b10Ufloat,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label,
            bind_group_layouts: &[Some(params), Some(&levels)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label,
            source: wgpu::ShaderSource::Wgsl(Cow::Owned(bloom_source() + include_str!("shaders/bloom_down.wgsl"))),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label,
            layout: Some(&layout),
            module: &module,
            entry_point: Some("cs_down"),
            compilation_options: Default::default(),
            cache: space3d_pipeline_cache::of(device).as_ref(),
        });
        Self { pipeline, levels }
    }

    fn record(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        chain: &crate::pool::PoolTexture,
        plan: &BloomPlan,
        (params_bg, stride): (&wgpu::BindGroup, usize),
        (sources, frame): (&mut SourceGroups, u64),
    ) {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("space3d bloom down"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        for level in 1..plan.mips {
            let key = (3, chain.generation, u64::from(level));
            let (bg, used) = sources.entry(key).or_insert_with(|| {
                let entry = |binding, l: u32| wgpu::BindGroupEntry {
                    binding,
                    resource: wgpu::BindingResource::TextureView(&chain.mips[l as usize]),
                };
                let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("space3d bloom mip pair"),
                    layout: &self.levels,
                    entries: &[entry(0, level - 1), entry(2, level)],
                });
                (bg, frame)
            });
            *used = frame;
            let slot = (plan.first_slot + u32::from(plan.half.is_some()) + level) as usize;
            pass.set_bind_group(0, params_bg, &[(slot * stride) as u32]);
            pass.set_bind_group(1, &*bg, &[]);
            let (w, h) = level_size(plan.size, level);
            pass.dispatch_workgroups(w.div_ceil(8), h.div_ceil(8), 1);
        }
    }
}

/// The bloom pipelines of one chain format.
pub(crate) struct BloomPipelines {
    pub prefilter: wgpu::RenderPipeline,
    pub resample: wgpu::RenderPipeline,
    pub down: wgpu::RenderPipeline,
    pub up: wgpu::RenderPipeline,
    compute: Option<Downsample>,
}

impl BloomPipelines {
    pub(crate) fn new(
        device: &wgpu::Device,
        module: &wgpu::ShaderModule,
        layout: &wgpu::PipelineLayout,
        format: wgpu::TextureFormat,
        params: Option<&wgpu::BindGroupLayout>,
    ) -> Self {
        let pipeline = |kind: BloomPassKind| {
            let (entry, blend) = match kind {
                BloomPassKind::Prefilter => ("fs_prefilter", None),
                BloomPassKind::Resample => ("fs_resample", None),
                BloomPassKind::Down => ("fs_down", None),
                // dst = src × scatter + dst × (1 − scatter) (scatter = the blend constant).
                BloomPassKind::Up => (
                    "fs_up",
                    Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::Constant,
                            dst_factor: wgpu::BlendFactor::OneMinusConstant,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent::REPLACE,
                    }),
                ),
            };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("space3d bloom"),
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
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: space3d_pipeline_cache::of(device).as_ref(),
            })
        };
        Self {
            prefilter: pipeline(BloomPassKind::Prefilter),
            resample: pipeline(BloomPassKind::Resample),
            down: pipeline(BloomPassKind::Down),
            up: pipeline(BloomPassKind::Up),
            compute: params.map(|bg| Downsample::new(device, bg)),
        }
    }

    pub(crate) fn get(&self, kind: BloomPassKind) -> &wgpu::RenderPipeline {
        match kind {
            BloomPassKind::Prefilter => &self.prefilter,
            BloomPassKind::Resample => &self.resample,
            BloomPassKind::Down => &self.down,
            BloomPassKind::Up => &self.up,
        }
    }
}

/// The bloom shader module.
pub(crate) fn module(device: &wgpu::Device) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("space3d bloom"),
        source: wgpu::ShaderSource::Wgsl(Cow::Owned(bloom_source())),
    })
}

/// A post group's bloom chain this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct BloomPlan {
    /// Per-frame capability, including downlevel overrides.
    pub compact_storage: bool,
    pub format: wgpu::TextureFormat,
    /// Level 0 size and level count.
    pub size: (u32, u32),
    pub mips: u32,
    /// Reference levels merged into level 0 ([`ChainSize::merged`]).
    pub merged: u32,
    /// The prefilter's half-resolution target when level 0 is resampled from it
    /// ([`ChainSize::half`]).
    pub half: Option<(u32, u32)>,
    /// Uniform slot of the first pass (the others follow in recording order).
    pub first_slot: u32,
    pub scatter: f32,
}

impl BloomPlan {
    /// Bytes of the chain (every level) and of the prefilter's half-resolution target.
    pub fn bytes(&self) -> u64 {
        let texel = self.format.block_copy_size(None).unwrap_or(8) as u64;
        let (w, h) = self.half.unwrap_or((0, 0));
        texel * w as u64 * h as u64
            + (0..self.mips)
                .map(|l| {
                    let (w, h) = level_size(self.size, l);
                    texel * w as u64 * h as u64
                })
                .sum::<u64>()
    }

    /// Uniform slots of the chain ([`pass_count`]).
    pub fn passes(&self) -> u32 {
        pass_count(self.mips, self.half.is_some())
    }
}

/// GPU timestamps of a chain: query `begin` at the start of its first pass, `end` at the end of
/// its last one.
pub(crate) struct ChainTimestamps<'a> {
    pub query_set: &'a wgpu::QuerySet,
    pub begin: Option<u32>,
    pub end: Option<u32>,
}

// Limit the CPU/GPU trade to discrete Vulkan. Integrated GPUs and software
// adapters keep the original render path.
fn supports_downsample(device: &wgpu::Device, caps: &crate::caps::GraphicsCaps) -> bool {
    if !caps.compact_hdr_storage {
        return false;
    }
    let info = device.adapter_info();
    let limits = device.limits();
    info.backend == wgpu::Backend::Vulkan
        && info.device_type == wgpu::DeviceType::DiscreteGpu
        && limits.max_compute_invocations_per_workgroup >= 64
        && limits.max_compute_workgroup_size_x >= 8
        && limits.max_compute_workgroup_size_y >= 8
}

type SourceGroups = FastMap<(u8, u64, u64), (wgpu::BindGroup, u64)>;

/// Bloom resources shared by every post group.
pub(super) struct BloomState {
    /// `GpuBloomPass` of every pass planned this frame, one aligned slot each.
    pub params: TrackedBuffer,
    pub slot: usize,
    /// Slots written this frame.
    pub slots: u32,
    compute_down: bool,
    /// Group 0: pass uniforms (dynamic offset) + linear-clamp sampler; group 1: the source
    /// level (or `S`) and the exposure texture.
    params_bgl: wgpu::BindGroupLayout,
    source_bgl: wgpu::BindGroupLayout,
    pub(super) layout: wgpu::PipelineLayout,
    pub(super) module: wgpu::ShaderModule,
    pub(super) pipelines: FastMap<wgpu::TextureFormat, BloomPipelines>,
    params_bg: Option<(wgpu::BindGroup, u32)>,
    /// Source bind groups by (0 = scene texture / 1 = pooled chain / 2 = the prefilter's
    /// half-resolution target / 3 = compute mip pair, its generation, the exposure texture's generation for the scene
    /// and the level for the chain), with the frame they were last used.
    pub sources: SourceGroups,
}

impl BloomState {
    pub fn new(device: &wgpu::Device, align: usize, caps: &crate::caps::GraphicsCaps) -> Self {
        let compute_down = supports_downsample(device, caps);
        let mut visibility = wgpu::ShaderStages::FRAGMENT;
        if compute_down {
            visibility |= wgpu::ShaderStages::COMPUTE;
        }
        let params_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("space3d bloom params"),
            entries: &[
                crate::pipeline::uniform_entry(0, visibility, true, std::mem::size_of::<GpuBloomPass>() as u64),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let texture = |binding, filterable| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let source_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("space3d bloom source"),
            entries: &[texture(0, true), texture(1, false)],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("space3d bloom"),
            bind_group_layouts: &[Some(&params_bgl), Some(&source_bgl)],
            immediate_size: 0,
        });
        Self {
            params: TrackedBuffer::new("space3d bloom params", wgpu::BufferUsages::UNIFORM),
            slot: std::mem::size_of::<GpuBloomPass>().next_multiple_of(align),
            slots: 0,
            compute_down,
            params_bgl,
            source_bgl,
            layout,
            module: module(device),
            pipelines: FastMap::default(),
            params_bg: None,
            sources: FastMap::default(),
        }
    }

    pub(super) fn down_params(&self, format: wgpu::TextureFormat) -> Option<&wgpu::BindGroupLayout> {
        (self.compute_down && format == wgpu::TextureFormat::Rg11b10Ufloat).then_some(&self.params_bgl)
    }

    /// The pipelines of a chain in `format` (created on first use).
    pub fn pipelines(&mut self, device: &wgpu::Device, format: wgpu::TextureFormat) -> &BloomPipelines {
        let params = self.down_params(format).cloned();
        let (module, layout) = (&self.module, &self.layout);
        self.pipelines
            .entry(format)
            .or_insert_with(|| BloomPipelines::new(device, module, layout, format, params.as_ref()))
    }

    /// Upload this frame's pass uniforms (after every plan, before any encode).
    pub fn flush(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        up: &mut Uploader,
        sampler: &wgpu::Sampler,
    ) {
        if self.slots == 0 && self.params_bg.is_some() {
            return;
        }
        let mut reallocs = 0;
        self.params
            .ensure_len(std::mem::size_of::<GpuBloomPass>(), &mut reallocs);
        self.params.flush(device, encoder, up);
        let generation = self.params.gpu.generation;
        if self.params_bg.as_ref().is_none_or(|(_, g)| *g != generation) {
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("space3d bloom params"),
                layout: &self.params_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: self.params.buffer(),
                            offset: 0,
                            size: wgpu::BufferSize::new(std::mem::size_of::<GpuBloomPass>() as u64),
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(sampler),
                    },
                ],
            });
            self.params_bg = Some((bg, generation));
        }
    }

    /// Record a post group's chain (prefilter, resample, downsamples, upsamples) from `scene`
    /// (the scene texture, bind groups cached by `scene_generation`) into a pooled texture.
    /// Returns level 0's view and the texture's generation for the composite. `exposure`: the
    /// camera's exposure texture E (auto exposure; any 1×1 texture otherwise) and its generation.
    /// `timestamps`: GPU timestamps written at the start of the first pass and the end of the
    /// last one.
    pub fn encode(
        &mut self,
        cx: &mut PostEncode<'_>,
        (scene, scene_generation): (&wgpu::TextureView, u64),
        plan: &BloomPlan,
        (exposure, exposure_generation): (&wgpu::TextureView, u64),
        frame: u64,
        timestamps: Option<ChainTimestamps<'_>>,
    ) -> Option<(wgpu::TextureView, u64)> {
        use wgpu::TextureUsages as U;
        let (params_bg, _) = self.params_bg.as_ref()?;
        let pipelines = self.pipelines.entry(plan.format).or_insert_with(|| {
            let params =
                (self.compute_down && plan.format == wgpu::TextureFormat::Rg11b10Ufloat).then_some(&self.params_bgl);
            BloomPipelines::new(cx.device, &self.module, &self.layout, plan.format, params)
        });
        // Restrict the switch to long chains like the High and Ultra presets.
        let compute = pipelines
            .compute
            .as_ref()
            .filter(|_| plan.compact_storage && plan.mips >= 7);
        // Unit tests read level 0 back.
        let copy = if cfg!(test) { U::COPY_SRC } else { U::empty() };
        let desc = |size, mips| PoolDesc {
            size,
            format: plan.format,
            mips,
            usage: U::RENDER_ATTACHMENT | U::TEXTURE_BINDING | copy,
        };
        let mut chain_desc = desc(plan.size, plan.mips);
        if compute.is_some() {
            chain_desc.usage |= U::STORAGE_BINDING;
        }
        let index = cx.pool.acquire(cx.device, chain_desc);
        let half = plan.half.map(|size| cx.pool.acquire(cx.device, desc(size, 1)));
        let chain = cx.pool.get(index);
        let half = half.map(|i| cx.pool.get(i));
        let (sources, source_bgl) = (&mut self.sources, &self.source_bgl);
        let last = plan.passes() - 1;
        let resample = u32::from(half.is_some());
        for j in 0..=last {
            // Prefilter into level 0 (or the half-resolution texture, then resample that into
            // level 0), downsample into 1..mips, upsample into mips-2..=0.
            let (kind, source, target) = if j == 0 {
                let target = half.map_or(Target::Level(0), |_| Target::Half);
                (BloomPassKind::Prefilter, Target::Scene, target)
            } else if j <= resample {
                (BloomPassKind::Resample, Target::Half, Target::Level(0))
            } else if j - resample < plan.mips {
                if let Some(down) = compute {
                    if j == resample + 1 {
                        down.record(
                            cx.device,
                            cx.encoder,
                            chain,
                            plan,
                            (params_bg, self.slot),
                            (sources, frame),
                        );
                        cx.stats.compute_passes += 1;
                        cx.stats.compute_dispatches += plan.mips - 1;
                    }
                    continue;
                }
                let l = j - resample;
                (BloomPassKind::Down, Target::Level(l - 1), Target::Level(l))
            } else {
                let target = 2 * plan.mips - 2 - (j - resample);
                (BloomPassKind::Up, Target::Level(target + 1), Target::Level(target))
            };
            let view_of = |t: Target| match t {
                Target::Scene => scene,
                Target::Half => half.map_or(&chain.mips[0], |h| &h.mips[0]),
                Target::Level(l) => &chain.mips[l as usize],
            };
            let key = match source {
                Target::Scene => (0, scene_generation, exposure_generation),
                Target::Half => (2, half.map_or(0, |h| h.generation), 0),
                Target::Level(level) => (1, chain.generation, level as u64),
            };
            let view = view_of(source);
            let bg = sources.entry(key).or_insert_with(|| {
                let bg = cx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("space3d bloom source"),
                    layout: source_bgl,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(exposure),
                        },
                    ],
                });
                (bg, frame)
            });
            bg.1 = frame;
            let load = match kind {
                BloomPassKind::Up => wgpu::LoadOp::Load,
                _ => wgpu::LoadOp::Clear(wgpu::Color::BLACK),
            };
            let mut pass = cx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("space3d bloom"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: view_of(target),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                timestamp_writes: timestamps.as_ref().and_then(|t| {
                    let begin = t.begin.filter(|_| j == 0);
                    let end = t.end.filter(|_| j == last);
                    (begin.is_some() || end.is_some()).then_some(wgpu::RenderPassTimestampWrites {
                        query_set: t.query_set,
                        beginning_of_pass_write_index: begin,
                        end_of_pass_write_index: end,
                    })
                }),
                ..Default::default()
            });
            pass.set_pipeline(pipelines.get(kind));
            pass.set_bind_group(0, params_bg, &[((plan.first_slot + j) as usize * self.slot) as u32]);
            pass.set_bind_group(1, &bg.0, &[]);
            if let (BloomPassKind::Up, Target::Level(target)) = (kind, target) {
                let s = upsample_blend(plan.scatter, plan.merged, target) as f64;
                pass.set_blend_constant(wgpu::Color { r: s, g: s, b: s, a: s });
            }
            pass.draw(0..3, 0..1);
            drop(pass);
            cx.stats.render_passes += 1;
            cx.stats.fullscreen_passes += 1;
            cx.stats.post_passes += 1;
        }
        Some((chain.mips[0].clone(), chain.generation))
    }
}

/// A texture a bloom pass reads or writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    /// The scene texture (the prefilter's source).
    Scene,
    /// The prefilter's half-resolution target ([`ChainSize::half`]).
    Half,
    /// A level of the chain.
    Level(u32),
}

#[cfg(test)]
mod tests;
