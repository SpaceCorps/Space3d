//! [`Renderer`]: device/queue ownership, surfaces, render targets, asset upload and capture.

mod capture;
mod surface;
#[cfg(test)]
mod tests;
mod uploads;

use crate::frame::FrameState;
use crate::gpu::Uploader;
use crate::pipeline::{DEPTH_FORMAT, OFFSCREEN_FORMAT, Pipelines};
use crate::stats::RenderStats;
use crate::texture::{SamplerCache, format_supported, white_texture};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Renderer errors.
#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    /// No suitable GPU adapter (headless CI without GPU, unsupported browser...).
    #[error("no suitable GPU adapter: {0}")]
    NoAdapter(String),
    /// Device creation failed.
    #[error("failed to create device: {0}")]
    Device(String),
    /// Surface creation/configuration failed.
    #[error("surface error: {0}")]
    Surface(String),
    /// GPU readback failed.
    #[error("capture failed: {0}")]
    Capture(String),
}

/// Construction options.
#[derive(Clone, Debug)]
pub struct RendererConfig {
    /// Initial width of the primary target (window surface or offscreen).
    pub width: u32,
    /// Initial height of the primary target.
    pub height: u32,
    /// MSAA samples for the primary target (1 or 4; clamped to what the device supports).
    pub msaa_samples: u32,
    /// Wait for vblank when presenting.
    pub vsync: bool,
    /// Adapter preference.
    pub power_preference: wgpu::PowerPreference,
    /// Restrict backends (`None` = platform default, overridable with `WGPU_BACKEND`). The
    /// default on Windows is DirectX 12 and Vulkan, and OpenGL only when no graphics card has
    /// either.
    pub backends: Option<wgpu::Backends>,
    /// Use a software adapter (e.g. lavapipe/WARP) if available.
    pub force_fallback_adapter: bool,
}

/// Folder to keep compiled pipelines in between runs (resource). Without it every run compiles
/// them anew. The [`Renderer`] opens its file there before the first frame
/// ([`Renderer::open_pipeline_cache`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PipelineCacheFolder(pub std::path::PathBuf);

impl Default for RendererConfig {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 720,
            msaa_samples: 1,
            vsync: true,
            power_preference: wgpu::PowerPreference::HighPerformance,
            backends: None,
            force_fallback_adapter: false,
        }
    }
}

pub use crate::caps::RenderCapabilities;

/// The device of a [`Renderer`] held out of the world between frames (resource): the
/// render-on-demand mode of `space3d_test::TestApp` keeps its renderer aside while the app
/// ticks and inserts this instead, so tick-time state sized by the device (the particle
/// budget, the off-screen LOD's aspect ratio) is the same as with the renderer in the world:
/// render-every-tick equals render-on-demand (graphics spec §4.3). Systems read the
/// [`Renderer`] first and fall back to this.
#[derive(Clone, Debug)]
pub struct RendererDevice {
    /// [`Renderer::capabilities`].
    pub capabilities: RenderCapabilities,
    /// [`Renderer::graphics_caps`].
    pub graphics: crate::caps::GraphicsCaps,
    /// [`Renderer::size`].
    pub size: (u32, u32),
}

impl RendererDevice {
    /// The device of `renderer`.
    pub fn of(renderer: &Renderer) -> Self {
        Self {
            capabilities: renderer.capabilities().clone(),
            graphics: renderer.graphics_caps().clone(),
            size: renderer.size(),
        }
    }
}

/// Color/MSAA/depth attachments for one render target size.
pub(crate) struct Attachments {
    pub width: u32,
    pub height: u32,
    pub samples: u32,
    pub format: wgpu::TextureFormat,
    /// Single-sample color texture (offscreen only; surfaces provide their own).
    pub color: Option<wgpu::Texture>,
    pub color_view: Option<wgpu::TextureView>,
    pub msaa_view: Option<wgpu::TextureView>,
    pub depth_view: wgpu::TextureView,
    /// A multisampled depth texture here is sampleable (`GraphicsCaps::msaa_depth_resolve`).
    pub msaa_depth_binding: bool,
}

impl Attachments {
    /// Color (offscreen only), MSAA color and depth attachments. The depth texture can be
    /// sampled (`TEXTURE_BINDING`, graphics spec §1.6) at 1 sample, and multisampled only with
    /// `msaa_depth_binding` (`GraphicsCaps::msaa_depth_resolve`: GL cannot sample multisampled
    /// depth, and a sampled depth texture there is a texture instead of a renderbuffer).
    pub fn new(
        device: &wgpu::Device,
        width: u32,
        height: u32,
        samples: u32,
        format: wgpu::TextureFormat,
        offscreen: bool,
        msaa_depth_binding: bool,
    ) -> Self {
        let size = wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        };
        let tex = |label, format, samples, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                texture_binding_view_dimension: None,
                label: Some(label),
                size,
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let color = offscreen.then(|| {
            tex(
                "space3d offscreen color",
                format,
                1,
                wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::TEXTURE_BINDING,
            )
        });
        let msaa_view = (samples > 1).then(|| {
            tex(
                "space3d msaa color",
                format,
                samples,
                wgpu::TextureUsages::RENDER_ATTACHMENT,
            )
            .create_view(&Default::default())
        });
        let depth_usage = if samples == 1 || msaa_depth_binding {
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING
        } else {
            wgpu::TextureUsages::RENDER_ATTACHMENT
        };
        let depth = tex("space3d depth", DEPTH_FORMAT, samples, depth_usage);
        Self {
            width: size.width,
            height: size.height,
            samples,
            format,
            msaa_depth_binding,
            color_view: color.as_ref().map(|c| c.create_view(&Default::default())),
            color,
            msaa_view,
            depth_view: depth.create_view(&Default::default()),
        }
    }
}

pub(crate) struct SurfaceState {
    pub surface: wgpu::Surface<'static>,
    pub config: wgpu::SurfaceConfiguration,
    /// Format of the views frames render into: the float scene in HDR, otherwise `config.format`, or its sRGB twin (listed in
    /// `config.view_formats`) when the surface itself has no sRGB format.
    pub view_format: wgpu::TextureFormat,
    /// The shader encodes sRGB itself (no sRGB format or view available).
    pub manual_srgb: bool,
    pub attachments: Attachments,
    /// A frame was acquired with the current configuration.
    pub presented: bool,
    /// (surface format, view format) of the SDR configuration, to return to from HDR.
    pub sdr_formats: (wgpu::TextureFormat, wgpu::TextureFormat),
    /// Set while the surface is configured in an extended-range color space.
    pub hdr: Option<crate::display::HdrSurfaceFormat>,
}

impl SurfaceState {
    /// Render without the sRGB view format: reconfigure the surface without it and encode sRGB
    /// in the shader instead.
    pub(crate) fn drop_srgb_view(&mut self, device: &wgpu::Device) {
        self.config.view_formats.clear();
        self.view_format = self.config.format;
        self.manual_srgb = !self.view_format.has_srgb_suffix();
        self.sdr_formats = (self.view_format, self.view_format);
        let a = &self.attachments;
        self.attachments = Attachments::new(
            device,
            a.width,
            a.height,
            a.samples,
            self.view_format,
            false,
            a.msaa_depth_binding,
        );
        self.surface.configure(device, &self.config);
    }
}

/// Whether a surface that reported `Lost` should be reconfigured without its sRGB view format
/// instead of being given up. On the web, wgpu reports a canvas configuration the browser
/// rejected as `Lost` (native wgpu validates view formats when configuring instead), so a
/// canvas that never produced a frame with a view format may have been refused because of it.
/// Recreating the surface would configure it the same way again, forever.
pub(crate) fn retry_without_view_formats(web: bool, presented: bool, config: &wgpu::SurfaceConfiguration) -> bool {
    web && !presented && !config.view_formats.is_empty()
}

/// Surface texture format and the format frames are rendered in, from a surface's supported
/// formats (`None` if there are none). An sRGB format is preferred. Browser WebGPU canvases
/// offer only `Bgra8Unorm`/`Rgba8Unorm`(/`Rgba16Float`), but allow an sRGB *view* of the
/// canvas texture: rendering through it keeps blending and MSAA resolves in linear space,
/// like native sRGB surfaces. Only formats without an sRGB twin (or devices without
/// `SURFACE_VIEW_FORMATS`) fall back to encoding sRGB in the shader, where blending then
/// operates on encoded values.
pub(crate) fn surface_formats(
    formats: &[wgpu::TextureFormat],
    view_formats_supported: bool,
) -> Option<(wgpu::TextureFormat, wgpu::TextureFormat)> {
    let first = *formats.first()?;
    if let Some(srgb) = formats.iter().copied().find(|f| f.has_srgb_suffix()) {
        return Some((srgb, srgb));
    }
    let view = first.add_srgb_suffix();
    Some((first, if view_formats_supported { view } else { first }))
}

/// The GPU renderer. Insert it as a resource (the platform runner does this for windows; use
/// [`Renderer::new_headless`] for tests/tools). Rendering happens in `Stage::Render`.
pub struct Renderer {
    #[cfg(all(
        any(feature = "dlss", feature = "dlss-provider"),
        target_arch = "x86_64",
        any(target_os = "windows", target_os = "linux")
    ))]
    pub(crate) temporal: Option<crate::dlss::Temporal>,
    pub(crate) instance: wgpu::Instance,
    pub(crate) adapter: wgpu::Adapter,
    pub(crate) device: wgpu::Device,
    pub(crate) queue: wgpu::Queue,
    pub(crate) caps: RenderCapabilities,
    pub(crate) config: RendererConfig,
    pub(crate) surface: Option<SurfaceState>,
    /// Capture target; also the primary target when headless.
    pub(crate) offscreen: Attachments,
    pub(crate) pipelines: Pipelines,
    pub(crate) samplers: SamplerCache,
    pub(crate) white: wgpu::TextureView,
    pub(crate) white_sampler: wgpu::Sampler,
    pub(crate) uploader: Uploader,
    pub(crate) frame: FrameState,
    pub(crate) stats: RenderStats,
    pub(crate) frame_index: u64,
    /// Snapshot of the `RenderOverlays` resource (see `overlay.rs`).
    pub(crate) overlays: crate::overlay::OverlayCache,
    /// Uncaptured wgpu errors so far (see [`install_error_handler`]).
    pub(crate) gpu_errors: Arc<AtomicU64>,
    /// The device was lost (`FrameInfo::device_lost`).
    pub(crate) device_lost: Arc<AtomicBool>,
    /// Graphics capabilities of the device, unmasked (`frame_graphics` is what
    /// [`Renderer::graphics_caps`] reports).
    pub(crate) graphics: crate::caps::GraphicsCaps,
    /// Shared node / overlay layouts.
    pub(crate) layouts: crate::node::FrameLayouts,
    /// Unique id of this renderer (see `FrameInfo::renderer`).
    pub(crate) id: u64,
    /// GPU pass timings (see [`Renderer::gpu_timings`]).
    pub(crate) gpu_timings: crate::timing::GpuTimings,
    /// Timestamp queries of the frame's passes (`FrameSettings::gpu_timing`).
    pub(crate) timer: crate::timing::GpuTimer,
    /// `graphics` masked by the last frame's `FrameSettings::downlevel`.
    pub(crate) frame_graphics: crate::caps::GraphicsCaps,
    /// Post-processing state: composite pipelines, per-camera history.
    pub(crate) post: crate::post::PostState,
    /// Frame-plan warnings already logged.
    pub(crate) plan_warnings: crate::frame::PlanWarnings,
    /// Snapshot of the `RenderNodes` resource and its schedule.
    pub(crate) nodes: crate::frame::NodeCache,
    /// Scene-input bind groups (group 1 of node and overlay passes) and depth resolves.
    pub(crate) scene_inputs: crate::frame::SceneInputs,
    /// The city effects' pipelines and G-buffers, created by the first camera that enables one.
    pub(crate) screen_fx: Option<crate::post::ScreenFx>,
    /// Hardware ray-tracing scene (acceleration structures); `Some` once a camera asked for a
    /// traced effect on a device that has ray queries.
    pub(crate) rt: Option<crate::rt::RtScene>,
    /// Frames since a traced effect last ran.
    pub(crate) rt_idle: u32,
    /// Submissions of the last [`crate::frame::MAX_FRAMES_IN_FLIGHT`] frames (slot: frame index
    /// modulo the count): `render_frame` waits for the oldest before it is replaced.
    pub(crate) in_flight: [Option<wgpu::SubmissionIndex>; crate::frame::MAX_FRAMES_IN_FLIGHT],
    /// Cubemaps, image-based lighting and shadows (graphics spec §2.6): the frame calls it at
    /// fixed points of `render_frame` and draws the depth views it requests.
    pub(crate) lighting: crate::lighting::Lighting,
    /// Depth views injected by [`crate::testing`] (renderer tests), drawn after the lighting's.
    pub(crate) injected_depth_views: Vec<crate::lighting::DepthViewRequest>,
    /// HDR display output (see `display.rs`).
    pub(crate) hdr: crate::display::HdrState,
    /// The file of the device's pipeline cache. (Dropped last: it is written then.)
    pub(crate) pipeline_cache: Option<space3d_pipeline_cache::CacheFile>,
}

/// What [`Renderer::prewarm`] builds, in addition to the post pipelines of the current post
/// cameras and every node's `prewarm` for the pass targets reachable in the current modes.
#[derive(Clone, Debug, Default)]
pub struct PrewarmRequest {
    /// Materials whose forward pipelines to build.
    pub materials: Vec<crate::Material>,
    /// Instance layouts to build them for ([`Renderer::prewarm`] adds the ECS layout).
    pub layouts: Vec<&'static crate::InstanceLayout>,
    /// Extra color formats to build for (e.g. the capture format when windowed).
    pub formats: Vec<wgpu::TextureFormat>,
}

/// Renderer ids: unique per process.
fn next_renderer_id() -> u64 {
    static ID: AtomicU64 = AtomicU64::new(1);
    ID.fetch_add(1, Ordering::Relaxed)
}

impl std::fmt::Debug for Renderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Renderer")
            .field("adapter", &self.caps.adapter.name)
            .field("backend", &self.caps.adapter.backend)
            .field("size", &self.size())
            .field("draw_path", &self.caps.best_draw_path)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
thread_local! {
    /// `(max_buffer_size, max_storage_buffer_binding_size)` requested instead of the adapter's
    /// limits (when lower) by renderers created on this thread, so tests run against a device that really
    /// enforces smaller limits (wgpu validation fails past them) — see
    /// `frame::tests::limited_app`.
    pub(crate) static TEST_LIMITS: std::cell::Cell<Option<(u64, u64)>> = const { std::cell::Cell::new(None) };
}

/// Route wgpu errors that no error scope captured through `tracing` instead of wgpu's default
/// handler, which panics. With `panic` (debug builds and tests) the error still panics after
/// being logged so bugs surface immediately; release builds log and keep running — skipping a
/// broken command buffer is better than crashing the game. Errors tend to repeat every frame,
/// so only the first ones and then every 1000th are logged.
///
/// Once the device is lost (driver reset, GPU removed, `destroy`), every resource created
/// afterwards is invalid and each use of one is reported as an error. Those are the expected
/// consequence of the loss, not bugs, so from the device-lost callback on they are only
/// logged, in debug builds too: a lost device degrades (captures fail, frames are dropped)
/// instead of crashing.
pub(crate) fn install_error_handler(device: &wgpu::Device, panic: bool) -> (Arc<AtomicU64>, Arc<AtomicBool>) {
    let count = Arc::new(AtomicU64::new(0));
    let lost = Arc::new(AtomicBool::new(false));
    let (counter, lost_seen, lost_flag) = (count.clone(), lost.clone(), lost.clone());
    device.on_uncaptured_error(Arc::new(move |err: wgpu::Error| {
        let n = counter.fetch_add(1, Ordering::Relaxed) + 1;
        let lost = lost_seen.load(Ordering::Acquire);
        if n <= 16 || n.is_multiple_of(1000) {
            if lost {
                tracing::warn!(occurrences = n, "wgpu error after the device was lost: {err}");
            } else {
                tracing::error!(occurrences = n, "wgpu error: {err}");
            }
        }
        if panic && !lost {
            panic!("wgpu error: {err}");
        }
    }));
    device.set_device_lost_callback(move |reason, message| {
        lost.store(true, Ordering::Release);
        match reason {
            wgpu::DeviceLostReason::Destroyed => tracing::debug!(%message, "GPU device destroyed"),
            _ => tracing::error!(?reason, %message, "GPU device lost"),
        }
    });
    (count, lost_flag)
}

/// Primary target size within `1..=max_dimension` (the device's `max_texture_dimension_2d`):
/// a larger surface or offscreen texture fails validation, which invalidates the frame's
/// whole command buffer, every frame. Oversized requests are clamped per axis and logged.
pub(crate) fn target_size(width: u32, height: u32, max_dimension: u32) -> (u32, u32) {
    let clamped = (width.clamp(1, max_dimension), height.clamp(1, max_dimension));
    if clamped.0 < width || clamped.1 < height {
        tracing::warn!(
            requested = ?(width, height),
            used = ?clamped,
            "primary target larger than the device's max_texture_dimension_2d; clamped"
        );
    }
    clamped
}

/// Display connection handed to wgpu (needed by GLES on Wayland/X11; unused elsewhere).
pub type DisplayHandle = Box<dyn wgpu::wgt::WgpuHasDisplayHandle>;

async fn create_instance(config: &RendererConfig, display: Option<DisplayHandle>) -> wgpu::Instance {
    // Opening OpenGL loads the graphics card's OpenGL driver, even when nothing is drawn with it.
    // Intel's (igxelpicd64.dll) can crash while Windows unloads it, after `main` has returned.
    #[cfg(windows)]
    let display = {
        // Shared, because a second instance may need it too.
        let display = display.map(std::sync::Arc::<dyn wgpu::wgt::WgpuHasDisplayHandle>::from);
        let handle = || display.clone().map(|d| Box::new(d) as DisplayHandle);
        if config.backends.is_none() && wgpu::Backends::from_env().is_none() {
            let instance = open_instance(Some(wgpu::Backends::PRIMARY), handle()).await;
            let adapters = instance.enumerate_adapters(wgpu::Backends::PRIMARY).await;
            let kinds = adapters.iter().map(|a| a.get_info().device_type);
            if works_without_gl(kinds, config.force_fallback_adapter) {
                return instance;
            }
        }
        handle()
    };
    open_instance(config.backends, display).await
}

/// Whether adapters of these kinds, all of DirectX 12 and Vulkan, leave no need for OpenGL.
/// Windows always has a software one, and an old graphics card on OpenGL is better than that.
#[cfg(any(windows, test))]
fn works_without_gl(mut kinds: impl Iterator<Item = wgpu::DeviceType>, software: bool) -> bool {
    kinds.any(|kind| (kind == wgpu::DeviceType::Cpu) == software)
}

async fn open_instance(backends: Option<wgpu::Backends>, display: Option<DisplayHandle>) -> wgpu::Instance {
    // Apple's Simulator ends the process when wgpu 31 asks it for an indirect command buffer, which it
    // does while a device is opened. Nothing anywhere else.
    space3d_metal_sim::refuse_indirect_command_buffers();
    let mut desc = match display {
        Some(d) => wgpu::InstanceDescriptor::new_with_display_handle_from_env(d),
        None => wgpu::InstanceDescriptor::new_without_display_handle_from_env(),
    };
    if let Some(b) = backends {
        desc.backends = b;
    }
    // Android: a debug build asks for wgpu's debug flags, which name every Vulkan object
    // (VK_EXT_debug_utils). The emulator's Vulkan driver crashes in that call
    // (vk_common_SetDebugUtilsObjectNameEXT, a null read while the device is created), and a
    // phone has no validation layers installed anyway. Off unless WGPU_DEBUG / WGPU_VALIDATION ask.
    #[cfg(target_os = "android")]
    {
        desc.flags = wgpu::InstanceFlags::empty().with_env();
    }
    #[cfg(target_arch = "wasm32")]
    {
        wgpu::util::new_instance_with_webgpu_detection(desc).await
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        wgpu::Instance::new(desc)
    }
}

impl Renderer {
    /// Headless renderer with an offscreen `width`x`height` target (default settings).
    pub async fn new_headless(width: u32, height: u32) -> Result<Self, RenderError> {
        Self::new_headless_with(RendererConfig {
            width,
            height,
            ..Default::default()
        })
        .await
    }

    /// Headless renderer with explicit configuration.
    pub async fn new_headless_with(config: RendererConfig) -> Result<Self, RenderError> {
        let instance = create_instance(&config, None).await;
        Self::from_instance(instance, None, config).await
    }

    /// Renderer presenting to a window/canvas. `target` is typically an `Arc<winit::Window>`
    /// (native) or a `wgpu::SurfaceTarget::Canvas` (web).
    pub async fn new_with_surface(
        target: impl Into<wgpu::SurfaceTarget<'static>>,
        config: RendererConfig,
    ) -> Result<Self, RenderError> {
        Self::new_with_surface_and_display(target, None, config).await
    }

    /// Like [`Self::new_with_surface`], also passing the platform display connection (e.g.
    /// winit's `OwnedDisplayHandle`), which the GLES backend needs on Wayland/X11.
    pub async fn new_with_surface_and_display(
        target: impl Into<wgpu::SurfaceTarget<'static>>,
        display: Option<DisplayHandle>,
        config: RendererConfig,
    ) -> Result<Self, RenderError> {
        let instance = create_instance(&config, display).await;
        let surface = instance
            .create_surface(target)
            .map_err(|e| RenderError::Surface(e.to_string()))?;
        Self::from_instance(instance, Some(surface), config).await
    }

    async fn from_instance(
        instance: wgpu::Instance,
        surface: Option<wgpu::Surface<'static>>,
        config: RendererConfig,
    ) -> Result<Self, RenderError> {
        if crate::gpu_disabled_by_env() {
            return Err(RenderError::NoAdapter("SPACE3D_NO_GPU is set".into()));
        }
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: config.power_preference,
                force_fallback_adapter: config.force_fallback_adapter,
                compatible_surface: surface.as_ref(),
                apply_limit_buckets: false,
            })
            .await
            .map_err(|e| RenderError::NoAdapter(e.to_string()))?;
        let wanted = Self::wanted_features();
        #[cfg_attr(not(test), expect(unused_mut))]
        let mut required_limits = adapter.limits();
        #[cfg(test)]
        if let Some((buffer, binding)) = TEST_LIMITS.get() {
            required_limits.max_buffer_size = buffer.min(required_limits.max_buffer_size);
            required_limits.max_storage_buffer_binding_size =
                binding.min(required_limits.max_storage_buffer_binding_size);
        }
        let rt_features = crate::caps::ray_tracing_features(&adapter);
        let mut descriptor = wgpu::DeviceDescriptor {
            label: Some("space3d device"),
            required_features: (adapter.features() & wanted) | rt_features,
            required_limits,
            // Memory is taken in blocks of up to 64 MB instead of 256. Buffers, images and host memory
            // have blocks of their own, and what stays empty in them is of no use to anybody else.
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        };
        if !rt_features.is_empty() {
            // SAFETY: ray queries are wgpu's experimental feature; the renderer uses them behind
            // `PostProcess::rt` only, with validated acceleration structures (src/docs/graphics/ray-tracing.md).
            descriptor.experimental_features = unsafe { wgpu::ExperimentalFeatures::enabled() };
        }
        let (device, queue) = adapter
            .request_device(&descriptor)
            .await
            .map_err(|e| RenderError::Device(e.to_string()))?;
        Self::from_parts(instance, adapter, device, queue, surface, config)
    }

    /// Optional device features the renderer uses when the adapter has them (besides ray
    /// tracing, which [`Self::new_headless`] and the windowed constructors also request). A
    /// device made elsewhere for [`Self::from_device`] should enable `adapter.features() &
    /// Renderer::wanted_features()`.
    pub fn wanted_features() -> wgpu::Features {
        wgpu::Features::INDIRECT_FIRST_INSTANCE
            | wgpu::Features::MULTI_DRAW_INDIRECT_COUNT
            | wgpu::Features::FLOAT32_FILTERABLE
            | wgpu::Features::TEXTURE_COMPRESSION_BC
            | wgpu::Features::TEXTURE_COMPRESSION_ASTC
            | wgpu::Features::TEXTURE_COMPRESSION_ETC2
            | wgpu::Features::PIPELINE_CACHE
            | crate::caps::WANTED_FEATURES
    }

    /// Headless renderer on a device created by the caller: an XR runtime that must create
    /// the Vulkan instance and device itself (OpenXR `XR_KHR_vulkan_enable2`, wrapped with
    /// wgpu's hal interop), or an app sharing its device with other wgpu code. The device
    /// should have `adapter.features() & Renderer::wanted_features()` and the adapter's limits;
    /// whatever it lacks the renderer detects and works without, like on any device.
    pub fn from_device(
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
        config: RendererConfig,
    ) -> Result<Self, RenderError> {
        if crate::gpu_disabled_by_env() {
            return Err(RenderError::NoAdapter("SPACE3D_NO_GPU is set".into()));
        }
        Self::from_parts(instance, adapter, device, queue, None, config)
    }

    pub(crate) fn from_parts(
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
        surface: Option<wgpu::Surface<'static>>,
        mut config: RendererConfig,
    ) -> Result<Self, RenderError> {
        let (gpu_errors, device_lost) = install_error_handler(&device, cfg!(debug_assertions));
        let caps = RenderCapabilities::detect(&adapter, &device);
        tracing::info!(
            adapter = %caps.adapter.name,
            backend = ?caps.adapter.backend,
            draw_path = ?caps.best_draw_path,
            "space3d renderer initialised"
        );
        config.msaa_samples = if config.msaa_samples > 1 { caps.max_msaa } else { 1 };
        (config.width, config.height) =
            target_size(config.width, config.height, device.limits().max_texture_dimension_2d);
        let graphics = crate::caps::GraphicsCaps::detect(&adapter, &device, &caps);
        let offscreen = Attachments::new(
            &device,
            config.width,
            config.height,
            config.msaa_samples,
            OFFSCREEN_FORMAT,
            true,
            graphics.msaa_depth_resolve,
        );
        // wgpu's GL backend compiles GLSL ES 3.00 on WebGL2 and GLES 3.0 (no compute shaders);
        // GLES 3.1+ (compute) has what custom shaders may use beyond it.
        let glsl_es_300 = caps.adapter.backend == wgpu::Backend::Gl
            && !adapter
                .get_downlevel_capabilities()
                .flags
                .contains(wgpu::DownlevelFlags::COMPUTE_SHADERS);
        let mut pipelines = Pipelines::new(&device, caps.compute && caps.indirect, glsl_es_300);
        pipelines.depth_bias_clamp = graphics.depth_bias_clamp;
        let white = white_texture(&device, &queue);
        let mut samplers = SamplerCache::default();
        let white_sampler = samplers.get(&device, Default::default());
        let frame = FrameState::new(&caps, &device);
        let uploader = Uploader::new(&device);
        let layouts = crate::node::FrameLayouts::new(&device, &pipelines.view_bgl);
        let mut gpu_timings = crate::timing::GpuTimings::default();
        gpu_timings.supported = graphics.timestamps;
        let post = crate::post::PostState::new(&device, &graphics);
        let scene_inputs = crate::frame::SceneInputs::new(&device, &queue, &layouts);
        let lighting = crate::lighting::Lighting::new(&device, &queue, &graphics);
        let timer = crate::timing::GpuTimer::new(graphics.timestamps, queue.get_timestamp_period());
        let mut renderer = Self {
            #[cfg(all(
                any(feature = "dlss", feature = "dlss-provider"),
                target_arch = "x86_64",
                any(target_os = "windows", target_os = "linux")
            ))]
            temporal: None,
            instance,
            adapter,
            device,
            queue,
            caps,
            config,
            surface: None,
            offscreen,
            pipelines,
            samplers,
            white,
            white_sampler,
            uploader,
            frame,
            stats: RenderStats::default(),
            frame_index: 0,
            overlays: Default::default(),
            gpu_errors,
            device_lost,
            layouts,
            id: next_renderer_id(),
            gpu_timings,
            timer,
            frame_graphics: graphics.clone(),
            graphics,
            post,
            plan_warnings: Default::default(),
            nodes: Default::default(),
            scene_inputs,
            screen_fx: None,
            rt: None,
            rt_idle: 0,
            in_flight: Default::default(),
            lighting,
            injected_depth_views: Vec::new(),
            hdr: Default::default(),
            pipeline_cache: None,
        };
        if let Some(surface) = surface {
            renderer.configure_surface(surface)?;
        }
        Ok(renderer)
    }

    /// MSAA sample count of the primary target.
    pub fn msaa_samples(&self) -> u32 {
        self.config.msaa_samples
    }

    /// Current primary target size (as requested, within the device's texture size limit).
    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    /// The wgpu device.
    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    /// The wgpu queue.
    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    /// Adapter capabilities and chosen draw path.
    pub fn capabilities(&self) -> &RenderCapabilities {
        &self.caps
    }

    /// Stats of the last rendered frame.
    pub fn stats(&self) -> &RenderStats {
        &self.stats
    }

    /// Format of the targets overlays draw into when windowed: the surface format, or its sRGB
    /// view format where the surface itself has no sRGB format (browser WebGPU canvases), and
    /// in HDR ([`crate::HdrOutput`]) the format of the overlay layer. It changes if a browser
    /// rejects the sRGB view format and when HDR output starts or stops, so overlays should
    /// check it every frame.
    pub fn surface_format(&self) -> Option<wgpu::TextureFormat> {
        self.surface.as_ref().map(|s| match s.hdr {
            Some(_) => crate::display::UI_FORMAT,
            None => s.view_format,
        })
    }

    /// Whether textures of `format` can be uploaded and sampled by materials: compressed
    /// formats need device features, and the format must be filterable float (integer and
    /// depth formats never are; 32-bit float only with `FLOAT32_FILTERABLE`).
    pub fn supports_texture_format(&self, format: wgpu::TextureFormat) -> bool {
        format_supported(&self.adapter, &self.device, format)
    }

    /// Build error of the current version of a [`crate::CustomShader`], once a draw has used it
    /// (its draws then use the built-in shader) or a post camera graded with it
    /// (`ColorGrading::shader`: grading then runs without the hooks). `None` while it builds fine
    /// or is unused.
    pub fn shader_error(&self, shader: crate::ShaderHandle) -> Option<&str> {
        self.pipelines
            .custom_error(shader)
            .or_else(|| self.post.shader_error(shader))
    }

    /// Portability warning of the current version of a [`crate::CustomShader`], once a draw has
    /// used it: the shader builds and draws on this device, but uses what WebGL2 / GLES 3.0
    /// (GLSL ES 3.00) lacks, so on those devices it fails to build and its draws use the
    /// built-in shader (see [`crate::CustomShader`], "Portability"). Also logged once through
    /// `tracing`. `None` for portable shaders, and on WebGL2 / GLES 3.0 devices themselves,
    /// where such a shader is a [`Self::shader_error`].
    pub fn shader_warning(&self, shader: crate::ShaderHandle) -> Option<&str> {
        self.pipelines.custom_warning(shader)
    }

    /// Number of wgpu errors that reached the uncaptured-error handler so far. Release builds
    /// log these instead of panicking; tests and tools can assert that it stays 0.
    pub fn gpu_error_count(&self) -> u64 {
        self.gpu_errors.load(Ordering::Relaxed)
    }

    /// Non-blocking device poll: fires pending map callbacks (captures, staging recycling).
    pub fn poll(&self) {
        let _ = self.device.poll(wgpu::PollType::Poll);
    }

    /// Graphics capabilities of the device (one probe for every graphics feature), masked by
    /// [`crate::FrameSettings::downlevel`] as of the last rendered frame (unmasked before the
    /// first frame).
    pub fn graphics_caps(&self) -> &crate::caps::GraphicsCaps {
        &self.frame_graphics
    }

    /// Shared layouts for render nodes and overlays (renderer lifetime).
    pub fn frame_layouts(&self) -> &crate::node::FrameLayouts {
        &self.layouts
    }

    /// Unique id of this renderer: a new renderer (or device) has a new one, so nodes rebuild
    /// their GPU state.
    pub fn renderer_id(&self) -> u64 {
        self.id
    }

    /// GPU pass timings of a recent frame ([`crate::FrameSettings::gpu_timing`]).
    pub fn gpu_timings(&self) -> &crate::timing::GpuTimings {
        &self.gpu_timings
    }

    /// Last read-back exposure (stops, incl. compensation) of a post camera
    /// ([`crate::FrameSettings::read_exposure`]).
    pub fn camera_exposure(&self, camera: space3d_core::Entity) -> Option<f32> {
        self.post.camera_exposure(camera)
    }

    /// Forget a camera's temporal post history (auto exposure snaps next frame).
    pub fn reset_post_history(&mut self, camera: space3d_core::Entity) {
        self.post.reset_history(camera);
    }

    /// Take compiled pipelines from a file in `folder`, and keep new ones there for the next
    /// run. Returns whether the device can do that: only Vulkan has such a cache
    /// (`wgpu::Features::PIPELINE_CACHE`). The pipelines that this renderer compiled before are
    /// not in it, so open it early; a [`PipelineCacheFolder`] does so for the renderer of an app.
    ///
    /// `folder` is made when it does not exist and gets one file for each graphics card. It has
    /// to be one that only the user's own programs write to, such as a folder of the game in
    /// the user's cache folder. A second call changes nothing.
    pub fn open_pipeline_cache(&mut self, folder: &std::path::Path) -> bool {
        if self.pipeline_cache.is_none() {
            let card = &self.caps.adapter;
            self.pipeline_cache = space3d_pipeline_cache::CacheFile::open(&self.device, card, folder);
        }
        self.pipeline_cache.is_some()
    }

    /// Write the compiled pipelines to the file of [`Self::open_pipeline_cache`] now, and say
    /// whether there were new ones. The renderer does this by itself some seconds after the last
    /// new pipeline and when it is dropped; call it before a `std::process::exit`, which drops
    /// nothing.
    pub fn save_pipeline_cache(&self) -> std::io::Result<bool> {
        self.pipeline_cache.as_ref().map_or(Ok(false), |cache| cache.save())
    }

    /// Build pipelines ahead of use (loading screens: WebGL2 links programs at creation, 50–150
    /// ms each): for the pass signatures of the last rendered frame (render one frame of the
    /// scene first) and `request.formats` on primary views (the capture format when windowed),
    /// the forward pipelines of `request.materials` × instance layouts, every render node's
    /// `prewarm` for the targets its slots draw with, and the post pipelines of the post groups'
    /// targets (the composite, FXAA and the bloom chain in both chain formats). Each material's
    /// forward pipeline gets the class bits it has on each layout, its maps' texture kinds (as
    /// the last frame resolved them; single-layer for maps no frame has drawn yet) and the last
    /// frame's frame-wide overrides (shading model, normal maps, the casting light's filter);
    /// casters also get their depth pipeline when the last frame drew a shadow. The mesh
    /// pipelines compile at the same time; with [`crate::PipelineBuilds::background`] this does
    /// not wait for them ([`crate::RenderStats::pending_pipelines`] counts what is missing).
    pub fn prewarm(&mut self, request: &PrewarmRequest) {
        self.prewarm_pipelines(request, None, false);
    }

    /// Build pipelines for explicitly instanced materials before the first visible batch.
    /// Uses only the requested layouts and the last frame's views (the primary display
    /// before the first view). Resolves custom shaders directly from the asset store.
    /// Native non-GL backends prepare custom forward pipelines on workers. A draw
    /// that needs a pipeline sooner can still build it on demand. As with
    /// [`Self::prewarm`], unseen textures are assumed single-layer.
    pub fn prewarm_instances(&mut self, request: &PrewarmRequest, assets: &crate::RenderAssets) {
        self.prewarm_pipelines(request, Some(assets), false);
    }

    /// Number of speculative forward builds still awaiting collection. A caller
    /// feeding materials in batches can use this to limit work on the compute pool.
    pub fn pending_forward_pipelines(&self) -> usize {
        self.pipelines.warming_count()
    }

    /// Request the variants of [Self::prewarm] (None) or [Self::prewarm_instances] (Some).
    /// On native non-GL devices, return without waiting for mesh and post builds.
    /// Render nodes still prepare on the calling thread. Normal draws keep the
    /// configured [crate::PipelineBuilds] policy. The default waits for mesh builds.
    /// Web and GL use synchronous preparation on the owning thread.
    pub fn prewarm_background(&mut self, request: &PrewarmRequest, instances: Option<&crate::RenderAssets>) {
        self.prewarm_pipelines(request, instances, true);
    }

    /// Where a cubemap is on its way to being usable as an environment, as of the last rendered
    /// frame: `Missing` for cubemaps that frame did not have (removed, or added since),
    /// `Uploading` until it is on the GPU, then `Baking` (the passes left of its environment
    /// bake, which starts in the first frame a camera's `EnvironmentLight` uses it) until
    /// `Ready`; `Failed` if the upload failed (logged).
    pub fn environment_state(&self, cubemap: crate::handles::CubemapHandle) -> crate::lighting::api::EnvironmentState {
        self.lighting.environment_state(cubemap)
    }
}
