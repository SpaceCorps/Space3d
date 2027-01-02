//! Shader generation, GPU uniform layouts and the pipeline cache.

use crate::handles::{FastMap, ShaderHandle};
use crate::instance::InstanceLayout;
use crate::output::OutputEncoding;
use crate::shader::CustomShader;
use bytemuck::{Pod, Zeroable};
use std::borrow::Cow;
use std::sync::Arc;

mod build;
mod depth;
#[cfg(any(test, feature = "test-support"))]
pub mod fixtures;
#[cfg(feature = "test-support")]
pub use forward::{GLOBAL_SHADING_STANDARD, GLOBAL_SHADOW_SHIFT, forward_shader, gles3_translation_error};
mod forward;
mod instance;
mod view;
#[cfg(not(target_arch = "wasm32"))]
mod workers;

use build::{Builds, Job, Outcome, SharedModule, Target};
pub use forward::{GpuMaterial, SUN_FORMAT, lighting_globals};
pub use instance::ext_fits;
pub use view::{CLIP_WGSL, GpuDirLight, GpuPointLight, GpuView, MAX_DIR_LIGHTS, MAX_POINT_LIGHTS, VIEW_STRUCTS};

/// Depth buffer format used by every pass.
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// What the depth of a camera's view is cleared to: the far plane (`S3D_FAR_DEPTH` in the shaders).
/// It is reversed, 1 at the near plane. Depth views (shadow maps) run the other way, from 0 near the
/// light to 1.
pub const FAR_DEPTH: f32 = 0.0;
/// Format of the offscreen/capture target and render-target textures.
pub const OFFSCREEN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// Views whose frustums one culling dispatch can read: the `frusta` uniform of cull.wgsl
/// (`CULL_VIEWS * 112` bytes = 7 KiB, a multiple of every allowed uniform offset alignment).
pub const CULL_VIEWS: usize = 64;

/// Frustum of one view (`frusta` in cull.wgsl: 7 × `vec4<f32>` per view): the six planes, then
/// `Frustum::small` (a point and the ratio under which a sphere is too small to draw).
pub type GpuFrustum = [[f32; 4]; 7];

/// Matches `CullParams` in cull.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
pub struct GpuCullParams {
    pub job_start: u32,
    pub job_count: u32,
    pub total_workgroups: u32,
    pub workgroups_x: u32,
    /// First word of the per-workgroup compaction records in the args buffer.
    pub wg_word: u32,
    pub pad: [u32; 3],
}

/// Matches `Job` in cull.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
pub struct GpuCullJob {
    pub sphere: [f32; 4],
    pub src_word: u32,
    pub count: u32,
    pub stride_words: u32,
    pub kind: u32,
    pub t_off: u32,
    pub s_off: u32,
    pub s_kind: u32,
    pub dst_word: u32,
    pub draw: u32,
    pub wg_start: u32,
    /// Frustum of the job's view in the dispatch's `frusta` window (`< CULL_VIEWS`).
    pub view: u32,
    pub pad: u32,
}

/// Matches `CompactParams` in compact.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
pub struct GpuCompactParams {
    pub run_start: u32,
    pub run_count: u32,
    pub workgroups_x: u32,
    pub pad: u32,
}

/// Pipeline "class" bits that come from the material.
pub const CLASS_DOUBLE_SIDED: u8 = 1;
pub use crate::material::CLASS_BLEND;

/// Kind of pass a mesh pipeline draws in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PassKind {
    /// Color pass (the forward shader).
    #[default]
    Forward,
    /// Depth-only pass (shadow maps), vertex stage only.
    Depth,
    /// Depth-only pass with alpha-masked discards.
    DepthMask,
    /// The SSR G-buffer-lite pass (`fs_gbuffer`): normal, roughness and F0 of opaque surfaces
    /// into an `Rgba8Unorm` target, depth-tested (no depth writes) over the scene depth.
    GBuffer,
    /// The G-buffer pass with a second target (`fs_gbuffer_sun`, `Rgba16Float`): the sun's
    /// unshadowed radiance and its shadow-map visibility, for the ray-traced shadows.
    GBufferSun,
    /// G-buffer with indirect radiance for ambient occlusion.
    GBufferAo,
    /// Both the sun and indirect lighting in one depth-tested geometry pass.
    GBufferSunAo,
}

/// `PipelineKey::kinds` bit: the color maps (base color, emissive) are multi-layer arrays
/// (`texture_2d_array`; see [`Pipelines::material_bgl`]).
pub const KIND_COLOR_LAYERED: u8 = 1;
/// `PipelineKey::kinds` bit: the data maps (normal, metallic-roughness, occlusion) are arrays.
pub const KIND_DATA_LAYERED: u8 = 2;

/// Everything that selects a forward (or depth) pipeline. Frozen after graphics milestone F3
/// (spec §3.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PipelineKey {
    pub layout: u16,
    /// Material class bits: [`CLASS_DOUBLE_SIDED`], [`CLASS_BLEND`]; the materials area defines
    /// bits 2..=5.
    pub class: u8,
    pub format: wgpu::TextureFormat,
    pub samples: u32,
    /// How the fragment encodes its color: the `S3D_OUTPUT` (and `MANUAL_SRGB`) overrides.
    pub output: OutputEncoding,
    /// Texture kinds: [`KIND_COLOR_LAYERED`], [`KIND_DATA_LAYERED`].
    pub kinds: u8,
    /// Custom shader and its source version (see [`Pipelines::sync_custom`]).
    pub shader: Option<(ShaderHandle, u32)>,
    pub pass: PassKind,
    /// Frame-wide override set (shading model, normal maps, shadow taps); 0 = every override
    /// at its default.
    pub globals: u8,
}

impl PipelineKey {
    /// The shader module this pipeline is built from (overrides are not part of it).
    pub fn module_key(&self) -> ModuleKey {
        // The extension vertex stream (tangents, second UV set): a class bit of the materials
        // area.
        let ext = forward::class_ext(self.class);
        (self.layout, self.kinds, ext, self.pass, self.shader)
    }

    /// Pipeline-overridable constants of this key: only those differing from their defaults
    /// (output encoding, alpha mask, frame-wide `globals`; see `forward::pipeline_constants`).
    pub fn constants(&self) -> ([(&'static str, f64); 8], usize) {
        forward::pipeline_constants(self)
    }
}

/// The forward overrides selecting an output encoding (`S3D_OUTPUT`, and `MANUAL_SRGB` for
/// custom shaders), those differing from their defaults: `(constants, count)`.
pub fn output_constants(output: OutputEncoding) -> ([(&'static str, f64); 2], usize) {
    let mut c = [("", 0.0); 2];
    let mut n = 0;
    if output != OutputEncoding::Linear {
        c[n] = ("S3D_OUTPUT", output.id() as f64);
        n += 1;
    }
    if output == OutputEncoding::ManualSrgb {
        c[n] = ("MANUAL_SRGB", 1.0);
        n += 1;
    }
    (c, n)
}

/// Shader module cache key: (layout, texture kinds, extension vertex stream, pass kind,
/// custom shader). The output encoding and the other overrides are specialized per pipeline.
pub type ModuleKey = (u16, u8, bool, PassKind, Option<(ShaderHandle, u32)>);

const CULL_SHADER: &str = include_str!("../shaders/cull.wgsl");
const COMPACT_SHADER: &str = include_str!("../shaders/compact.wgsl");
const BLIT_TEMPLATE: &str = include_str!("../shaders/blit.wgsl");
const CLEAR_SHADER: &str = include_str!("../shaders/clear.wgsl");
const DEPTH_RESOLVE_SHADER: &str = include_str!("../shaders/frame/depth_resolve.wgsl");

/// Source of the depth resolve pass (`shaders/frame/depth_resolve.wgsl` after the full-screen
/// triangle).
pub fn depth_resolve_source() -> String {
    format!("{}\n{DEPTH_RESOLVE_SHADER}", space3d_render_data::FULLSCREEN_WGSL)
}

/// The depth resolve (graphics spec §1.6): layout (one multisampled depth texture), module and
/// a pipeline per sample count. Created on first use: only read-only-depth backends with
/// multisampled groups resolve depth (GLES cannot sample multisampled textures).
pub struct DepthResolve {
    pub bgl: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
    module: wgpu::ShaderModule,
    pipelines: FastMap<u32, wgpu::RenderPipeline>,
}

/// Mip-generation blit shader sampling a `texture_2d` or a `texture_2d_array` source.
pub fn blit_shader(layered: bool) -> String {
    let source = if layered {
        "@group(0) @binding(0) var src_tex: texture_2d_array<f32>;\n\
         @group(0) @binding(1) var src_sampler: sampler;\n\n\
         @fragment\n\
         fn fs_main(in: VsOut) -> @location(0) vec4<f32> {\n    \
         return textureSample(src_tex, src_sampler, in.uv, in.layer);\n}\n"
    } else {
        "@group(0) @binding(0) var src_tex: texture_2d<f32>;\n\
         @group(0) @binding(1) var src_sampler: sampler;\n\n\
         @fragment\n\
         fn fs_main(in: VsOut) -> @location(0) vec4<f32> {\n    \
         return textureSample(src_tex, src_sampler, in.uv);\n}\n"
    };
    BLIT_TEMPLATE.replace("//#SOURCE", source)
}

/// Parse and validate WGSL with naga (the portable subset: no optional capabilities), with a
/// readable error message.
#[cfg(any(test, feature = "test-support"))]
pub fn validate_wgsl(src: &str) -> Result<(), String> {
    parse_and_validate(src).map(drop)
}

pub fn parse_and_validate(src: &str) -> Result<(naga::Module, naga::valid::ModuleInfo), String> {
    let module = naga::front::wgsl::parse_str(src).map_err(|e| e.emit_to_string(src))?;
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
        .validate(&module)
        .map_err(|e| e.emit_to_string(src))?;
    Ok((module, info))
}

pub fn uniform_entry(
    binding: u32,
    visibility: wgpu::ShaderStages,
    dynamic: bool,
    size: u64,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: dynamic,
            min_binding_size: wgpu::BufferSize::new(size),
        },
        count: None,
    }
}

fn storage_entry(binding: u32, read_only: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

/// Compute pipelines for GPU culling (only built when compute is available). The three cull
/// passes share `bgl`; see `shaders/cull.wgsl`.
pub struct CullPipelines {
    pub bgl: wgpu::BindGroupLayout,
    pub mark: wgpu::ComputePipeline,
    pub scan: wgpu::ComputePipeline,
    pub scatter: wgpu::ComputePipeline,
    pub compact_bgl: wgpu::BindGroupLayout,
    pub compact: wgpu::ComputePipeline,
}

/// A custom-shader forward pipeline in use while its validation result is still unknown.
struct PendingPipeline {
    key: PipelineKey,
    module_key: ModuleKey,
    /// Error message, if the pipeline (or its module) turned out to be invalid.
    error: space3d_tasks::Task<Option<String>>,
}

/// Mip-generation blit for one source view dimension (`[single-layer, array]`).
struct Blit {
    bgl: wgpu::BindGroupLayout,
    module: wgpu::ShaderModule,
    layout: wgpu::PipelineLayout,
}

/// A forward pipeline of the cache.
enum Forward {
    /// Being compiled, or waiting for a thread to do it.
    Building,
    Ready(wgpu::RenderPipeline),
    /// Its custom shader does not build: the built-in pipeline of the same key draws instead.
    BuiltIn,
}

/// Bind group layouts, shaders and cached pipelines.
pub struct Pipelines {
    pub view_bgl: wgpu::BindGroupLayout,
    /// Material layouts by texture kinds (`PipelineKey::kinds`: color maps and data maps
    /// `texture_2d` or `texture_2d_array`).
    material_bgls: [wgpu::BindGroupLayout; 4],
    layouts_by_texture: [wgpu::PipelineLayout; 4],
    shaders: FastMap<ModuleKey, SharedModule>,
    forward: FastMap<PipelineKey, Forward>,
    /// The `PipelineKey::globals` that forward pipelines were compiled for, newest last (see
    /// [`Self::stand_in`]).
    globals: Vec<u8>,
    /// Pipelines that are being compiled.
    builds: Builds,
    /// Sources of the custom shaders drawn so far: (version, source).
    custom: FastMap<ShaderHandle, (u32, Arc<CustomShader>)>,
    /// First build error of a custom shader version.
    custom_errors: FastMap<ShaderHandle, (u32, String)>,
    /// First portability warning of a custom shader version (it builds here, but not on
    /// GLSL ES 3.00 devices).
    custom_warnings: FastMap<ShaderHandle, (u32, String)>,
    /// The device compiles shaders as GLSL ES 3.00 (WebGL2, GLES 3.0): custom shaders using
    /// what that lacks are rejected instead of warned about.
    glsl_es_300: bool,
    /// Custom-shader pipelines whose error scope has not answered yet (browser WebGPU; native
    /// backends answer immediately). See [`Self::poll_pending`].
    pending: Vec<PendingPipeline>,

    /// Registered instance layouts; index = layout id.
    pub layouts: Vec<&'static InstanceLayout>,
    pub cull: Option<CullPipelines>,
    blits: [Blit; 2],
    blit: FastMap<(wgpu::TextureFormat, bool), wgpu::RenderPipeline>,
    pub blit_sampler: wgpu::Sampler,
    /// Viewport clears (see [`Self::viewport_clear`]): shader, bind-group-less layout and the
    /// pipelines per (target format, sample count).
    clear_module: wgpu::ShaderModule,
    clear_layout: wgpu::PipelineLayout,
    clear: FastMap<(wgpu::TextureFormat, u32), wgpu::RenderPipeline>,
    /// The depth resolve, once a frame needed it.
    depth_resolve: Option<DepthResolve>,
    /// Layout of `PassKind::Depth` pipelines: group 0 (the view) only.
    depth_layout: wgpu::PipelineLayout,
    /// Depth-only pipelines of depth views (see [`Self::depth`]): by key and depth bias
    /// (constant, slope scale bits, clamp bits). `None` while one is being compiled.
    depth: FastMap<(PipelineKey, [u32; 3]), Option<wgpu::RenderPipeline>>,
    /// The device clamps depth bias (`DownlevelFlags::DEPTH_BIAS_CLAMP`); without it a
    /// requested clamp is dropped (a non-zero clamp would fail validation).
    pub depth_bias_clamp: bool,
}

/// Group 0 of forward, depth and node pipelines (graphics spec §3.4): binding 0 the `View`
/// uniform (dynamic offset, vertex and fragment); bindings 1–6 the lighting inputs (fragment):
/// environment specular cube, irradiance cube, BRDF LUT, environment sampler, shadow map
/// (`texture_depth_2d`) and its comparison sampler. Shaders declare only what they use.
fn view_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let fragment = wgpu::ShaderStages::FRAGMENT;
    let texture = |binding, sample_type, view_dimension| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: fragment,
        ty: wgpu::BindingType::Texture {
            sample_type,
            view_dimension,
            multisampled: false,
        },
        count: None,
    };
    let sampler = |binding, ty| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: fragment,
        ty: wgpu::BindingType::Sampler(ty),
        count: None,
    };
    let float = wgpu::TextureSampleType::Float { filterable: true };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("space3d view"),
        entries: &[
            uniform_entry(
                0,
                wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                true,
                std::mem::size_of::<GpuView>() as u64,
            ),
            texture(1, float, wgpu::TextureViewDimension::Cube),
            texture(2, float, wgpu::TextureViewDimension::Cube),
            texture(3, float, wgpu::TextureViewDimension::D2),
            sampler(4, wgpu::SamplerBindingType::Filtering),
            texture(5, wgpu::TextureSampleType::Depth, wgpu::TextureViewDimension::D2),
            sampler(6, wgpu::SamplerBindingType::Comparison),
        ],
    })
}

/// Bind group layout entry of a filterable float texture of the given view dimension.
pub fn texture_entry(binding: u32, view_dimension: wgpu::TextureViewDimension) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension,
            multisampled: false,
        },
        count: None,
    }
}

/// View dimension of a sampled 2D texture: single-layer textures are `D2`, arrays `D2Array`.
/// GL binds a texture with a target chosen from its layer count alone, so the view (and the
/// shader's texture type) must match that count.
pub fn sampled_view_dimension(layered: bool) -> wgpu::TextureViewDimension {
    if layered {
        wgpu::TextureViewDimension::D2Array
    } else {
        wgpu::TextureViewDimension::D2
    }
}

impl Pipelines {
    /// Layouts and the built-in modules; culling pipelines when `compute`. `glsl_es_300`: the
    /// device compiles shaders as GLSL ES 3.00 (WebGL2, GLES 3.0; see
    /// [`forward::validate_custom_wgsl`]).
    pub fn new(device: &wgpu::Device, compute: bool, glsl_es_300: bool) -> Self {
        let view_bgl = view_layout(device);
        let material_bgls = forward::material_bgls(device);
        let layouts_by_texture = [0, 1, 2, 3].map(|i| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("space3d forward"),
                bind_group_layouts: &[Some(&view_bgl), Some(&material_bgls[i])],
                immediate_size: 0,
            })
        });
        let depth_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("space3d depth"),
            bind_group_layouts: &[Some(&view_bgl)],
            immediate_size: 0,
        });

        let cull = compute.then(|| {
            let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("space3d cull"),
                entries: &[
                    uniform_entry(
                        0,
                        wgpu::ShaderStages::COMPUTE,
                        true,
                        std::mem::size_of::<GpuCullParams>() as u64,
                    ),
                    storage_entry(1, true),
                    storage_entry(2, true),
                    storage_entry(3, false),
                    storage_entry(4, false),
                    // Frustums of up to CULL_VIEWS views (a uniform: storage bindings stay at
                    // four, the minimum some GLES devices offer). A static offset: one more
                    // dynamic offset per bind costs wgpu an allocation per frame.
                    uniform_entry(
                        5,
                        wgpu::ShaderStages::COMPUTE,
                        false,
                        (CULL_VIEWS * std::mem::size_of::<GpuFrustum>()) as u64,
                    ),
                ],
            });
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("space3d cull"),
                source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(CULL_SHADER)),
            });
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("space3d cull"),
                bind_group_layouts: &[Some(&bgl)],
                immediate_size: 0,
            });
            let entry = |name: &'static str| {
                device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(name),
                    layout: Some(&pl),
                    module: &module,
                    entry_point: Some(name),
                    compilation_options: Default::default(),
                    cache: space3d_pipeline_cache::of(device).as_ref(),
                })
            };
            let (mark, scan, scatter) = (entry("cull_mark"), entry("cull_scan"), entry("cull_scatter"));
            let compact_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("space3d compact"),
                entries: &[
                    uniform_entry(
                        0,
                        wgpu::ShaderStages::COMPUTE,
                        true,
                        std::mem::size_of::<GpuCompactParams>() as u64,
                    ),
                    storage_entry(1, true),
                    storage_entry(2, true),
                    storage_entry(3, false),
                    storage_entry(4, false),
                ],
            });
            let cmodule = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("space3d compact"),
                source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(COMPACT_SHADER)),
            });
            let cpl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("space3d compact"),
                bind_group_layouts: &[Some(&compact_bgl)],
                immediate_size: 0,
            });
            let compact = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("space3d compact"),
                layout: Some(&cpl),
                module: &cmodule,
                entry_point: Some("compact"),
                compilation_options: Default::default(),
                cache: space3d_pipeline_cache::of(device).as_ref(),
            });
            CullPipelines {
                bgl,
                mark,
                scan,
                scatter,
                compact_bgl,
                compact,
            }
        });

        let blits = [false, true].map(|layered| {
            let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("space3d blit"),
                entries: &[
                    texture_entry(0, sampled_view_dimension(layered)),
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("space3d blit"),
                source: wgpu::ShaderSource::Wgsl(Cow::Owned(blit_shader(layered))),
            });
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("space3d blit"),
                bind_group_layouts: &[Some(&bgl)],
                immediate_size: 0,
            });
            Blit { bgl, module, layout }
        });
        let blit_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("space3d blit"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let clear_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("space3d viewport clear"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(CLEAR_SHADER)),
        });
        let clear_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("space3d viewport clear"),
            bind_group_layouts: &[],
            immediate_size: 0,
        });
        Self {
            view_bgl,
            material_bgls,
            layouts_by_texture,
            shaders: FastMap::default(),
            forward: FastMap::default(),
            globals: Vec::new(),
            builds: Builds::new(device),
            custom: FastMap::default(),
            custom_errors: FastMap::default(),
            custom_warnings: FastMap::default(),
            glsl_es_300,
            pending: Vec::new(),

            layouts: vec![<crate::instance::InstanceTransform as crate::instance::InstanceData>::LAYOUT],
            cull,
            blits,
            blit: FastMap::default(),
            blit_sampler,
            clear_module,
            clear_layout,
            clear: FastMap::default(),
            depth_resolve: None,
            depth_layout,
            depth: FastMap::default(),
            depth_bias_clamp: false,
        }
    }

    /// Material bind group layout for texture kinds (`PipelineKey::kinds`).
    pub fn material_bgl(&self, kinds: u8) -> &wgpu::BindGroupLayout {
        &self.material_bgls[(kinds & (KIND_COLOR_LAYERED | KIND_DATA_LAYERED)) as usize]
    }

    /// Stable id for an instance layout (registers it on first use).
    pub fn layout_id(&mut self, layout: &'static InstanceLayout) -> u16 {
        if let Some(i) = self
            .layouts
            .iter()
            .position(|l| std::ptr::eq(*l, layout) || **l == *layout)
        {
            return i as u16;
        }
        if layout.cull_source() == crate::instance::CullSource::None {
            tracing::warn!(
                layout = layout.name,
                "instance positions are not in a float format the culler decodes (f32/f16): \
                 these instances are never culled on the GPU, and on the CPU only per block if \
                 `InstanceData::bounds` is overridden or `InstanceBuffer::set_bounds` is used"
            );
        }
        self.layouts.push(layout);
        (self.layouts.len() - 1) as u16
    }

    /// Make `source` (version `version`) the current code of custom shader `handle`. A new
    /// version drops the pipelines, modules and error of the old one.
    pub fn sync_custom(&mut self, handle: ShaderHandle, version: u32, source: &Arc<CustomShader>) {
        match self.custom.get(&handle) {
            Some((v, _)) if *v == version => return,
            Some(_) => {
                self.forward.retain(|k, _| k.shader.is_none_or(|(h, _)| h != handle));
                self.shaders.retain(|k, _| k.4.is_none_or(|(h, _)| h != handle));
                self.custom_errors.remove(&handle);
                self.pending.retain(|p| p.key.shader.is_none_or(|(h, _)| h != handle));
                self.forget_builds();
            }
            None => {}
        }
        self.custom.insert(handle, (version, source.clone()));
    }

    /// The source version of a custom shader drawn (or prewarmed) before.
    pub fn custom_version(&self, handle: ShaderHandle) -> Option<u32> {
        self.custom.get(&handle).map(|(v, _)| *v)
    }

    /// Forget custom shaders for which `live` is false (removed from `RenderAssets`): their
    /// sources, errors, modules and pipelines.
    pub fn retain_custom(&mut self, live: impl Fn(ShaderHandle) -> bool) {
        if self.custom.keys().all(|&h| live(h)) {
            return;
        }
        self.custom.retain(|&h, _| live(h));
        self.custom_errors.retain(|&h, _| live(h));
        self.custom_warnings.retain(|&h, _| live(h));
        self.pending.retain(|p| p.key.shader.is_none_or(|(h, _)| live(h)));

        self.forward.retain(|k, _| k.shader.is_none_or(|(h, _)| live(h)));
        self.shaders.retain(|k, _| k.4.is_none_or(|(h, _)| live(h)));
        self.forget_builds();
    }

    /// Do not start compiling what [`Self::sync_custom`] or [`Self::retain_custom`] dropped.
    fn forget_builds(&mut self) {
        let forward = &self.forward;
        self.builds.retain(|target| match target {
            Target::Forward(key) => forward.contains_key(key),
            Target::Depth(..) => true,
        });
    }

    /// Custom shaders with cached state, and forward pipelines built for custom shaders.
    #[cfg(any(test, feature = "test-support"))]
    pub fn custom_counts(&self) -> (usize, usize) {
        (
            self.custom.len(),
            self.forward.keys().filter(|k| k.shader.is_some()).count(),
        )
    }

    /// Error of the current version of a custom shader, if it failed to build.
    pub fn custom_error(&self, handle: ShaderHandle) -> Option<&str> {
        let (version, e) = self.custom_errors.get(&handle)?;
        (self.custom.get(&handle).map(|(v, _)| *v) == Some(*version)).then_some(e.as_str())
    }

    /// Portability warning of the current version of a custom shader: it builds on this device
    /// but not on WebGL2 / GLES 3.0 (see [`forward::validate_custom_wgsl`]).
    pub fn custom_warning(&self, handle: ShaderHandle) -> Option<&str> {
        let (version, w) = self.custom_warnings.get(&handle)?;
        (self.custom.get(&handle).map(|(v, _)| *v) == Some(*version)).then_some(w.as_str())
    }

    /// Record (and log once) a portability warning of the custom shader of `key`.
    fn custom_warned(&mut self, key: PipelineKey, warning: String) {
        let Some((handle, version)) = key.shader else { return };
        if self.custom_warnings.get(&handle).is_some_and(|(v, _)| *v == version) {
            return;
        }
        let name = self.custom.get(&handle).map_or("?", |(_, s)| s.name.as_str());
        tracing::warn!(shader = name, "{warning}");
        self.custom_warnings.insert(handle, (version, warning));
    }

    /// The forward pipeline for `key`, compiled now if nobody asked for it before. A custom
    /// shader that fails to build (or is unknown) is reported once and replaced by the built-in
    /// pipeline for that key.
    pub fn forward(&mut self, device: &wgpu::Device, key: PipelineKey) -> &wgpu::RenderPipeline {
        if self.ready(key).is_none() {
            self.request(device, key);
            self.finish(device);
        }
        self.ready(key).expect("compiled above")
    }

    /// [`Self::forward`] if it is compiled already.
    pub fn ready(&self, key: PipelineKey) -> Option<&wgpu::RenderPipeline> {
        match self.forward.get(&key)? {
            Forward::Ready(p) => Some(p),
            Forward::Building => None,
            Forward::BuiltIn => match self.forward.get(&PipelineKey { shader: None, ..key })? {
                Forward::Ready(p) => Some(p),
                _ => None,
            },
        }
    }

    /// A compiled pipeline that may draw in place of `key` while that one is on its way: one
    /// that differs in the frame-wide overrides only (shading model, normal maps, the filter of
    /// the casting light's shadow). Those change for every material at once, and without a
    /// stand-in the whole scene would be gone until its new pipelines are there.
    pub fn stand_in(&self, key: PipelineKey) -> Option<&wgpu::RenderPipeline> {
        self.globals
            .iter()
            .rev()
            .filter(|&&globals| globals != key.globals)
            .find_map(|&globals| self.ready(PipelineKey { globals, ..key }))
    }

    /// Have [`Self::forward`] compiled on a worker thread, unless it is or is on its way: ask
    /// for everything a frame needs, then either [`Self::finish`] (they compile at the same
    /// time) or go on and take them with [`Self::collect`] when they are done. (On GL and in
    /// the browser this compiles it right here.)
    pub fn request(&mut self, device: &wgpu::Device, key: PipelineKey) {
        match self.forward.get(&key) {
            None => {}
            Some(Forward::BuiltIn) => return self.request(device, PipelineKey { shader: None, ..key }),
            Some(_) => return,
        }
        let custom = match key.shader {
            None => None,
            Some((handle, version)) => match self.custom.get(&handle) {
                Some((v, source)) if *v == version => Some(source.clone()),
                _ => return self.custom_failed(device, key, "shader not registered".to_string()),
            },
        };
        self.forward.insert(key, Forward::Building);
        self.builds.add(Job {
            target: Target::Forward(key),
            device: device.clone(),
            layout: self.layouts[key.layout as usize],
            pipeline_layout: self.layouts_by_texture[(key.kinds & (KIND_COLOR_LAYERED | KIND_DATA_LAYERED)) as usize]
                .clone(),
            module: self.shaders.entry(key.module_key()).or_default().clone(),
            custom,
            glsl_es_300: self.glsl_es_300,
        });
    }

    /// Take the requested pipelines that are done by now.
    pub fn collect(&mut self, device: &wgpu::Device) {
        while let Some((target, outcome)) = self.builds.next(false) {
            self.built(device, target, outcome);
        }
    }

    /// Wait until every requested pipeline is done.
    pub fn finish(&mut self, device: &wgpu::Device) {
        while let Some((target, outcome)) = self.builds.next(true) {
            self.built(device, target, outcome);
        }
    }

    /// Pipelines still being compiled.
    pub fn building(&self) -> usize {
        self.builds.len()
    }

    /// Start no requested pipeline until the next [`Self::finish`] (tests: a frame that cannot
    /// have its pipelines yet, however fast the driver is).
    #[cfg(any(test, feature = "test-support"))]
    pub fn hold_builds(&mut self) {
        self.builds.held = true;
    }

    /// Put a compiled pipeline in its place.
    fn built(&mut self, device: &wgpu::Device, target: Target, outcome: Outcome) {
        let key = match target {
            Target::Forward(key) => key,
            Target::Depth(key, bias) => {
                let built = outcome.unwrap_or_else(|e| panic!("depth pipeline: {e}"));
                self.depth.insert((key, depth::bias_key(bias)), Some(built.pipeline));
                return;
            }
        };
        // Dropped since (`sync_custom`, `retain_custom`): nobody draws with it any more.
        if !matches!(self.forward.get(&key), Some(Forward::Building)) {
            return;
        }
        match outcome {
            Ok(built) => {
                if let Some(warning) = built.warning {
                    self.custom_warned(key, warning);
                }
                if let Some(error) = built.error {
                    let module_key = key.module_key();
                    self.pending.push(PendingPipeline { key, module_key, error });
                }
                self.globals.retain(|g| *g != key.globals);
                self.globals.push(key.globals);
                self.forward.insert(key, Forward::Ready(built.pipeline));
            }
            Err(e) => {
                self.shaders.remove(&key.module_key());
                self.custom_failed(device, key, e);
            }
        }
    }

    /// Report a custom-shader pipeline that failed and have the built-in pipeline compiled that
    /// draws in its place.
    fn custom_failed(&mut self, device: &wgpu::Device, key: PipelineKey, error: String) {
        let layout = self.layouts[key.layout as usize].name;
        let (handle, version) = key.shader.expect("built-in shaders build");
        let name = self.custom.get(&handle).map_or("?", |(_, s)| s.name.as_str());
        tracing::error!(
            shader = name,
            layout,
            "custom shader failed to build; drawing with the built-in shader:\n{error}"
        );
        self.custom_errors.entry(handle).or_insert((version, error));
        self.forward.insert(key, Forward::BuiltIn);
        self.request(device, PipelineKey { shader: None, ..key });
    }

    /// Resolve custom-shader pipelines whose error scope answered since the last frame (only
    /// browser WebGPU answers asynchronously). An invalid one is reported like a synchronous
    /// failure and replaced by the built-in pipeline, so from then on its draws no longer
    /// invalidate the frame. Also collect native instance prewarm tasks once per frame.
    pub fn poll_pending(&mut self, device: &wgpu::Device) {
        self.collect(device);

        let mut i = 0;
        while i < self.pending.len() {
            let p = &mut self.pending[i];
            let result = match p.error.poll() {
                Some(r) => r,
                None if p.error.state() == space3d_tasks::TaskState::Cancelled => None,
                None => {
                    i += 1;
                    continue;
                }
            };
            let PendingPipeline { key, module_key, .. } = self.pending.swap_remove(i);
            let current = key
                .shader
                .is_some_and(|(h, v)| self.custom.get(&h).is_some_and(|(cv, _)| *cv == v));
            // Stale versions were dropped by `sync_custom` / `retain_custom` already.
            if let Some(e) = result
                && current
            {
                self.shaders.remove(&module_key);
                self.custom_failed(device, key, e);
            }
        }
    }

    /// Resolve `key`'s pending validation with `error` (tests: native backends never pend).
    #[cfg(any(test, feature = "test-support"))]
    pub fn defer_validation(&mut self, key: PipelineKey, error: Option<String>) {
        let module_key = key.module_key();
        let error = space3d_tasks::spawn(async move { error });
        self.pending.push(PendingPipeline { key, module_key, error });
    }

    /// Keys of the cached forward pipelines of custom shaders (tests).
    #[cfg(any(test, feature = "test-support"))]
    pub fn custom_keys(&self) -> Vec<PipelineKey> {
        self.forward.keys().filter(|k| k.shader.is_some()).copied().collect()
    }

    /// Validation of pipelines still pending (tests).
    #[cfg(any(test, feature = "test-support"))]
    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    /// Mip-generation pipeline for a color format, sampling a single-layer (`D2`) or an array
    /// (`D2Array`, layer chosen by the draw's vertex range) source view.
    pub fn blit(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        layered: bool,
    ) -> (&wgpu::RenderPipeline, &wgpu::BindGroupLayout) {
        let blit = &self.blits[layered as usize];
        let (module, layout) = (&blit.module, &blit.layout);
        let p = self.blit.entry((format, layered)).or_insert_with(|| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("space3d mipgen"),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: &[Some(format.into())],
                }),
                multiview_mask: None,
                cache: space3d_pipeline_cache::of(device).as_ref(),
            })
        });
        (p, &blit.bgl)
    }

    /// Pipeline clearing a view's viewport inside a forward pass (see `shaders/clear.wgsl`):
    /// draw 3 vertices with the clear color as the pass's blend constant. It matches the
    /// forward pass — target format, sample count and the depth attachment, which it neither
    /// tests nor writes. Every target a view renders into is blendable (alpha-blended
    /// materials need that too), so the color needs no buffer or bind group: nothing to update
    /// per frame, whatever the colors. (HDR colors above 1 need blend constants that are not
    /// clamped for float targets: tested on Metal and ANGLE.)
    pub fn viewport_clear(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        samples: u32,
    ) -> &wgpu::RenderPipeline {
        let (module, layout) = (&self.clear_module, &self.clear_layout);
        self.clear.entry((format, samples)).or_insert_with(|| {
            let constant = wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Constant,
                dst_factor: wgpu::BlendFactor::Zero,
                operation: wgpu::BlendOperation::Add,
            };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("space3d viewport clear"),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: samples,
                    ..Default::default()
                },
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState {
                            color: constant,
                            alpha: constant,
                        }),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: space3d_pipeline_cache::of(device).as_ref(),
            })
        })
    }

    /// The depth resolve pipeline for `samples` and its bind group layout (group 0: the
    /// multisampled depth texture). Draw 3 vertices into a `DEPTH_FORMAT` attachment.
    pub fn depth_resolve(
        &mut self,
        device: &wgpu::Device,
        samples: u32,
    ) -> (&wgpu::RenderPipeline, &wgpu::BindGroupLayout) {
        let r = self.depth_resolve.get_or_insert_with(|| {
            let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("space3d depth resolve"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: true,
                    },
                    count: None,
                }],
            });
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("space3d depth resolve"),
                bind_group_layouts: &[Some(&bgl)],
                immediate_size: 0,
            });
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("space3d depth resolve"),
                source: wgpu::ShaderSource::Wgsl(Cow::Owned(depth_resolve_source())),
            });
            DepthResolve {
                bgl,
                layout,
                module,
                pipelines: FastMap::default(),
            }
        });
        let (module, layout) = (&r.module, &r.layout);
        let p = r.pipelines.entry(samples).or_insert_with(|| {
            let constants = [("S3D_SAMPLES", samples as f64)];
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("space3d depth resolve"),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs_fullscreen"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some("fs_resolve"),
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants: &constants,
                        ..Default::default()
                    },
                    targets: &[],
                }),
                multiview_mask: None,
                cache: space3d_pipeline_cache::of(device).as_ref(),
            })
        });
        (p, &r.bgl)
    }
}

#[cfg(test)]
mod tests;
