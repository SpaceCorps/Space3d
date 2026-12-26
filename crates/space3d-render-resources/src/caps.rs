//! [`GraphicsCaps`]: the one capability probe of the graphics features (frame, post,
//! materials, particles), after [`crate::settings::DownlevelOverride`] masking (graphics spec §2.2.2).

use crate::pipeline::{DEPTH_FORMAT, OFFSCREEN_FORMAT};
use crate::settings::DownlevelOverride;
use crate::stats::DrawPath;

frame_record! {
    /// Graphics capabilities of the device after [`crate::settings::FrameSettings::downlevel`] masking
    /// (`Renderer::graphics_caps`).
    #[derive(Clone, Debug, PartialEq)]
    #[non_exhaustive]
    pub struct GraphicsCaps => GraphicsCapsInit {
        /// `Rgba16Float` when it can be rendered to, sampled, filtered and blended. WebGL2 needs
        /// `EXT_color_buffer_float` (wgpu-hal `gles/adapter.rs`).
        pub hdr_format: Option<wgpu::TextureFormat>,
        /// `hdr_format` also supports 4× MSAA and resolves. Without it, MSAA groups in Hdr mode drop
        /// to 1 sample (logged once), never to LDR.
        pub hdr_msaa: bool,
        /// `Rg11b10Ufloat` with the same abilities (`Features::RG11B10UFLOAT_RENDERABLE`).
        pub compact_hdr_format: Option<wgpu::TextureFormat>,
        /// `compact_hdr_format` and `compute`, and compute shaders can write `Rg11b10Ufloat` as a
        /// write-only storage texture (an adapter-specific ability, granted through
        /// `Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES`: Apple GPUs, most desktop Vulkan and
        /// D3D12 drivers; not WebGPU). HDR skies are converted and mipmapped by compute dispatches
        /// then; without it, by a render pass per face and mip.
        pub compact_hdr_storage: bool,
        /// Bloom chain format: compact, else hdr, else `None` (no bloom).
        pub bloom_format: Option<wgpu::TextureFormat>,
        /// 1×1 exposure texture format: `R32Float` if renderable, else `R16Float`, else `None`.
        pub exposure_format: Option<wgpu::TextureFormat>,
        /// `DownlevelFlags::READ_ONLY_DEPTH_STENCIL` (absent on WebGL2 / GLES).
        pub read_only_depth: bool,
        /// Multisampled depth can be resolved with a fragment pass (`read_only_depth` backends).
        pub msaa_depth_resolve: bool,
        /// A pass may sample the scene depth while it is also attached read-only. False on Qualcomm
        /// Adreno with Vulkan on Windows, whose driver hangs the GPU doing so (the device is lost at
        /// the SceneRead pass); that pass then samples an unattached depth, as on GL.
        pub sample_attached_depth: bool,
        /// [`RenderCapabilities::compute`] and `indirect` (culling-class compute).
        pub compute: bool,
        /// `compute` with ≥ 256 invocations per workgroup and ≥ 1 KiB of workgroup storage (the
        /// post exposure histogram).
        pub compute_histogram: bool,
        /// `Features::TIMESTAMP_QUERY` granted.
        pub timestamps: bool,
        /// `DownlevelFlags::DEPTH_BIAS_CLAMP` (shadow bias clamp).
        pub depth_bias_clamp: bool,
        /// `max_texture_dimension_2d`.
        pub max_texture_2d: u32,
        /// Largest cube map face.
        pub max_texture_cube: u32,
        /// `max_bind_groups`.
        pub max_bind_groups: u32,
        /// The device was granted `Features::EXPERIMENTAL_RAY_QUERY` (hardware ray tracing;
        /// `PostProcess::rt`). False under `SPACE3D_RT=0`, on the GL backend and in the browser.
        pub ray_tracing: bool,
        /// Instances one top-level acceleration structure can hold (0 without ray tracing).
        pub rt_max_instances: u32,
    }
}

/// Qualcomm's PCI vendor id.
const QUALCOMM: u32 = 0x5143;

/// Adreno X2-85 (Windows on Arm, Vulkan driver of 2026-03-30) loses the device in a pass that
/// samples the depth attachment it tests against (see [`GraphicsCaps::sample_attached_depth`]).
fn sampling_attached_depth_hangs(info: &wgpu::AdapterInfo) -> bool {
    cfg!(windows) && info.backend == wgpu::Backend::Vulkan && info.vendor == QUALCOMM
}

/// Windows' software adapter (WARP, "Microsoft Basic Render Driver": a PC without a graphics card, GitHub's
/// runners) ends the program with an access violation in `d3d10warp.dll` when a compute shader reaches a
/// barrier through a branch on a value read at run time: after an early `return`, or inside an `if`. The
/// engine's culling, draw compaction and particle shaders do that, so WARP gets no compute
/// ([`RenderCapabilities::compute`]): CPU culling, direct draws and CPU particles, as on WebGL2.
fn compute_barriers_crash(info: &wgpu::AdapterInfo) -> bool {
    info.backend == wgpu::Backend::Dx12 && info.device_type == wgpu::DeviceType::Cpu
}

/// The features every area asks for on top of the renderer's own; optional, intersected with
/// the adapter's.
/// Whether the environment allows hardware ray tracing: `SPACE3D_RT=0` (or `off`/`false`) forces
/// it off.
pub fn rt_allowed_by_env() -> bool {
    !matches!(
        std::env::var("SPACE3D_RT").ok().as_deref().map(str::trim),
        Some("0" | "off" | "false" | "no")
    )
}

/// The ray-tracing feature set to request on `adapter`: `EXPERIMENTAL_RAY_QUERY` when the adapter
/// has it, the backend is not GL and `SPACE3D_RT` does not forbid it; empty otherwise.
pub fn ray_tracing_features(adapter: &wgpu::Adapter) -> wgpu::Features {
    if cfg!(target_arch = "wasm32")
        || !rt_allowed_by_env()
        || adapter.get_info().backend == wgpu::Backend::Gl
        || adapter.limits().max_tlas_instance_count == 0
    {
        return wgpu::Features::empty();
    }
    adapter.features() & wgpu::Features::EXPERIMENTAL_RAY_QUERY
}

pub const WANTED_FEATURES: wgpu::Features = wgpu::Features::TIMESTAMP_QUERY
    .union(wgpu::Features::RG11B10UFLOAT_RENDERABLE)
    .union(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES);

impl GraphicsCaps {
    /// Probe `adapter`/`device` (the device's granted features and limits decide).
    #[doc(hidden)]
    pub fn detect(adapter: &wgpu::Adapter, device: &wgpu::Device, caps: &RenderCapabilities) -> Self {
        use wgpu::TextureFormat as F;
        use wgpu::TextureFormatFeatureFlags as Flags;
        use wgpu::TextureUsages as U;
        let features = device.features();
        let limits = device.limits();
        let downlevel = adapter.get_downlevel_capabilities().flags;
        let color_target = |format: F| {
            let f = adapter.get_texture_format_features(format);
            f.allowed_usages.contains(U::RENDER_ATTACHMENT | U::TEXTURE_BINDING)
                && f.flags.contains(Flags::FILTERABLE | Flags::BLENDABLE)
        };
        let msaa = |format: F| {
            adapter
                .get_texture_format_features(format)
                .flags
                .contains(Flags::MULTISAMPLE_X4 | Flags::MULTISAMPLE_RESOLVE)
        };
        let hdr_format = color_target(F::Rgba16Float).then_some(F::Rgba16Float);
        let compact_hdr_format = (features.contains(wgpu::Features::RG11B10UFLOAT_RENDERABLE)
            && color_target(F::Rg11b10Ufloat))
        .then_some(F::Rg11b10Ufloat);
        let renderable = |format: F| {
            adapter
                .get_texture_format_features(format)
                .allowed_usages
                .contains(U::RENDER_ATTACHMENT | U::TEXTURE_BINDING)
        };
        let exposure_format = [F::R32Float, F::R16Float].into_iter().find(|f| renderable(*f));
        let read_only_depth = downlevel.contains(wgpu::DownlevelFlags::READ_ONLY_DEPTH_STENCIL);
        let depth_msaa = adapter
            .get_texture_format_features(crate::pipeline::DEPTH_FORMAT)
            .flags
            .sample_count_supported(4);
        let compute = caps.compute && caps.indirect;
        let compact_hdr_storage = compact_hdr_format.is_some()
            && compute
            && limits.max_storage_textures_per_shader_stage > 0
            && features.contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES)
            && {
                let f = adapter.get_texture_format_features(F::Rg11b10Ufloat);
                f.allowed_usages.contains(U::STORAGE_BINDING) && f.flags.contains(Flags::STORAGE_WRITE_ONLY)
            };
        let ray_tracing = features.contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY)
            && limits.max_tlas_instance_count > 0
            && adapter.get_info().backend != wgpu::Backend::Gl;
        Self {
            hdr_format,
            hdr_msaa: hdr_format.is_some_and(msaa),
            compact_hdr_format,
            compact_hdr_storage,
            bloom_format: compact_hdr_format.or(hdr_format),
            exposure_format,
            read_only_depth,
            msaa_depth_resolve: read_only_depth && depth_msaa,
            sample_attached_depth: read_only_depth && !sampling_attached_depth_hangs(&adapter.get_info()),
            compute,
            compute_histogram: compute
                && limits.max_compute_invocations_per_workgroup >= 256
                && limits.max_compute_workgroup_size_x >= 256
                && limits.max_compute_workgroup_storage_size >= 1024,
            timestamps: features.contains(wgpu::Features::TIMESTAMP_QUERY),
            depth_bias_clamp: downlevel.contains(wgpu::DownlevelFlags::DEPTH_BIAS_CLAMP),
            max_texture_2d: limits.max_texture_dimension_2d,
            max_texture_cube: limits.max_texture_dimension_2d,
            max_bind_groups: limits.max_bind_groups,
            ray_tracing,
            rt_max_instances: if ray_tracing { limits.max_tlas_instance_count } else { 0 },
        }
    }

    /// The format of HDR radiance cubes (skies and HDR cubemaps, every mip): `Rg11b10Ufloat`
    /// (4 bytes a texel) where it renders and either compute shaders write it
    /// (`compact_hdr_storage`: the conversion and mips are one compute pass) or nothing is
    /// computed (every bake step is a render pass either way); else `hdr_format`
    /// (`Rgba16Float`, 8 bytes: a device with compute but without `Rg11b10Ufloat` storage —
    /// WebGPU, some mobile drivers — keeps the sky's conversion and mips in one compute pass
    /// instead of a render pass per face and mip, about 7 ms of GPU once for a 1024² sky on
    /// Dev); `None` without float targets (HDR skies become `Rgba8UnormSrgb`).
    pub fn hdr_sky_format(&self) -> Option<wgpu::TextureFormat> {
        match self.compact_hdr_format {
            Some(f) if self.compact_hdr_storage || !self.compute => Some(f),
            _ => self.hdr_format,
        }
    }

    /// These capabilities with `downlevel`'s pretended absences removed (never adds any).
    #[doc(hidden)]
    pub fn masked(&self, downlevel: DownlevelOverride) -> Self {
        let mut c = self.clone();
        if downlevel.no_float_targets {
            c.hdr_format = None;
            c.hdr_msaa = false;
            c.compact_hdr_format = None;
            c.compact_hdr_storage = false;
            c.bloom_format = None;
            c.exposure_format = None;
        }
        if downlevel.no_compute {
            c.compute = false;
            c.compute_histogram = false;
            c.compact_hdr_storage = false;
        }
        if downlevel.no_read_only_depth {
            c.read_only_depth = false;
            c.msaa_depth_resolve = false;
            c.sample_attached_depth = false;
        }
        if downlevel.no_float_targets || downlevel.no_read_only_depth {
            // The traced effects run in the HDR post chain on the scene depth.
            c.ray_tracing = false;
            c.rt_max_instances = 0;
        }
        c
    }
}

/// What the adapter can do and which draw path was selected.
#[derive(Clone, Debug)]
pub struct RenderCapabilities {
    /// Adapter description.
    pub adapter: wgpu::AdapterInfo,
    /// Compute shaders + enough storage buffers for GPU culling. False on Windows' software adapter (WARP):
    /// its driver crashes in the engine's compute shaders.
    pub compute: bool,
    /// Indirect draws supported.
    pub indirect: bool,
    /// `first_instance` honoured by indirect draws.
    pub indirect_first_instance: bool,
    /// `multi_draw_indexed_indirect_count` available.
    pub multi_draw_indirect_count: bool,
    /// Non-zero `base_vertex` in direct indexed draws (`DownlevelFlags::BASE_VERTEX`). Missing
    /// on WebGL2 and GLES < 3.2, where wgpu does not validate it and the GL backend calls an
    /// entry point that does not exist (a panic on the web). Without it, direct draws rebind
    /// the arena's vertex buffer at each mesh's first vertex and draw with `base_vertex = 0`,
    /// and GPU-driven paths are not offered.
    pub base_vertex: bool,
    /// BC / ASTC / ETC2 compressed textures.
    pub texture_compression: (bool, bool, bool),
    /// Best draw path for this device.
    pub best_draw_path: DrawPath,
    /// MSAA sample counts usable on the primary target.
    pub max_msaa: u32,
    /// Largest storage binding (bounds GPU-culled buffers).
    pub max_storage_binding: u64,
    /// Largest buffer the device can create (bounds the mesh arena and instance buffers).
    pub max_buffer_size: u64,
}

impl RenderCapabilities {
    #[doc(hidden)]
    pub fn detect(adapter: &wgpu::Adapter, device: &wgpu::Device) -> Self {
        let dl = adapter.get_downlevel_capabilities();
        let limits = device.limits();
        let features = device.features();
        let info = adapter.get_info();
        let compute = dl.flags.contains(wgpu::DownlevelFlags::COMPUTE_SHADERS)
            && limits.max_storage_buffers_per_shader_stage >= 4
            && limits.max_compute_workgroup_size_x >= 64
            && limits.max_compute_invocations_per_workgroup >= 64
            && !compute_barriers_crash(&info);
        let indirect = dl.flags.contains(wgpu::DownlevelFlags::INDIRECT_EXECUTION);
        let base_vertex = dl.flags.contains(wgpu::DownlevelFlags::BASE_VERTEX);
        let ifi = features.contains(wgpu::Features::INDIRECT_FIRST_INSTANCE);
        let mdic = features.contains(wgpu::Features::MULTI_DRAW_INDIRECT_COUNT);
        let best_draw_path = best_draw_path(compute && indirect, base_vertex, ifi, mdic);
        let msaa4 = adapter
            .get_texture_format_features(OFFSCREEN_FORMAT)
            .flags
            .sample_count_supported(4)
            && adapter
                .get_texture_format_features(DEPTH_FORMAT)
                .flags
                .sample_count_supported(4);
        Self {
            adapter: info,
            compute,
            indirect,
            indirect_first_instance: ifi,
            multi_draw_indirect_count: mdic,
            base_vertex,
            texture_compression: (
                features.contains(wgpu::Features::TEXTURE_COMPRESSION_BC),
                features.contains(wgpu::Features::TEXTURE_COMPRESSION_ASTC),
                features.contains(wgpu::Features::TEXTURE_COMPRESSION_ETC2),
            ),
            best_draw_path,
            max_msaa: if msaa4 { 4 } else { 1 },
            // Storage bindings must be a multiple of 4 bytes and never exceed the buffer.
            max_storage_binding: limits.max_storage_buffer_binding_size.min(limits.max_buffer_size) & !3,
            max_buffer_size: limits.max_buffer_size,
        }
    }
}

/// Best draw path for a device. GPU-driven paths need compute + indirect draws, and are only
/// offered with `BASE_VERTEX`: devices without it (WebGL2, GLES 3.0/3.1) are the downlevel
/// targets `CpuDirect` exists for, and it is the path whose direct draws emulate `base_vertex`.
fn best_draw_path(compute_indirect: bool, base_vertex: bool, first_instance: bool, multi_count: bool) -> DrawPath {
    match (compute_indirect && base_vertex, first_instance, multi_count) {
        (true, true, true) => DrawPath::GpuMultiDrawCount,
        (true, true, false) => DrawPath::GpuMultiDraw,
        (true, false, _) => DrawPath::GpuIndirect,
        _ => DrawPath::CpuDirect,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full() -> GraphicsCaps {
        GraphicsCaps {
            hdr_format: Some(wgpu::TextureFormat::Rgba16Float),
            hdr_msaa: true,
            compact_hdr_format: Some(wgpu::TextureFormat::Rg11b10Ufloat),
            compact_hdr_storage: true,
            bloom_format: Some(wgpu::TextureFormat::Rg11b10Ufloat),
            exposure_format: Some(wgpu::TextureFormat::R32Float),
            read_only_depth: true,
            msaa_depth_resolve: true,
            sample_attached_depth: true,
            compute: true,
            compute_histogram: true,
            timestamps: true,
            depth_bias_clamp: true,
            max_texture_2d: 8192,
            max_texture_cube: 8192,
            max_bind_groups: 4,
            ray_tracing: true,
            rt_max_instances: 1 << 24,
        }
    }

    #[test]
    fn downlevel_masks_and_never_adds() {
        let caps = full();
        assert_eq!(caps.masked(DownlevelOverride::default()), caps);
        let gl = caps.masked(DownlevelOverride::webgl2());
        assert_eq!((gl.hdr_format, gl.bloom_format, gl.exposure_format), (None, None, None));
        assert!(!gl.compute && !gl.compute_histogram && !gl.read_only_depth && !gl.msaa_depth_resolve);
        assert!(!gl.compact_hdr_storage);
        let no_compute = caps.masked(DownlevelOverride {
            no_compute: true,
            ..Default::default()
        });
        assert!(no_compute.compact_hdr_format.is_some() && !no_compute.compact_hdr_storage);
        use wgpu::TextureFormat as F;
        assert_eq!(caps.hdr_sky_format(), Some(F::Rg11b10Ufloat), "compute writes it");
        assert_eq!(
            no_compute.hdr_sky_format(),
            Some(F::Rg11b10Ufloat),
            "render passes either way"
        );
        let mut no_storage = caps.clone();
        no_storage.compact_hdr_storage = false;
        assert_eq!(
            no_storage.hdr_sky_format(),
            Some(F::Rgba16Float),
            "compute writes Rgba16Float"
        );
        assert_eq!(gl.hdr_sky_format(), None);
        assert!(gl.timestamps && gl.depth_bias_clamp, "unrelated caps stay");
        let mut none = gl.clone();
        none.timestamps = false;
        assert_eq!(
            none.masked(DownlevelOverride::default()),
            none,
            "masking adds nothing back"
        );
    }

    #[test]
    fn gpu_paths_require_base_vertex() {
        assert_eq!(best_draw_path(true, true, true, true), DrawPath::GpuMultiDrawCount);
        assert_eq!(best_draw_path(true, true, true, false), DrawPath::GpuMultiDraw);
        assert_eq!(best_draw_path(true, true, false, false), DrawPath::GpuIndirect);
        assert_eq!(best_draw_path(true, false, true, true), DrawPath::CpuDirect);
        assert_eq!(best_draw_path(false, true, true, true), DrawPath::CpuDirect);
    }
}
