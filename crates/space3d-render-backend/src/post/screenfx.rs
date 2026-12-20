//! City effects: fog, SSAO and SSR on the HDR scene color of a post group, before bloom and the
//! composite (`shaders/post/screenfx.wgsl`; docs/graphics/post.md, "City effects").
//!
//! The frame decides per post group whether the effects run ([`plan`]): at least one of them
//! enabled, `FrameMode::Hdr`, not the passthrough group, the settings camera's scene depth
//! available at one sample (multisampled depth is resolved for it, `work::SCREEN_FX`), and for SSR
//! a device with read-only depth plus the camera's G-buffer-lite target, which the frame fills
//! after the scene pass ([`ScreenFx::gbuffer_target`], pass kind `PassKind::GBuffer`).
//!
//! Passes of one group, recorded by [`ScreenFx::encode`] in `finish_group` before the post
//! chain: the AO pass and two blur passes (R8, half resolution by default, pooled), then one
//! apply pass `S → S'` (SSR, SSAO, fog; the pool's `S'` has the scene's format and size, the
//! group's rect is written, the rest cleared). The post chain then reads `S'` instead of `S`.
//! A camera with all three off records none of it and allocates nothing.

use super::api::{Fog, PostProcess, Ssao, Ssr};
use crate::frame::{PoolDesc, TexturePool};
use crate::handles::FastMap;
use crate::node::{FULLSCREEN_WGSL, FrameLayouts, FrameMode, VIEW_WGSL, scene_wgsl_for};
use crate::rt::RtBindings;
use crate::stats::RenderStats;
use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use space3d_core::Entity;

/// Source of the effects (after VIEW_WGSL, the scene group and FULLSCREEN_WGSL).
const SCREENFX_WGSL: &str = include_str!("../shaders/post/screenfx.wgsl");
/// Source of the ray-traced effects (after `SCREENFX_WGSL`, behind `enable wgpu_ray_query;`).
use space3d_rt::RT_WGSL;

/// Format of the AO targets.
pub(crate) const AO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;
/// Format of the SSR contribution targets (signed radiance).
pub(crate) const REFL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Format of the SSR G-buffer-lite: octahedral world normal (rg), roughness (b), F0 (a, 0 = no
/// reflection).
pub(crate) const GBUFFER_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Tag of the generation of the effects' output (see [`ScreenFx::encode`]).
const FX_GENERATION: u64 = 1 << 62;

const SLOT: u64 = 512;
const SLOTS: u64 = 64;

/// Effect bits of `Fx::flags.x` (`FX_*` in screenfx.wgsl).
pub(crate) mod bits {
    pub const FOG: u32 = 1;
    pub const AO: u32 = 2;
    pub const SSR: u32 = 4;
    pub const RT_SHADOW: u32 = 8;
}

/// Matches `Fx` in screenfx.wgsl (368 bytes, one 512-byte slot per group).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuFx {
    pub fog_color: [f32; 4],
    pub fog_shape: [f32; 4],
    pub fog_sun: [f32; 4],
    pub fog_sun_dir: [f32; 4],
    pub fog_sky: [f32; 4],
    pub ao_a: [f32; 4],
    pub ao_b: [f32; 4],
    pub ao_size: [f32; 4],
    pub ssr_a: [f32; 4],
    pub ssr_b: [f32; 4],
    pub ssr_c: [f32; 4],
    pub flags: [u32; 4],
    pub rect: [f32; 4],
    pub rt_shadow: [f32; 4],
    pub rt_refl: [f32; 4],
    pub rt_refl2: [f32; 4],
    pub rt_ao: [f32; 4],
    /// Shadows (2): range, minimum light kept.
    pub rt_shadow2: [f32; 4],
    /// The previous frame's view-projection (temporal accumulation of the traced reflections).
    pub rt_prev_vp: [[f32; 4]; 4],
    /// x: history valid, y: blend factor of the current frame, z: camera moved.
    pub rt_hist: [f32; 4],
}

/// Which effects run for a post group this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FxPlan {
    pub fog: bool,
    /// SSAO or ray-traced AO (`rt_ao`) fills the AO target.
    pub ao: bool,
    pub ssr: bool,
    /// Ray-traced AO replaces the SSAO pass (implies `ao`).
    pub rt_ao: bool,
    /// Ray-traced reflections replace the SSR march (`ssr` is then false; the G-buffer is needed).
    pub rt_refl: bool,
    /// Ray-traced sun shadows (the G-buffer pass also writes the sun's radiance and visibility).
    pub rt_shadow: bool,
}

impl FxPlan {
    /// This plan without its ray-traced effects (no acceleration structure this frame): the
    /// screen-space effects of the same settings run instead, as authored.
    pub fn without_rt(mut self, s: &PostProcess) -> Self {
        self.rt_shadow = false;
        if self.rt_ao {
            self.rt_ao = false;
            self.ao = s.ssao.enabled && s.ssao.intensity > 0.0;
        }
        if self.rt_refl {
            self.rt_refl = false;
            self.ssr = s.ssr.enabled && s.ssr.intensity > 0.0;
        }
        self
    }

    pub fn any(self) -> bool {
        self.fog || self.ao || self.ssr || self.rt_refl || self.rt_shadow
    }
    /// The camera needs its G-buffer-lite this frame.
    pub fn gbuffer(self) -> bool {
        self.ssr || self.rt_refl || self.rt_shadow || self.rt_ao
    }
    /// A pass of the plan traces rays.
    pub fn traces(self) -> bool {
        self.rt_ao || self.rt_refl || self.rt_shadow
    }
}

/// What the effects of `s` can do for a post group in `mode`. `depth`: the settings camera's
/// single-sample scene depth can exist this frame; `ssr_caps`: the device draws the G-buffer
/// pass (read-only depth attachments). `passthrough`: the implicit Ldr group (never).
pub(crate) fn plan(
    s: &PostProcess,
    mode: FrameMode,
    passthrough: bool,
    depth: bool,
    ssr_caps: bool,
    rt_caps: bool,
) -> FxPlan {
    if passthrough || !s.enabled || mode != FrameMode::Hdr || !depth {
        return FxPlan::default();
    }
    // Ray-traced effects need the device's ray queries and the G-buffer pass (read-only depth);
    // where they cannot run, the screen-space effect of the same camera does, as authored.
    let rt_refl = rt_caps && ssr_caps && s.rt.reflections_on();
    let rt_ao = rt_caps && s.rt.ao_on();
    let rt_shadow = rt_caps && ssr_caps && s.rt.shadows_on();
    FxPlan {
        fog: s.fog.enabled,
        ao: rt_ao || (s.ssao.enabled && s.ssao.intensity > 0.0),
        ssr: !rt_refl && s.ssr.enabled && ssr_caps && s.ssr.intensity > 0.0,
        rt_ao,
        rt_refl,
        rt_shadow,
    }
}

fn finite(v: f32, default: f32) -> f32 {
    if v.is_finite() { v } else { default }
}

/// The AO target size for a scene of `scene` pixels.
pub(crate) fn ao_size(ssao: &Ssao, scene: (u32, u32)) -> (u32, u32) {
    ao_size_for(ssao.half_res, scene)
}

/// The AO target size: half of the scene when `half_res`.
pub(crate) fn ao_size_for(half_res: bool, scene: (u32, u32)) -> (u32, u32) {
    if half_res {
        (scene.0.div_ceil(2).max(1), scene.1.div_ceil(2).max(1))
    } else {
        scene
    }
}

impl GpuFx {
    /// Parameters of a group: `rect` is its (clipped) rect in scene pixels, `ao_size` the AO
    /// target size, `frame` the jitter seed of SSR.
    pub fn new(s: &PostProcess, plan: FxPlan, rect: [u32; 4], ao_size: (u32, u32), frame: u64) -> Self {
        let mut p = Self::zeroed();
        let mut flags = 0;
        if plan.fog {
            flags |= bits::FOG;
            let f: &Fog = &s.fog;
            p.fog_color = [f.color.x, f.color.y, f.color.z, finite(f.density, 0.0).max(0.0)];
            p.fog_shape = [
                finite(f.height_falloff, 0.0).max(0.0),
                finite(f.base_height, 0.0),
                finite(f.start_distance, 0.0).max(0.0),
                finite(f.max_opacity, 1.0).clamp(0.0, 1.0),
            ];
            let sun = f.sun_color * finite(f.sun_intensity, 0.0).max(0.0);
            p.fog_sun = [sun.x, sun.y, sun.z, finite(f.sun_exponent, 8.0).max(0.01)];
            let (dir, mode) = match f.sun_direction {
                Some(d) if d.is_finite() && d.length_squared() > 1e-12 => (d.normalize(), 1.0),
                Some(_) => (Vec3::ZERO, 0.0),
                None => (Vec3::ZERO, 2.0),
            };
            let mode = if f.sun_intensity > 0.0 { mode } else { 0.0 };
            p.fog_sun_dir = [dir.x, dir.y, dir.z, mode];
            p.fog_sky = [
                finite(f.sky_amount, 1.0).clamp(0.0, 1.0),
                finite(f.sky_falloff, 3.0).max(0.0),
                0.0,
                0.0,
            ];
        }
        if plan.ao {
            flags |= bits::AO;
            let a = &s.ssao;
            p.ao_a = [
                finite(a.radius, 1.0).max(0.01),
                finite(a.intensity, 1.0).clamp(0.0, 2.0),
                finite(a.power, 1.5).clamp(0.1, 8.0),
                finite(a.bias, 0.05).clamp(0.0, 0.9),
            ];
            p.ao_b = [
                finite(a.max_distance, 150.0).max(1.0),
                a.slices.clamp(1, 4) as f32,
                a.steps.clamp(2, 12) as f32,
                a.blur_radius.min(8) as f32,
            ];
            p.ao_size = [
                ao_size.0 as f32,
                ao_size.1 as f32,
                1.0 / ao_size.0 as f32,
                1.0 / ao_size.1 as f32,
            ];
        }
        if plan.rt_ao {
            // The traced AO shares the blur and apply passes; their parameters come from it.
            let a = &s.rt.ao;
            p.ao_a = [
                finite(a.radius, 2.0).max(0.01),
                finite(a.intensity, 1.0).clamp(0.0, 2.0),
                finite(a.power, 1.5).clamp(0.1, 8.0),
                0.0,
            ];
            p.ao_b = [200.0, 1.0, 2.0, a.blur_radius.min(8) as f32];
        }
        let rt = super::raytracing::RtParams::new(&s.rt);
        if plan.rt_shadow {
            flags |= bits::RT_SHADOW;
        }
        if plan.rt_ao || plan.rt_refl || plan.rt_shadow {
            p.rt_shadow = rt.shadow;
            p.rt_refl = rt.refl;
            p.rt_refl2 = rt.refl2;
            p.rt_refl2[3] = (frame % 64) as f32;
            p.rt_ao = rt.ao;
            p.rt_shadow2 = rt.shadow2;
        }
        if plan.rt_refl {
            // The traced reflection shares the blur and apply passes (SSR's denoise slot).
            flags |= bits::SSR;
            p.ssr_b[3] = rt.refl2[2];
        }
        if plan.ssr {
            flags |= bits::SSR;
            let r: &Ssr = &s.ssr;
            p.ssr_a = [
                finite(r.max_distance, 80.0).max(0.1),
                r.steps.clamp(8, 128) as f32,
                finite(r.thickness, 0.4).max(0.001),
                finite(r.intensity, 1.0).clamp(0.0, 2.0),
            ];
            p.ssr_b = [
                finite(r.max_roughness, 0.55).clamp(0.01, 1.0),
                finite(r.edge_fade, 0.1).clamp(0.0, 0.5),
                (frame % 8) as f32 * 3.7,
                r.denoise.min(4) as f32,
            ];
            p.ssr_c = [
                finite(r.roughness_blur, 1.0).clamp(0.0, 4.0),
                finite(r.stretch, 3.0).clamp(1.0, 16.0),
                finite(r.hdr_boost, 1.0).clamp(0.0, 8.0),
                0.0,
            ];
        }
        p.flags = [flags, 0, 0, 0];
        p.rect = [rect[0] as f32, rect[1] as f32, rect[2] as f32, rect[3] as f32];
        p
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Ao,
    BlurH,
    BlurV,
    Ssr,
    RtAo,
    RtRefl,
    RtShadow,
    RtAccum,
    ReflBlurH,
    ReflBlurV,
    Apply,
}

impl Kind {
    /// Passes of the ray-traced module (they bind the acceleration structure).
    fn traced(self) -> bool {
        matches!(self, Self::RtAo | Self::RtRefl | Self::RtShadow | Self::RtAccum)
    }

    fn entry(self) -> &'static str {
        match self {
            Self::Ao => "fs_ao",
            Self::BlurH => "fs_blur_h",
            Self::BlurV => "fs_blur_v",
            Self::Ssr => "fs_ssr",
            Self::RtAo => "fs_rt_ao",
            Self::RtRefl => "fs_rt_refl",
            Self::RtShadow => "fs_rt_shadow",
            Self::RtAccum => "fs_rt_accum",
            Self::ReflBlurH => "fs_refl_blur_h",
            Self::ReflBlurV => "fs_refl_blur_v",
            Self::Apply => "fs_apply",
        }
    }
}

/// Shader module and layouts of the traced passes: `screenfx.wgsl` + `rt.wgsl` behind
/// `enable wgpu_ray_query;`, group 2 extended by the acceleration structure and tables.
struct RtModule {
    bgl: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
    module: wgpu::ShaderModule,
}

/// A camera's G-buffer-lite target.
struct GBuffer {
    size: (u32, u32),
    view: wgpu::TextureView,
    /// The sun target of the ray-traced shadows (`SUN_FORMAT`), created with the first request.
    sun: Option<wgpu::TextureView>,
    last_used: u64,
}

/// Persistent traced-reflection history of a camera: two targets (read the previous, write the
/// current), swapped every frame.
struct ReflHistory {
    size: (u32, u32),
    views: [wgpu::TextureView; 2],
    /// Index of the target holding the last frame's result.
    prev: usize,
    prev_vp: glam::Mat4,
    last_used: u64,
    valid: bool,
}

/// Encoder and device access of [`ScreenFx::encode`].
pub(crate) struct FxEncode<'a> {
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
    pub encoder: &'a mut wgpu::CommandEncoder,
    pub stats: &'a mut RenderStats,
    pub pool: &'a mut TexturePool,
    pub timing: &'a crate::timing::GpuTimer,
}

/// Inputs of one post group's effects.
pub(crate) struct FxInput<'a> {
    pub camera: Entity,
    pub settings: PostProcess,
    pub plan: FxPlan,
    pub scene: &'a wgpu::TextureView,
    pub scene_format: wgpu::TextureFormat,
    pub scene_size: (u32, u32),
    /// The group's rect in scene pixels, clipped.
    pub rect: [u32; 4],
    /// The settings camera's view bind group (group 0) and the dynamic offset of its `View`.
    pub view_bind_group: &'a wgpu::BindGroup,
    pub view_offset: u32,
    /// Group 1 with the single-sample scene depth bound.
    pub depth_bind_group: &'a wgpu::BindGroup,
    pub frame: u64,
    /// The ray-tracing scene when the plan traces (without it the plan falls back).
    pub rt: Option<&'a RtBindings>,
    /// The settings camera's view-projection this frame.
    pub view_proj: glam::Mat4,
}

/// Pipelines, layouts and the camera G-buffers of the city effects.
pub(crate) struct ScreenFx {
    bgl: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
    module: wgpu::ShaderModule,
    sampler: wgpu::Sampler,
    params: wgpu::Buffer,
    pipelines: FastMap<(Kind, wgpu::TextureFormat), wgpu::RenderPipeline>,
    gbuffers: FastMap<Entity, GBuffer>,
    history: FastMap<Entity, ReflHistory>,
    /// 1×1 stand-ins: AO = 1 (white), G-buffer = 0 (no reflection).
    white: wgpu::TextureView,
    black: wgpu::TextureView,
    /// The ray-traced module, layout and bind group layout (devices with ray queries; built on
    /// first use).
    rt: Option<RtModule>,
    view_bgl: wgpu::BindGroupLayout,
    scene_bgl: wgpu::BindGroupLayout,
    frame: u64,
    /// Parameter slots written this frame.
    slots: u64,
    /// Pooled textures counted this frame (generation → bytes), for `RenderStats::target_bytes`.
    counted: Vec<u64>,
}

fn texel_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    format: wgpu::TextureFormat,
    texel: [u8; 4],
) -> wgpu::TextureView {
    use wgpu::util::DeviceExt;
    let bytes = if format == AO_FORMAT { &texel[..1] } else { &texel[..] };
    device
        .create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                texture_binding_view_dimension: None,
                label: Some("space3d screen fx stand-in"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            bytes,
        )
        .create_view(&Default::default())
}

/// Bindings 0..=5 of group 2 (the parameters, the scene, AO, G-buffer, sampler, reflection).
fn fx_entries() -> Vec<wgpu::BindGroupLayoutEntry> {
    let tex = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    vec![
        wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<GpuFx>() as u64),
            },
            count: None,
        },
        tex(1),
        tex(2),
        tex(3),
        tex(5),
        tex(11),
        tex(12),
        tex(13),
        wgpu::BindGroupLayoutEntry {
            binding: 4,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        },
    ]
}

/// Bindings of group 2 with the ray-tracing scene: the acceleration structure (6), the instance
/// and material tables (7, 8), the mesh arena's vertices and indices (9, 10).
fn rt_entries() -> Vec<wgpu::BindGroupLayoutEntry> {
    let mut e = fx_entries();
    e.push(wgpu::BindGroupLayoutEntry {
        binding: 6,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::AccelerationStructure { vertex_return: false },
        count: None,
    });
    for binding in 7..=10 {
        e.push(wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        });
    }
    e
}

impl ScreenFx {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, layouts: &FrameLayouts, frame: u64) -> Self {
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("space3d screen fx"),
            entries: &fx_entries(),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("space3d screen fx"),
            bind_group_layouts: &[Some(&layouts.view), Some(&layouts.scene), Some(&bgl)],
            immediate_size: 0,
        });
        let source = format!(
            "{VIEW_WGSL}\n{}\n{FULLSCREEN_WGSL}\n{SCREENFX_WGSL}",
            scene_wgsl_for(crate::node::DepthAccess::ReadOnlyAttached)
        );
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("space3d screen fx"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("space3d screen fx"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("space3d screen fx params"),
            size: SLOT * SLOTS,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            bgl,
            layout,
            module,
            sampler,
            params,
            pipelines: FastMap::default(),
            gbuffers: FastMap::default(),
            history: FastMap::default(),
            white: texel_texture(device, queue, AO_FORMAT, [255; 4]),
            black: texel_texture(device, queue, GBUFFER_FORMAT, [0; 4]),
            rt: None,
            view_bgl: layouts.view.clone(),
            scene_bgl: layouts.scene.clone(),
            frame,
            slots: 0,
            counted: Vec::new(),
        }
    }

    /// Start of a renderer frame: forget the frame's parameter slots, evict G-buffers of
    /// cameras not drawn for a while.
    pub fn begin_frame(&mut self, frame: u64) {
        self.frame = frame;
        self.slots = 0;
        self.counted.clear();
        self.gbuffers.retain(|_, g| g.last_used + 3 > frame);
        self.history.retain(|_, h| h.last_used + 3 > frame);
    }

    /// The G-buffer-lite target of `camera` at `size` (created or resized on demand).
    /// The G-buffer-lite and, with `sun`, the second target of the `GBufferSun` pass.
    pub fn gbuffer_targets(
        &mut self,
        device: &wgpu::Device,
        camera: Entity,
        size: (u32, u32),
        sun: bool,
    ) -> (wgpu::TextureView, Option<wgpu::TextureView>) {
        let frame = self.frame;
        let g = self
            .gbuffers
            .get(&camera)
            .filter(|g| g.size == size && (!sun || g.sun.is_some()));
        if g.is_none() {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                texture_binding_view_dimension: None,
                label: Some("space3d ssr g-buffer"),
                size: wgpu::Extent3d {
                    width: size.0.max(1),
                    height: size.1.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: GBUFFER_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            self.gbuffers.insert(
                camera,
                GBuffer {
                    size,
                    view: texture.create_view(&Default::default()),
                    sun: sun.then(|| {
                        device
                            .create_texture(&wgpu::TextureDescriptor {
                                texture_binding_view_dimension: None,
                                label: Some("space3d rt sun g-buffer"),
                                size: wgpu::Extent3d {
                                    width: size.0.max(1),
                                    height: size.1.max(1),
                                    depth_or_array_layers: 1,
                                },
                                mip_level_count: 1,
                                sample_count: 1,
                                dimension: wgpu::TextureDimension::D2,
                                format: crate::pipeline::SUN_FORMAT,
                                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                                view_formats: &[],
                            })
                            .create_view(&Default::default())
                    }),
                    last_used: frame,
                },
            );
        }
        let g = self.gbuffers.get_mut(&camera).expect("inserted");
        g.last_used = frame;
        (g.view.clone(), sun.then(|| g.sun.clone()).flatten())
    }

    /// The camera's sun target written this frame, if any.
    pub fn sun(&self, camera: Entity) -> Option<&wgpu::TextureView> {
        self.gbuffers
            .get(&camera)
            .filter(|g| g.last_used == self.frame)
            .and_then(|g| g.sun.as_ref())
    }

    /// The camera's G-buffer written this frame, if any.
    pub fn gbuffer(&self, camera: Entity) -> Option<&wgpu::TextureView> {
        self.gbuffers
            .get(&camera)
            .filter(|g| g.last_used == self.frame)
            .map(|g| &g.view)
    }

    /// Build the ray-traced module and layouts (once; only on devices with ray queries).
    fn ensure_rt(&mut self, device: &wgpu::Device) {
        if self.rt.is_some() {
            return;
        }
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("space3d rt effects"),
            entries: &rt_entries(),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("space3d rt effects"),
            bind_group_layouts: &[Some(&self.view_bgl), Some(&self.scene_bgl), Some(&bgl)],
            immediate_size: 0,
        });
        let source = format!(
            "enable wgpu_ray_query;
{VIEW_WGSL}
{}
{FULLSCREEN_WGSL}
{SCREENFX_WGSL}
{RT_WGSL}",
            scene_wgsl_for(crate::node::DepthAccess::ReadOnlyAttached)
        );
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("space3d rt effects"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        self.rt = Some(RtModule { bgl, layout, module });
    }

    fn pipeline(&mut self, device: &wgpu::Device, kind: Kind, format: wgpu::TextureFormat) {
        if kind.traced() {
            self.ensure_rt(device);
        }
        let (module, layout) = match (&self.rt, kind.traced()) {
            (Some(rt), true) => (&rt.module, &rt.layout),
            _ => (&self.module, &self.layout),
        };
        self.pipelines.entry((kind, format)).or_insert_with(|| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(kind.entry()),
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
                    entry_point: Some(kind.entry()),
                    compilation_options: Default::default(),
                    targets: &[Some(format.into())],
                }),
                multiview_mask: None,
                cache: None,
            })
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn inputs(
        &self,
        device: &wgpu::Device,
        scene: &wgpu::TextureView,
        ao: &wgpu::TextureView,
        gbuf: &wgpu::TextureView,
        refl: &wgpu::TextureView,
        (sun, vis, hist): (&wgpu::TextureView, &wgpu::TextureView, &wgpu::TextureView),
        rt: Option<&RtBindings>,
    ) -> wgpu::BindGroup {
        let layout = match (&self.rt, rt) {
            (Some(m), Some(_)) => &m.bgl,
            _ => &self.bgl,
        };
        let mut entries = vec![
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &self.params,
                    offset: 0,
                    size: wgpu::BufferSize::new(std::mem::size_of::<GpuFx>() as u64),
                }),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(scene),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(ao),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(gbuf),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::Sampler(&self.sampler),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: wgpu::BindingResource::TextureView(refl),
            },
            wgpu::BindGroupEntry {
                binding: 11,
                resource: wgpu::BindingResource::TextureView(sun),
            },
            wgpu::BindGroupEntry {
                binding: 12,
                resource: wgpu::BindingResource::TextureView(vis),
            },
            wgpu::BindGroupEntry {
                binding: 13,
                resource: wgpu::BindingResource::TextureView(hist),
            },
        ];
        if let Some(rt) = rt {
            entries.extend([
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: rt.tlas.as_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: rt.instances.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: rt.materials.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: rt.vertices.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 10,
                    resource: rt.indices.as_entire_binding(),
                },
            ]);
        }
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("space3d screen fx inputs"),
            layout,
            entries: &entries,
        })
    }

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
            &self.black,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn on() -> PostProcess {
        PostProcess::default()
            .with_fog(Fog::city_haze())
            .with_ssao(Ssao::on())
            .with_ssr(Ssr::on())
    }

    #[test]
    fn gpu_fx_is_368_bytes_and_fits_a_slot() {
        assert_eq!(std::mem::size_of::<GpuFx>(), 368);
        assert!(std::mem::size_of::<GpuFx>() as u64 <= SLOT);
    }

    #[test]
    fn plan_needs_hdr_depth_and_a_real_group() {
        let s = on();
        let all = FxPlan {
            fog: true,
            ao: true,
            ssr: true,
            ..FxPlan::default()
        };
        assert_eq!(plan(&s, FrameMode::Hdr, false, true, true, false), all);
        assert_eq!(
            plan(&s, FrameMode::Hdr, false, true, false, false),
            FxPlan { ssr: false, ..all }
        );
        assert!(!plan(&s, FrameMode::Hdr, false, false, true, false).any(), "no depth");
        assert!(!plan(&s, FrameMode::Hdr, true, true, true, false).any(), "passthrough");
        assert!(
            !plan(&s, FrameMode::Ldr, false, true, true, false).any(),
            "ldr fallback"
        );
        assert!(!plan(&s, FrameMode::Direct, false, true, true, false).any(), "direct");
        let off = PostProcess::default();
        assert!(!plan(&off, FrameMode::Hdr, false, true, true, false).any());
        let disabled = PostProcess { enabled: false, ..on() };
        assert!(!plan(&disabled, FrameMode::Hdr, false, true, true, false).any());
    }

    #[test]
    fn ray_tracing_supersedes_the_screen_space_effects_only_where_it_can_run() {
        use super::super::raytracing::{RayTracing, RtAo, RtReflections};
        let s = on().with_ray_tracing(RayTracing::on());
        // No ray queries on the device: the screen-space plan, exactly as without `rt`.
        assert_eq!(
            plan(&s, FrameMode::Hdr, false, true, true, false),
            plan(&on(), FrameMode::Hdr, false, true, true, false)
        );
        let p = plan(&s, FrameMode::Hdr, false, true, true, true);
        assert!(p.rt_ao && p.rt_refl && p.ao && !p.ssr && p.fog);
        assert!(p.gbuffer() && p.traces());
        // The reflection needs the G-buffer pass (read-only depth): without it SSR is off too.
        let p = plan(&s, FrameMode::Hdr, false, true, false, true);
        assert!(!p.rt_refl && !p.ssr && p.rt_ao);
        // RT alone, no screen-space effect authored.
        let only = PostProcess::default().with_ray_tracing(RayTracing::default().with_ao(RtAo::on()));
        assert!(
            !plan(&only, FrameMode::Hdr, false, true, true, true).any(),
            "master switch is off"
        );
        let only = PostProcess::default().with_ray_tracing(RayTracing {
            enabled: true,
            ..RayTracing::default().with_reflections(RtReflections::on())
        });
        let p = plan(&only, FrameMode::Hdr, false, true, true, true);
        assert!(p.rt_refl && !p.ao && p.any());
        // No acceleration structure this frame: back to what was authored.
        let back = plan(&s, FrameMode::Hdr, false, true, true, true).without_rt(&s);
        assert_eq!(back, plan(&on(), FrameMode::Hdr, false, true, true, false));
        let none = plan(&only, FrameMode::Hdr, false, true, true, true).without_rt(&only);
        assert!(!none.any());
    }

    #[test]
    fn params_pack_the_settings() {
        let s = on().with_fog(Fog {
            sun_direction: Some(Vec3::new(0.0, -2.0, 0.0)),
            ..Fog::city_haze()
        });
        let p = GpuFx::new(
            &s,
            plan(&s, FrameMode::Hdr, false, true, true, false),
            [4, 5, 100, 50],
            (50, 25),
            3,
        );
        assert_eq!(p.flags[0], bits::FOG | bits::AO | bits::SSR);
        assert_eq!(p.fog_sun_dir, [0.0, -1.0, 0.0, 1.0], "explicit direction normalized");
        assert_eq!(p.ao_b[1], 2.0);
        assert_eq!(p.ao_size, [50.0, 25.0, 0.02, 0.04]);
        assert_eq!(p.rect, [4.0, 5.0, 100.0, 50.0]);
        let none = GpuFx::new(&s, FxPlan::default(), [0, 0, 1, 1], (1, 1), 0);
        assert_eq!(none.flags[0], 0);
        assert_eq!(none.fog_color, [0.0; 4]);
        // The view's own sun when none is given; none at all without intensity.
        let own = PostProcess::default().with_fog(Fog::city_haze());
        let p = GpuFx::new(
            &own,
            plan(&own, FrameMode::Hdr, false, true, true, false),
            [0, 0, 1, 1],
            (1, 1),
            0,
        );
        assert_eq!(p.fog_sun_dir[3], 2.0);
        let dark = PostProcess::default().with_fog(Fog::city_haze().with_sun(Vec3::ONE, 0.0, 8.0));
        let p = GpuFx::new(
            &dark,
            plan(&dark, FrameMode::Hdr, false, true, true, false),
            [0, 0, 1, 1],
            (1, 1),
            0,
        );
        assert_eq!(p.fog_sun_dir[3], 0.0);
    }

    #[test]
    fn params_sanitize_non_finite_values() {
        let s = PostProcess::default().with_fog(Fog {
            density: f32::NAN,
            max_opacity: f32::INFINITY,
            ..Fog::city_haze()
        });
        let p = GpuFx::new(
            &s,
            plan(&s, FrameMode::Hdr, false, true, true, false),
            [0, 0, 1, 1],
            (1, 1),
            0,
        );
        assert!(p.fog_color.iter().chain(p.fog_shape.iter()).all(|v| v.is_finite()));
    }

    #[test]
    fn ao_size_halves_on_request() {
        let mut a = Ssao::on();
        assert_eq!(ao_size(&a, (101, 51)), (51, 26));
        a.half_res = false;
        assert_eq!(ao_size(&a, (101, 51)), (101, 51));
    }
}
