//! Optional Vulkan DLSS Super Resolution for a single primary HDR camera.
//! Use one context per renderer. Supply unjittered current-to-previous motion in
//! input pixels and apply the returned jitter to the camera before rendering.
//! The returned linear HDR texture is for a custom compositor or capture.

use crate::{RenderError, Renderer, RendererConfig};
#[cfg(feature = "dlss")]
pub use dlss_wgpu::DlssPerfQualityMode as Quality;
#[cfg(feature = "dlss")]
use dlss_wgpu::super_resolution::{
    DlssSuperResolution, DlssSuperResolutionExposure, DlssSuperResolutionRenderParameters,
};
#[cfg(feature = "dlss")]
use dlss_wgpu::{DlssFeatureFlags as Flags, DlssSdk, FeatureSupport};
pub use uuid::Uuid;

#[cfg(not(feature = "dlss"))]
pub mod provider;
#[cfg(not(feature = "dlss"))]
use provider::{Frame as DlssSuperResolutionRenderParameters, Resolution as DlssSuperResolution, Sdk};

/// Quality is the mode offered by the optional game provider.
#[cfg(not(feature = "dlss"))]
pub enum Quality {
    /// Prioritize image quality.
    Quality,
}

/// Device-bound DLSS history and full-resolution output.
pub struct Dlss {
    sr: DlssSuperResolution,
    owner: u64,
    output: wgpu::TextureView,
    motion: wgpu::TextureView,
    previous: Option<u64>,
}

fn error(e: impl std::fmt::Display) -> RenderError {
    RenderError::Device(format!("DLSS: {e}"))
}

impl Dlss {
    /// Initialize once at startup with the application's persistent NGX project ID.
    /// On failure the caller can use Renderer::new_headless instead. The returned
    /// renderer runs at the recommended input size with one sample per pixel.
    pub async fn new(project: Uuid, size: [u32; 2], quality: Quality) -> Result<(Renderer, Self), RenderError> {
        let config = RendererConfig {
            width: size[0],
            height: size[1],
            ..Default::default()
        };
        let (mut renderer, dlss, _) = Self::initialize(project, config, None, quality).await?;
        let [w, h] = dlss.input_size();
        renderer.resize(w, h);
        Ok((renderer, dlss))
    }

    async fn initialize(
        project: Uuid,
        config: RendererConfig,
        target: Option<wgpu::SurfaceTarget<'static>>,
        quality: Quality,
    ) -> Result<(Renderer, Self, Sdk), RenderError> {
        let size = [config.width, config.height];
        if crate::gpu_disabled_by_env() || size.contains(&0) {
            return Err(error("GPU disabled or empty target"));
        }
        #[cfg(not(feature = "dlss"))]
        let mut provider = provider::create().map_err(error)?;
        #[cfg(not(feature = "dlss"))]
        let instance = provider.open(project.as_u128()).map_err(error)?;
        #[cfg(feature = "dlss")]
        let mut support = FeatureSupport::default();
        #[cfg(feature = "dlss")]
        let instance = dlss_wgpu::create_instance(
            project,
            &wgpu::InstanceDescriptor::new_without_display_handle_from_env(),
            &mut support,
        )
        .map_err(|e| error(format!("instance: {e}")))?;
        let surface = target.map(|t| instance.create_surface(t)).transpose().map_err(error)?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: config.power_preference,
                compatible_surface: surface.as_ref(),
                ..Default::default()
            })
            .await
            .map_err(|e| error(format!("adapter: {e}")))?;
        if size.into_iter().max().unwrap() > adapter.limits().max_texture_dimension_2d {
            return Err(error("output exceeds device limits"));
        }
        let rt = crate::caps::ray_tracing_features(&adapter);
        let mut desc = wgpu::DeviceDescriptor {
            required_limits: adapter.limits(),
            required_features: (adapter.features() & Renderer::wanted_features()) | rt,
            ..Default::default()
        };
        if !rt.is_empty() {
            // SAFETY: same opt-in and validated scene structures as Renderer::from_instance.
            desc.experimental_features = unsafe { wgpu::ExperimentalFeatures::enabled() };
        }
        #[cfg(not(feature = "dlss"))]
        let (device, queue, sdk) = provider.device(&adapter, &desc).map_err(error)?;
        #[cfg(feature = "dlss")]
        let (device, queue, sdk) = {
            let (device, queue) = dlss_wgpu::request_device(project, &adapter, &desc, &mut support, None)
                .map_err(|e| error(format!("device: {e}")))?;
            if !support.super_resolution_supported {
                return Err(error("Super Resolution unavailable"));
            }
            let sdk = DlssSdk::new(project, device.clone()).map_err(|e| error(format!("SDK: {e}")))?;

            (device, queue, sdk)
        };
        let renderer = Renderer::from_parts(instance, adapter, device, queue, surface, config)?;
        let dlss = Self::context(
            &sdk,
            renderer.device(),
            renderer.queue(),
            renderer.renderer_id(),
            size,
            quality,
        )?;
        Ok((renderer, dlss, sdk))
    }

    fn context(
        sdk: &Sdk,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        owner: u64,
        size: [u32; 2],
        quality: Quality,
    ) -> Result<Self, RenderError> {
        #[cfg(not(feature = "dlss"))]
        let sr = match quality {
            Quality::Quality => sdk.context(device, queue, size).map_err(error)?,
        };
        #[cfg(feature = "dlss")]
        let sr = DlssSuperResolution::new(
            size,
            quality,
            Flags::HighDynamicRange | Flags::LowResolutionMotionVectors | Flags::AutoExposure | Flags::InvertedDepth,
            sdk.clone(),
            device,
            queue,
        )
        .map_err(|e| error(format!("context: {e}")))?;
        let [width, height] = sr.render_resolution();
        use wgpu::TextureUsages as U;
        let view = |label, [width, height]: [u32; 2], format, usage| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                    format,
                    dimension: wgpu::TextureDimension::D2,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                    usage,
                    mip_level_count: 1,
                    sample_count: 1,
                })
                .create_view(&Default::default())
        };
        let output = view(
            "DLSS HDR",
            size,
            wgpu::TextureFormat::Rgba16Float,
            U::STORAGE_BINDING | U::TEXTURE_BINDING | U::COPY_SRC,
        );
        let motion = view(
            "DLSS motion",
            [width, height],
            wgpu::TextureFormat::Rg16Float,
            U::TEXTURE_BINDING | U::RENDER_ATTACHMENT | U::COPY_DST,
        );
        Ok(Self {
            sr,
            owner,
            output,
            motion,
            previous: None,
        })
    }

    /// Camera input dimensions. Keep render scale at 1.
    pub fn input_size(&self) -> [u32; 2] {
        self.sr.render_resolution()
    }

    /// Projection jitter in input pixels for this sample.
    pub fn jitter(&self, frame: u32) -> [f32; 2] {
        self.sr.suggested_jitter(frame, self.input_size())
    }

    /// Write motion here before each resolve. Zero is correct only for a still scene and camera.
    pub fn motion(&self) -> &wgpu::TextureView {
        &self.motion
    }

    /// Resolve the most recently rendered scene. Pass the jitter actually used,
    /// and reset history on cuts. Submit motion writes before calling this.
    pub fn resolve(
        &mut self,
        renderer: &Renderer,
        jitter: [f32; 2],
        cut: bool,
    ) -> Result<&wgpu::TextureView, RenderError> {
        let frame = renderer.frame_index;
        if renderer.renderer_id() != self.owner
            || self.previous == Some(frame)
            || !jitter.into_iter().all(f32::is_finite)
        {
            return Err(error("wrong renderer, duplicate frame or invalid jitter"));
        }
        let t = renderer
            .frame
            .targets
            .intermediate_textures(crate::frame::GroupTarget::Primary)
            .ok_or_else(|| error("enable HDR post processing"))?;
        if t.scene_frame != frame
            || [t.scene.width(), t.scene.height()] != self.input_size()
            || t.scene.format() != wgpu::TextureFormat::Rgba16Float
            || t.depth.texture().sample_count() != 1
        {
            return Err(error(
                "expected a fresh single-sample RGBA16F scene at the recommended size",
            ));
        }
        let mut encoder = renderer.device().create_command_encoder(&Default::default());
        let commands = self
            .sr
            .render(
                DlssSuperResolutionRenderParameters {
                    color: &t.scene.create_view(&Default::default()),
                    depth: &t.depth,
                    motion_vectors: &self.motion,
                    #[cfg(feature = "dlss")]
                    exposure: DlssSuperResolutionExposure::Automatic,
                    #[cfg(feature = "dlss")]
                    bias: None,
                    dlss_output: &self.output,
                    reset: cut || self.previous.and_then(|n| n.checked_add(1)) != Some(frame),
                    jitter_offset: jitter,
                    #[cfg(feature = "dlss")]
                    partial_texture_size: Some(self.input_size()),
                    #[cfg(feature = "dlss")]
                    motion_vector_scale: Some([1., 1.]),
                },
                &mut encoder,
                &renderer.adapter,
            )
            .map_err(|e| error(format!("evaluate: {e}")))?;
        renderer
            .queue()
            .submit([encoder.finish(), commands])
            .ok_or_else(|| error("submission failed"))?;
        self.previous = Some(frame);
        Ok(&self.output)
    }
}

#[cfg(feature = "dlss")]
type Sdk = std::sync::Arc<std::sync::Mutex<DlssSdk>>;
mod temporal;
pub(crate) use temporal::{Sample, Temporal};
