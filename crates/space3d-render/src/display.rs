//! HDR display output: showing highlights brighter than SDR white on a monitor that can.
//!
//! The scene is already rendered in HDR ([`crate::HdrMode`]); without this it is tonemapped into
//! 0..1 and presented in an 8-bit sRGB window. With [`HdrOutput`] asked for, and a surface and
//! display that can, the window becomes a float surface in an extended-range color space and:
//!
//! * frames render into a float target of the window's size, where 1.0 is **SDR white**;
//! * the composite tonemaps with the display's headroom ([`crate::Tonemapper::apply_hdr`]):
//!   the SDR look below white, highlights up to the display's peak above it;
//! * overlays after tonemapping (the UI) draw into a transparent sRGB layer of their own, so they
//!   look and blend exactly as in SDR;
//! * a last pass puts that layer over the scene and encodes the result for the surface.
//!
//! Captures ([`crate::Renderer::capture`]) stay SDR; [`crate::Renderer::capture_display_hdr_blocking`]
//! returns the frame as an HDR window would present it.

use crate::node::FULLSCREEN_WGSL;
use crate::output::OUTPUT_WGSL;
use crate::pipeline::OFFSCREEN_FORMAT;
use crate::renderer::{Attachments, Renderer, SurfaceState};

/// Frames between two queries of the display and of the surface's color spaces.
const QUERY_INTERVAL: u64 = 60;

/// Format of the float target frames render into while the window is in HDR (and of the surface).
pub(crate) const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Format of the overlay layer: the sRGB format the offscreen target has, so overlays build the
/// same pipelines and blend as they do in an SDR window.
pub(crate) const UI_FORMAT: wgpu::TextureFormat = OFFSCREEN_FORMAT;

/// SDR white in nits where nothing says otherwise (ITU-R BT.2408's reference white).
pub const DEFAULT_PAPER_WHITE_NITS: f32 = 203.0;
/// Peak luminance in nits where the display reports none.
pub const DEFAULT_PEAK_NITS: f32 = 1000.0;
/// Headroom (peak / SDR white) where the platform reports neither nits nor a headroom (browsers).
const UNKNOWN_HEADROOM: f32 = 4.0;
/// Luminance of 1.0 in Windows' scRGB.
const SCRGB_NITS: f32 = 80.0;

/// When the window is presented in HDR.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum HdrOutputMode {
    /// SDR: the window as it has always been.
    #[default]
    Off,
    /// HDR when the surface offers an extended-range color space **and** the display the window
    /// is on reports that it shows HDR (Windows: "Use HDR" on for that monitor). Follows the
    /// window between displays and the system setting.
    Auto,
    /// HDR whenever the surface offers it, whatever the display reports.
    On,
}

/// Resource: HDR display output of the window. Read every frame; change it at any time.
///
/// ```
/// use space3d_render::{HdrOutput, HdrOutputMode};
/// let hdr = HdrOutput { mode: HdrOutputMode::Auto, ..Default::default() };
/// assert_eq!(hdr.paper_white_nits, None, "the system's SDR white");
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HdrOutput {
    /// When to present in HDR.
    pub mode: HdrOutputMode,
    /// Brightness of SDR white (the UI, a white sheet) in nits. `None`: the system's SDR white
    /// (Windows' "SDR content brightness"), else [`DEFAULT_PAPER_WHITE_NITS`]. Ignored where
    /// the platform only deals in multiples of SDR white (macOS).
    pub paper_white_nits: Option<f32>,
    /// Brightest highlight in nits. `None`: the display's reported peak, else
    /// [`DEFAULT_PEAK_NITS`].
    pub peak_nits: Option<f32>,
}

/// What the window presents ([`crate::Renderer::hdr_status`]), for settings screens.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct HdrStatus {
    /// The window's surface offers an extended-range color space with this graphics API.
    pub supported: bool,
    /// The display the window is on shows HDR; `None` when the platform does not say.
    pub display_hdr: Option<bool>,
    /// The window is in HDR now.
    pub active: bool,
    /// Brightest highlight as a multiple of SDR white; 1 when not active.
    pub headroom: f32,
    /// SDR white and peak in nits, where the platform deals in nits (Windows) and HDR is active.
    pub paper_white_nits: Option<f32>,
    /// See [`Self::paper_white_nits`].
    pub peak_nits: Option<f32>,
}

impl Default for HdrStatus {
    fn default() -> Self {
        Self {
            supported: false,
            display_hdr: None,
            active: false,
            headroom: 1.0,
            paper_white_nits: None,
            peak_nits: None,
        }
    }
}

/// The surface configuration of an HDR window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HdrSurfaceFormat {
    pub color_space: wgpu::SurfaceColorSpace,
    /// The surface expects sRGB-encoded values (continued above 1), not linear ones.
    pub encoded: bool,
}

/// The extended-range color space to use with a surface, `None` if it has none: linear scRGB
/// (DirectX 12, Vulkan, Metal), else extended sRGB (browsers).
pub(crate) fn hdr_surface_format(caps: &wgpu::SurfaceCapabilities) -> Option<HdrSurfaceFormat> {
    let spaces = caps.color_spaces(HDR_FORMAT);
    if spaces.contains(wgpu::SurfaceColorSpaces::EXTENDED_SRGB_LINEAR) {
        Some(HdrSurfaceFormat {
            color_space: wgpu::SurfaceColorSpace::ExtendedSrgbLinear,
            encoded: false,
        })
    } else if spaces.contains(wgpu::SurfaceColorSpaces::EXTENDED_SRGB) {
        Some(HdrSurfaceFormat {
            color_space: wgpu::SurfaceColorSpace::ExtendedSrgb,
            encoded: true,
        })
    } else {
        None
    }
}

/// Whether a display shows HDR; `None` when the platform does not say. Apple's *potential*
/// headroom counts: the current one is 1 until something asks for more.
pub(crate) fn display_shows_hdr(info: &wgpu::DisplayHdrInfo) -> Option<bool> {
    if let Some(h) = info.headroom.and_then(|h| h.potential.or(h.current))
        && h.is_finite()
    {
        return Some(h > 1.0);
    }
    info.coarse.and_then(|c| c.high_dynamic_range)
}

/// How this frame is presented.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DisplayPlan {
    /// The window is presented through the float frame and its extended-range surface.
    pub active: bool,
    /// Highlights end here (1 = SDR white).
    pub headroom: f32,
    /// Surface value of SDR white.
    pub scale: f32,
    pub paper_white_nits: Option<f32>,
    pub peak_nits: Option<f32>,
}

impl Default for DisplayPlan {
    fn default() -> Self {
        Self::SDR
    }
}

impl DisplayPlan {
    pub const SDR: Self = Self {
        active: false,
        headroom: 1.0,
        scale: 1.0,
        paper_white_nits: None,
        peak_nits: None,
    };
}

fn positive(v: Option<f32>) -> Option<f32> {
    v.filter(|v| v.is_finite() && *v > 0.0)
}

/// Plan the presentation of a window: `supported`, its surface has an extended-range color
/// space; `info`, its display; `scrgb_nits`, 1.0 of a linear surface is 80 nits (Windows) and
/// not SDR white (everywhere else).
pub(crate) fn plan_display(
    output: &HdrOutput,
    info: &wgpu::DisplayHdrInfo,
    supported: bool,
    scrgb_nits: bool,
) -> DisplayPlan {
    let shows = display_shows_hdr(info);
    let active = supported
        && match output.mode {
            HdrOutputMode::Off => false,
            HdrOutputMode::Auto => shows == Some(true),
            HdrOutputMode::On => true,
        };
    if !active {
        return DisplayPlan::SDR;
    }
    // Forced onto a display that shows SDR: the SDR picture, nothing brighter and nothing moved.
    if shows == Some(false) {
        return DisplayPlan {
            active: true,
            ..DisplayPlan::SDR
        };
    }
    let asked_paper = positive(output.paper_white_nits).map(|v| v.clamp(80.0, 500.0));
    let asked_peak = positive(output.peak_nits).map(|v| v.min(10_000.0));
    if scrgb_nits {
        let luminance = info.luminance.unwrap_or_default();
        let paper = asked_paper
            .or(positive(luminance.sdr_white_nits))
            .unwrap_or(DEFAULT_PAPER_WHITE_NITS);
        let peak = asked_peak
            .or(positive(luminance.max_nits))
            .unwrap_or(DEFAULT_PEAK_NITS)
            .max(paper);
        return DisplayPlan {
            active: true,
            headroom: peak / paper,
            scale: paper / SCRGB_NITS,
            paper_white_nits: Some(paper),
            peak_nits: Some(peak),
        };
    }
    // Relative platforms: 1.0 is SDR white already.
    let reported = info.headroom.and_then(|h| positive(h.current));
    let asked = asked_paper.zip(asked_peak).map(|(paper, peak)| peak / paper);
    DisplayPlan {
        active: true,
        headroom: asked.or(reported).unwrap_or(UNKNOWN_HEADROOM).max(1.0),
        ..DisplayPlan::SDR
    }
}

/// Headroom of a renderer without a window (captures): from the asked nits.
pub(crate) fn headless_headroom(output: &HdrOutput) -> f32 {
    if output.mode == HdrOutputMode::Off {
        return 1.0;
    }
    let paper = positive(output.paper_white_nits).unwrap_or(DEFAULT_PAPER_WHITE_NITS);
    let peak = positive(output.peak_nits).unwrap_or(DEFAULT_PEAK_NITS);
    (peak / paper).max(1.0)
}

/// The last pass of an HDR frame: the overlay layer over the scene, encoded for the surface.
const PRESENT_WGSL: &str = r#"
// x scale (surface value of SDR white), y headroom, z 1 = encode sRGB, w 1 = there is a layer.
@group(0) @binding(0) var<uniform> present: vec4<f32>;
@group(0) @binding(1) var scene_tex: texture_2d<f32>;
@group(0) @binding(2) var ui_tex: texture_2d<f32>;

@fragment
fn fs_present(in: FullscreenOut) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.pos.xy);
    var c = clamp(textureLoad(scene_tex, px, 0).rgb, vec3<f32>(0.0), vec3<f32>(present.y));
    if (present.w > 0.5) {
        // Premultiplied "over". Under the layer the scene comes down to SDR white as far as the
        // layer covers it, so text over a bright light stays as readable as in SDR.
        let ui = textureLoad(ui_tex, px, 0);
        let under = mix(c, min(c, vec3<f32>(1.0)), ui.a);
        c = ui.rgb + under * (1.0 - ui.a);
    }
    c = c * present.x;
    if (present.z > 0.5) {
        c = s3d_linear_to_srgb(c);
    }
    return vec4<f32>(c, 1.0);
}
"#;

fn present_source() -> String {
    format!("{OUTPUT_WGSL}\n{FULLSCREEN_WGSL}\n{PRESENT_WGSL}")
}

/// A texture of an HDR frame: rendered into, then read by the present pass.
pub(crate) fn frame_texture(
    device: &wgpu::Device,
    (w, h): (u32, u32),
    label: &str,
    format: wgpu::TextureFormat,
) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: w.max(1),
                height: h.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

/// The float scene target and the overlay layer of an HDR frame.
pub(crate) struct HdrTargets {
    pub size: (u32, u32),
    /// Frames render into this view ([`HDR_FORMAT`]).
    pub scene: wgpu::TextureView,
    /// Overlays render into this one ([`UI_FORMAT`]).
    pub ui: wgpu::TextureView,
}

impl HdrTargets {
    pub fn new(device: &wgpu::Device, size: (u32, u32)) -> Self {
        Self {
            size,
            scene: frame_texture(device, size, "space3d hdr frame", HDR_FORMAT),
            ui: frame_texture(device, size, "space3d hdr overlay layer", UI_FORMAT),
        }
    }
}

/// Pipelines and the uniform of the present pass.
pub(crate) struct HdrPresenter {
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    module: wgpu::ShaderModule,
    pipeline: Option<(wgpu::TextureFormat, wgpu::RenderPipeline)>,
    uniform: wgpu::Buffer,
}

/// What one present pass does.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PresentParams {
    pub scale: f32,
    pub headroom: f32,
    pub encoded: bool,
    pub ui: bool,
}

impl HdrPresenter {
    pub fn new(device: &wgpu::Device) -> Self {
        let texture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("space3d hdr present"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                texture(1),
                texture(2),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("space3d hdr present"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("space3d hdr present"),
            source: wgpu::ShaderSource::Wgsl(present_source().into()),
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("space3d hdr present"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            layout,
            pipeline_layout,
            module,
            pipeline: None,
            uniform,
        }
    }

    /// Record the present pass of the frame `scene` and the overlay layer `ui` into `output` (of
    /// `format`).
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        scene: &wgpu::TextureView,
        ui: &wgpu::TextureView,
        output: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        params: PresentParams,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        let flag = |b: bool| if b { 1.0 } else { 0.0 };
        let data = [params.scale, params.headroom, flag(params.encoded), flag(params.ui)];
        queue.write_buffer(&self.uniform, 0, bytemuck::cast_slice(&data));
        if self.pipeline.as_ref().is_none_or(|(f, _)| *f != format) {
            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("space3d hdr present"),
                layout: Some(&self.pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &self.module,
                    entry_point: Some("vs_fullscreen"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &self.module,
                    entry_point: Some("fs_present"),
                    compilation_options: Default::default(),
                    targets: &[Some(format.into())],
                }),
                multiview_mask: None,
                cache: None,
            });
            self.pipeline = Some((format, pipeline));
        }
        let Some((_, pipeline)) = &self.pipeline else { return };
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("space3d hdr present"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(scene),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(ui),
                },
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("space3d hdr present"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: output,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            timestamp_writes: timestamps,
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// The renderer's HDR output state.
#[derive(Default)]
pub(crate) struct HdrState {
    /// [`HdrOutput`] of the last frame.
    output: HdrOutput,
    /// How this frame is presented. Without a window only `headroom` is used (captures).
    pub plan: DisplayPlan,
    /// The surface's extended-range color space, as last queried.
    surface_format: Option<HdrSurfaceFormat>,
    /// The display, as last queried.
    info: wgpu::DisplayHdrInfo,
    /// Frame of that query (`None`: query in the next frame that wants HDR).
    queried: Option<u64>,
    /// The browser refused the canvas in an extended-range color space: stay in SDR.
    rejected: bool,
    targets: Option<HdrTargets>,
    presenter: Option<HdrPresenter>,
}

impl HdrState {
    /// The float target and overlay layer of `size`.
    pub fn targets(&mut self, device: &wgpu::Device, size: (u32, u32)) -> &HdrTargets {
        if self.targets.as_ref().is_none_or(|t| t.size != size) {
            self.targets = None;
        }
        self.targets.get_or_insert_with(|| HdrTargets::new(device, size))
    }

    /// A new surface: ask again what it and its display can do.
    pub fn forget_surface(&mut self) {
        self.surface_format = None;
        self.queried = None;
        self.targets = None;
    }

    /// The canvas refused its HDR configuration.
    pub fn reject(&mut self) {
        self.rejected = true;
    }
}

impl SurfaceState {
    /// Switch the surface between SDR and the extended-range `hdr` color space.
    pub(crate) fn set_hdr(
        &mut self,
        device: &wgpu::Device,
        adapter: &wgpu::Adapter,
        hdr: Option<HdrSurfaceFormat>,
        msaa_samples: u32,
        msaa_depth_binding: bool,
    ) {
        if self.hdr == hdr {
            return;
        }
        let (format, view_format) = match hdr {
            Some(_) => (HDR_FORMAT, HDR_FORMAT),
            None => self.sdr_formats,
        };
        self.hdr = hdr;
        self.config.format = format;
        self.config.color_space = hdr.map_or(wgpu::SurfaceColorSpace::Auto, |h| h.color_space);
        self.config.view_formats = if view_format != format {
            vec![view_format]
        } else {
            vec![]
        };
        self.view_format = view_format;
        // (an HDR frame renders into a linear float target, whatever the surface expects)
        self.manual_srgb = hdr.is_none() && !view_format.is_srgb();
        // Not presented in this configuration yet.
        self.presented = false;
        self.surface.configure(device, &self.config);
        let samples = if msaa_samples > 1
            && adapter
                .get_texture_format_features(view_format)
                .flags
                .sample_count_supported(msaa_samples)
        {
            msaa_samples
        } else {
            1
        };
        self.attachments = Attachments::new(
            device,
            self.config.width,
            self.config.height,
            samples,
            view_format,
            false,
            msaa_depth_binding,
        );
    }
}

impl Renderer {
    /// Before a frame is planned: read [`HdrOutput`], look at the display and switch the window
    /// between SDR and HDR. Costs nothing while the output is off.
    pub(crate) fn update_display(&mut self, output: HdrOutput) {
        let changed = self.hdr.output != output;
        self.hdr.output = output;
        let Some(s) = &mut self.surface else {
            self.hdr.plan = DisplayPlan {
                headroom: headless_headroom(&output),
                ..DisplayPlan::SDR
            };
            return;
        };
        let wanted = output.mode != HdrOutputMode::Off && !self.hdr.rejected;
        if wanted
            && (changed
                || self
                    .hdr
                    .queried
                    .is_none_or(|at| self.frame_index.saturating_sub(at) >= QUERY_INTERVAL))
        {
            self.hdr.queried = Some(self.frame_index);
            self.hdr.surface_format = hdr_surface_format(&s.surface.get_capabilities(&self.adapter));
            self.hdr.info = s.surface.display_hdr_info(&self.adapter);
        }
        let plan = if wanted {
            plan_display(
                &output,
                &self.hdr.info,
                self.hdr.surface_format.is_some(),
                cfg!(windows),
            )
        } else {
            DisplayPlan::SDR
        };
        if plan.active != self.hdr.plan.active {
            tracing::info!(
                active = plan.active,
                headroom = plan.headroom,
                paper_white_nits = ?plan.paper_white_nits,
                peak_nits = ?plan.peak_nits,
                "HDR output"
            );
        }
        self.hdr.plan = plan;
        let format = self.hdr.surface_format.filter(|_| plan.active);
        s.set_hdr(
            &self.device,
            &self.adapter,
            format,
            self.config.msaa_samples,
            self.graphics.msaa_depth_resolve,
        );
        if !plan.active {
            self.hdr.targets = None;
        }
    }

    /// What the window presents, and whether it could present HDR (for settings screens). The
    /// surface and the display are queried here, so call it when showing them, not every frame.
    /// On Apple platforms call it on the main thread.
    pub fn hdr_status(&self) -> HdrStatus {
        let Some(s) = &self.surface else {
            return HdrStatus::default();
        };
        let caps = s.surface.get_capabilities(&self.adapter);
        let info = s.surface.display_hdr_info(&self.adapter);
        let plan = self.hdr.plan;
        HdrStatus {
            supported: !self.hdr.rejected && hdr_surface_format(&caps).is_some(),
            display_hdr: display_shows_hdr(&info),
            active: s.hdr.is_some(),
            headroom: if s.hdr.is_some() { plan.headroom } else { 1.0 },
            paper_white_nits: plan.paper_white_nits,
            peak_nits: plan.peak_nits,
        }
    }

    /// Put the overlay layer `ui` over the float frame `scene` and write the result to `output`.
    pub(crate) fn encode_present(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        (scene, ui): (&wgpu::TextureView, &wgpu::TextureView),
        output: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        params: PresentParams,
    ) {
        let presenter = self
            .hdr
            .presenter
            .get_or_insert_with(|| HdrPresenter::new(&self.device));
        let timestamps = self.timer.render("hdr present", None);
        presenter.encode(
            &self.device,
            &self.queue,
            encoder,
            scene,
            ui,
            output,
            format,
            params,
            timestamps,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wgpu::{DisplayCoarseRange, DisplayHdrInfo, DisplayHeadroom, DisplayLuminance};

    fn windows(hdr: bool, max: f32, white: f32) -> DisplayHdrInfo {
        DisplayHdrInfo {
            luminance: Some(DisplayLuminance {
                max_nits: Some(max),
                sdr_white_nits: Some(white),
                ..Default::default()
            }),
            coarse: Some(DisplayCoarseRange {
                high_dynamic_range: Some(hdr),
                gamut: None,
            }),
            ..Default::default()
        }
    }

    fn output(mode: HdrOutputMode) -> HdrOutput {
        HdrOutput {
            mode,
            ..Default::default()
        }
    }

    #[test]
    fn auto_follows_the_display_and_off_is_sdr() {
        let hdr = windows(true, 1000.0, 200.0);
        let sdr = windows(false, 270.0, 80.0);
        let auto = output(HdrOutputMode::Auto);
        let plan = plan_display(&auto, &hdr, true, true);
        assert!(plan.active);
        assert_eq!((plan.headroom, plan.scale), (5.0, 2.5));
        assert_eq!((plan.paper_white_nits, plan.peak_nits), (Some(200.0), Some(1000.0)));
        assert_eq!(plan_display(&auto, &sdr, true, true), DisplayPlan::SDR);
        assert_eq!(
            plan_display(&auto, &hdr, false, true),
            DisplayPlan::SDR,
            "no color space"
        );
        assert_eq!(
            plan_display(&output(HdrOutputMode::Off), &hdr, true, true),
            DisplayPlan::SDR
        );
        // A platform that says nothing about the display: Auto stays SDR, On does not.
        let unknown = DisplayHdrInfo::default();
        assert_eq!(plan_display(&auto, &unknown, true, false), DisplayPlan::SDR);
        let on = plan_display(&output(HdrOutputMode::On), &unknown, true, false);
        assert_eq!((on.active, on.headroom, on.scale), (true, 4.0, 1.0));
    }

    #[test]
    fn forced_on_an_sdr_display_is_the_sdr_picture() {
        let plan = plan_display(&output(HdrOutputMode::On), &windows(false, 270.0, 80.0), true, true);
        assert_eq!((plan.active, plan.headroom, plan.scale), (true, 1.0, 1.0));
    }

    #[test]
    fn asked_nits_override_the_display_and_are_kept_sane() {
        let info = windows(true, 600.0, 240.0);
        let asked = |paper, peak| HdrOutput {
            mode: HdrOutputMode::On,
            paper_white_nits: Some(paper),
            peak_nits: Some(peak),
        };
        let plan = plan_display(&asked(160.0, 800.0), &info, true, true);
        assert_eq!((plan.headroom, plan.scale), (5.0, 2.0));
        // A peak under SDR white is no headroom, not an inverted range.
        assert_eq!(plan_display(&asked(300.0, 100.0), &info, true, true).headroom, 1.0);
        // Nonsense is ignored.
        let plan = plan_display(&asked(f32::NAN, -1.0), &info, true, true);
        assert_eq!((plan.paper_white_nits, plan.peak_nits), (Some(240.0), Some(600.0)));
        // Nothing reported: BT.2408's white and 1000 nits.
        let bare = DisplayHdrInfo {
            coarse: info.coarse,
            ..Default::default()
        };
        let plan = plan_display(&output(HdrOutputMode::Auto), &bare, true, true);
        assert_eq!((plan.paper_white_nits, plan.peak_nits), (Some(203.0), Some(1000.0)));
    }

    /// macOS: 1.0 is SDR white and the headroom is a multiplier; the potential one says that the
    /// display can, even while the current one is still 1.
    #[test]
    fn relative_headroom_platforms() {
        let mac = |current, potential| DisplayHdrInfo {
            headroom: Some(DisplayHeadroom {
                current: Some(current),
                potential: Some(potential),
                reference: None,
            }),
            ..Default::default()
        };
        let auto = output(HdrOutputMode::Auto);
        let plan = plan_display(&auto, &mac(2.5, 16.0), true, false);
        assert_eq!((plan.active, plan.headroom, plan.scale), (true, 2.5, 1.0));
        assert_eq!(display_shows_hdr(&mac(1.0, 16.0)), Some(true));
        assert_eq!(plan_display(&auto, &mac(1.0, 16.0), true, false).headroom, 1.0);
        assert_eq!(plan_display(&auto, &mac(1.0, 1.0), true, false), DisplayPlan::SDR);
    }

    #[test]
    fn headless_headroom_comes_from_the_asked_nits() {
        assert_eq!(headless_headroom(&HdrOutput::default()), 1.0);
        let hdr = HdrOutput {
            mode: HdrOutputMode::On,
            paper_white_nits: Some(250.0),
            peak_nits: Some(1000.0),
        };
        assert_eq!(headless_headroom(&hdr), 4.0);
    }

    #[test]
    fn the_surface_color_space_is_scrgb_else_extended_srgb() {
        let caps = |spaces| wgpu::SurfaceCapabilities {
            format_capabilities: vec![wgpu::SurfaceFormatCapabilities {
                format: HDR_FORMAT,
                color_spaces: spaces,
            }],
            ..Default::default()
        };
        use wgpu::SurfaceColorSpaces as S;
        let both = hdr_surface_format(&caps(S::EXTENDED_SRGB_LINEAR | S::EXTENDED_SRGB));
        assert_eq!(both.map(|f| f.encoded), Some(false));
        assert_eq!(
            hdr_surface_format(&caps(S::EXTENDED_SRGB)).map(|f| f.encoded),
            Some(true)
        );
        assert_eq!(hdr_surface_format(&caps(S::SRGB)), None);
        assert_eq!(hdr_surface_format(&wgpu::SurfaceCapabilities::default()), None);
    }

    #[test]
    fn present_shader_validates() {
        crate::pipeline::validate_wgsl(&present_source()).unwrap_or_else(|e| panic!("{e}"));
    }
}
