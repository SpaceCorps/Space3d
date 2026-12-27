//! HDR display policy, per-frame calibration and the GPU presentation pass.

use space3d_render_pipeline::pipeline::OFFSCREEN_FORMAT;
use space3d_render_resources::{node::FULLSCREEN_WGSL, output::OUTPUT_WGSL};

/// Frames between two queries of the display and of the surface's color spaces.
const QUERY_INTERVAL: u64 = 60;

/// Format of the float target frames render into while the window is in HDR (and of the surface).
pub const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Format of the overlay layer: the sRGB format the offscreen target has, so overlays build the
/// same pipelines and blend as they do in an SDR window.
pub const UI_FORMAT: wgpu::TextureFormat = OFFSCREEN_FORMAT;

/// SDR white in nits where nothing says otherwise (ITU-R BT.2408's reference white).
pub const DEFAULT_PAPER_WHITE_NITS: f32 = 203.0;
/// Peak luminance in nits where the display reports none.
pub const DEFAULT_PEAK_NITS: f32 = 1000.0;
/// The range [`HdrOutput::paper_white_nits`] is held to (nits): a request outside it is moved
/// to its edge.
pub const PAPER_WHITE_RANGE_NITS: (f32, f32) = (80.0, 500.0);
/// The most [`HdrOutput::peak_nits`] can ask for.
pub const MAX_PEAK_NITS: f32 = 10_000.0;
/// The range a display's **reported** peak is trusted in when the peak is left to the display
/// ([`HdrOutput::peak_nits`] `None`). Displays that call themselves HDR report 400 (DisplayHDR
/// 400) and up; a 270 is an SDR panel's number and a 10 000 a reference monitor's, neither one
/// to tonemap to. An asked peak is not held to it.
pub const AUTO_PEAK_RANGE_NITS: (f32, f32) = (400.0, 2000.0);
/// Headroom (peak / SDR white) where the platform reports neither nits nor a headroom (browsers).
const UNKNOWN_HEADROOM: f32 = 4.0;
/// Luminance of 1.0 in Windows' scRGB.
pub const SCRGB_NITS: f32 = 80.0;
/// Whether the platform's HDR surface deals in nits (Windows: 1.0 is 80 nits and SDR white is a
/// number of them), so that [`HdrOutput::paper_white_nits`] and [`HdrOutput::peak_nits`] move
/// what the window shows. Elsewhere 1.0 is SDR white and only the ratio of the two counts.
pub const HDR_IN_NITS: bool = cfg!(windows);
/// Most patches of [`HdrCalibration`] a frame shows; more are dropped.
pub const MAX_CALIBRATION_PATCHES: usize = 16;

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
/// use space3d_render_presentation::display::{HdrOutput, HdrOutputMode};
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

/// What the window presents (`Renderer::hdr_status`), for settings screens.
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
    /// The platform deals in nits ([`HDR_IN_NITS`]): [`HdrOutput::paper_white_nits`] and
    /// [`HdrOutput::peak_nits`] change what the window shows. Where it does not (macOS, browsers)
    /// a settings screen has no brightness to offer: the system's headroom is used.
    pub in_nits: bool,
    /// The peak the display reports, as it reports it, and whether or not HDR is on.
    pub display_max_nits: Option<f32>,
    /// The system's SDR white the display reports (Windows' "SDR content brightness"), in nits.
    pub display_sdr_white_nits: Option<f32>,
    /// The peak the window uses while [`HdrOutput::peak_nits`] is `None`: the display's report
    /// held to [`AUTO_PEAK_RANGE_NITS`], else [`DEFAULT_PEAK_NITS`].
    pub auto_peak_nits: f32,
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
            in_nits: HDR_IN_NITS,
            display_max_nits: None,
            display_sdr_white_nits: None,
            auto_peak_nits: DEFAULT_PEAK_NITS,
        }
    }
}

/// A patch of flat light on the window ([`HdrCalibration`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HdrPatch {
    /// The patch's pixels `[left, top, right, bottom]` in the window's pixels (the size of the
    /// overlay targets), y down; right and bottom are outside it.
    pub rect: [f32; 4],
    /// Its luminance in nits, as the display would show it with the output's paper white; it
    /// stops at the peak, as the picture does, so a ladder shows where a display tops out.
    pub nits: f32,
}

/// Resource: patches of flat light for a brightness settings screen, drawn over everything else
/// (the interface included) through the same path as the picture: what shows on the screen is
/// what the picture and the interface would be shown with. Set it every frame the screen is
/// open: the renderer takes the patches of a frame and clears them. Only a window in HDR
/// ([`HdrStatus::active`]) draws them; with [`HdrOutputMode::Off`] they are dropped at once, so
/// the SDR window is exactly what it was.
///
/// ```
/// use space3d_render_presentation::display::{HdrCalibration, HdrPatch};
/// let ladder = HdrCalibration {
///     patches: vec![HdrPatch { rect: [10.0, 10.0, 50.0, 30.0], nits: 203.0 }],
/// };
/// assert_eq!(ladder.patches.len(), 1);
/// ```
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HdrCalibration {
    /// At most [`MAX_CALIBRATION_PATCHES`]; later ones win where they overlap.
    pub patches: Vec<HdrPatch>,
}

/// The patches of a frame as the present pass reads them: a rect and the value of each (1.0 =
/// SDR white, already held to the headroom).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PatchList {
    pub count: usize,
    pub rects: [[f32; 4]; MAX_CALIBRATION_PATCHES],
    pub levels: [f32; MAX_CALIBRATION_PATCHES],
}

impl PatchList {
    /// `paper` nits are SDR white; nothing is brighter than `headroom` times that. A patch with
    /// no area, a rect that is not a number or a luminance that is not one is dropped.
    fn new(patches: &[HdrPatch], paper: f32, headroom: f32) -> Self {
        let mut list = Self::default();
        for p in patches {
            let [l, t, r, b] = p.rect;
            let ok = p.rect.iter().all(|v| v.is_finite()) && r > l && b > t && p.nits.is_finite() && p.nits >= 0.0;
            if !ok || list.count == MAX_CALIBRATION_PATCHES {
                continue;
            }
            list.rects[list.count] = p.rect;
            list.levels[list.count] = (p.nits / paper).min(headroom.max(1.0));
            list.count += 1;
        }
        list
    }
}

/// The surface configuration of an HDR window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HdrSurfaceFormat {
    pub color_space: wgpu::SurfaceColorSpace,
    /// The surface expects sRGB-encoded values (continued above 1), not linear ones.
    pub encoded: bool,
}

/// The extended-range color space to use with a surface, `None` if it has none: linear scRGB
/// (DirectX 12, Vulkan, Metal), else extended sRGB (browsers).
fn hdr_surface_format(caps: &wgpu::SurfaceCapabilities) -> Option<HdrSurfaceFormat> {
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
fn display_shows_hdr(info: &wgpu::DisplayHdrInfo) -> Option<bool> {
    if let Some(h) = info.headroom.and_then(|h| h.potential.or(h.current))
        && h.is_finite()
    {
        return Some(h > 1.0);
    }
    info.coarse.and_then(|c| c.high_dynamic_range)
}

/// How this frame is presented.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DisplayPlan {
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

/// [`HdrOutput::paper_white_nits`] where it says something, held to [`PAPER_WHITE_RANGE_NITS`].
fn asked_paper(output: &HdrOutput) -> Option<f32> {
    positive(output.paper_white_nits).map(|v| v.clamp(PAPER_WHITE_RANGE_NITS.0, PAPER_WHITE_RANGE_NITS.1))
}

/// [`HdrOutput::peak_nits`] where it says something, at most [`MAX_PEAK_NITS`].
fn asked_peak(output: &HdrOutput) -> Option<f32> {
    positive(output.peak_nits).map(|v| v.min(MAX_PEAK_NITS))
}

/// The peak of a display left to itself: what it reports, held to [`AUTO_PEAK_RANGE_NITS`],
/// else [`DEFAULT_PEAK_NITS`].
fn auto_peak(info: &wgpu::DisplayHdrInfo) -> f32 {
    positive(info.luminance.and_then(|l| l.max_nits))
        .map(|v| v.clamp(AUTO_PEAK_RANGE_NITS.0, AUTO_PEAK_RANGE_NITS.1))
        .unwrap_or(DEFAULT_PEAK_NITS)
}

/// Plan the presentation of a window: `supported`, its surface has an extended-range color
/// space; `info`, its display; `scrgb_nits`, 1.0 of a linear surface is 80 nits (Windows) and
/// not SDR white (everywhere else).
fn plan_display(output: &HdrOutput, info: &wgpu::DisplayHdrInfo, supported: bool, scrgb_nits: bool) -> DisplayPlan {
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
    let (asked_paper, asked_peak) = (asked_paper(output), asked_peak(output));
    if scrgb_nits {
        let luminance = info.luminance.unwrap_or_default();
        let paper = asked_paper
            .or(positive(luminance.sdr_white_nits))
            .unwrap_or(DEFAULT_PAPER_WHITE_NITS);
        let peak = asked_peak.unwrap_or_else(|| auto_peak(info)).max(paper);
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

/// The plan of a renderer without a window (captures): the asked nits, else the defaults; never
/// `active`, and 1.0 is SDR white in what it presents (`scale`).
fn headless_plan(output: &HdrOutput) -> DisplayPlan {
    if output.mode == HdrOutputMode::Off {
        return DisplayPlan::SDR;
    }
    let paper = asked_paper(output).unwrap_or(DEFAULT_PAPER_WHITE_NITS);
    let peak = asked_peak(output).unwrap_or(DEFAULT_PEAK_NITS).max(paper);
    DisplayPlan {
        headroom: peak / paper,
        paper_white_nits: Some(paper),
        peak_nits: Some(peak),
        ..DisplayPlan::SDR
    }
}

/// The last pass of an HDR frame: the overlay layer over the scene, encoded for the surface.
const PRESENT_WGSL: &str = r#"
struct Present {
    // x scale (surface value of SDR white), y headroom, z 1 = encode sRGB, w 1 = there is a layer.
    params: vec4<f32>,
    // x number of calibration patches.
    count: vec4<f32>,
    // Patch i: its rect (left, top, right, bottom) in pixels, and its value (1 = SDR white) in
    // component i & 3 of levels[i >> 2].
    rects: array<vec4<f32>, 16>,
    levels: array<vec4<f32>, 4>,
}
@group(0) @binding(0) var<uniform> present: Present;
@group(0) @binding(1) var scene_tex: texture_2d<f32>;
@group(0) @binding(2) var ui_tex: texture_2d<f32>;

@fragment
fn fs_present(in: FullscreenOut) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.pos.xy);
    let headroom = present.params.y;
    var c = clamp(textureLoad(scene_tex, px, 0).rgb, vec3<f32>(0.0), vec3<f32>(headroom));
    if (present.params.w > 0.5) {
        // Premultiplied "over". Under the layer the scene comes down to SDR white as far as the
        // layer covers it, so text over a bright light stays as readable as in SDR.
        let ui = textureLoad(ui_tex, px, 0);
        let under = mix(c, min(c, vec3<f32>(1.0)), ui.a);
        c = ui.rgb + under * (1.0 - ui.a);
    }
    // Calibration patches: flat light over everything, held to the headroom like the picture.
    for (var i = 0u; i < u32(present.count.x); i = i + 1u) {
        let r = present.rects[i];
        if (in.pos.x >= r.x && in.pos.x < r.z && in.pos.y >= r.y && in.pos.y < r.w) {
            c = vec3<f32>(min(present.levels[i >> 2u][i & 3u], headroom));
        }
    }
    c = c * present.params.x;
    if (present.params.z > 0.5) {
        c = s3d_linear_to_srgb(c);
    }
    return vec4<f32>(c, 1.0);
}
"#;

fn present_source() -> String {
    format!("{OUTPUT_WGSL}\n{FULLSCREEN_WGSL}\n{PRESENT_WGSL}")
}

/// A texture of an HDR frame: rendered into, then read by the present pass.
pub fn frame_texture(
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
            texture_binding_view_dimension: None,
        })
        .create_view(&Default::default())
}

/// The float scene target and the overlay layer of an HDR frame.
pub struct HdrTargets {
    pub size: (u32, u32),
    /// Frames render into this view ([`HDR_FORMAT`]).
    pub scene: wgpu::TextureView,
    /// Overlays render into this one ([`UI_FORMAT`]).
    pub ui: wgpu::TextureView,
}

impl HdrTargets {
    fn new(device: &wgpu::Device, size: (u32, u32)) -> Self {
        Self {
            size,
            scene: frame_texture(device, size, "space3d hdr frame", HDR_FORMAT),
            ui: frame_texture(device, size, "space3d hdr overlay layer", UI_FORMAT),
        }
    }
}

/// The present pass's uniform: two vec4, the patches' rects (a vec4 each) and their values (four
/// to a vec4).
const PRESENT_UNIFORM_BYTES: u64 = (8 + 4 * MAX_CALIBRATION_PATCHES + MAX_CALIBRATION_PATCHES) as u64 * 4;

/// Pipelines and the uniform of the present pass.
pub struct HdrPresenter {
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    module: wgpu::ShaderModule,
    pipeline: Option<(wgpu::TextureFormat, wgpu::RenderPipeline)>,
    uniform: wgpu::Buffer,
}

/// What one present pass does.
#[derive(Clone, Copy, Debug)]
pub struct PresentParams {
    pub scale: f32,
    pub headroom: f32,
    pub encoded: bool,
    pub ui: bool,
    pub patches: PatchList,
}

impl HdrPresenter {
    fn new(device: &wgpu::Device) -> Self {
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
            size: PRESENT_UNIFORM_BYTES,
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
        let p = &params.patches;
        let mut data = [0.0f32; PRESENT_UNIFORM_BYTES as usize / 4];
        data[..4].copy_from_slice(&[params.scale, params.headroom, flag(params.encoded), flag(params.ui)]);
        data[4] = p.count as f32;
        for (i, rect) in p.rects.iter().enumerate() {
            data[8 + 4 * i..12 + 4 * i].copy_from_slice(rect);
        }
        data[8 + 4 * MAX_CALIBRATION_PATCHES..8 + 4 * MAX_CALIBRATION_PATCHES + MAX_CALIBRATION_PATCHES]
            .copy_from_slice(&p.levels);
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
pub struct HdrState {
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
    /// The calibration patches of the frame being rendered (and of a capture that replays it).
    patches: Vec<HdrPatch>,
}

impl HdrState {
    /// Take the frame's patches from the resource (it is cleared: the screen that shows them
    /// sets them again every frame). `keep` is false while HDR output is off: they are dropped.
    fn take_patches(&mut self, res: Option<&mut HdrCalibration>, keep: bool) {
        self.patches.clear();
        if let Some(res) = res {
            let patches = std::mem::take(&mut res.patches);
            if keep {
                self.patches = patches;
            }
        }
    }

    /// The frame's patches for the present pass, as light: `paper` nits are SDR white.
    pub fn patch_list(&self) -> PatchList {
        let plan = &self.plan;
        PatchList::new(
            &self.patches,
            plan.paper_white_nits.unwrap_or(DEFAULT_PAPER_WHITE_NITS),
            plan.headroom,
        )
    }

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

    /// Refresh the display plan and select a surface format. With no window the
    /// requested luminance still determines the headroom for HDR captures.
    pub fn update(
        &mut self,
        output: HdrOutput,
        calibration: Option<&mut HdrCalibration>,
        frame_index: u64,
        window: Option<(&wgpu::Surface<'_>, &wgpu::Adapter)>,
    ) -> Option<HdrSurfaceFormat> {
        let changed = self.output != output;
        self.output = output;
        self.take_patches(calibration, output.mode != HdrOutputMode::Off);
        let Some((surface, adapter)) = window else {
            self.plan = headless_plan(&output);
            return None;
        };
        let wanted = output.mode != HdrOutputMode::Off && !self.rejected;
        if wanted
            && (changed
                || self
                    .queried
                    .is_none_or(|at| frame_index.saturating_sub(at) >= QUERY_INTERVAL))
        {
            self.queried = Some(frame_index);
            self.surface_format = hdr_surface_format(&surface.get_capabilities(adapter));
            self.info = surface.display_hdr_info(adapter);
        }
        let plan = if wanted {
            plan_display(&output, &self.info, self.surface_format.is_some(), HDR_IN_NITS)
        } else {
            DisplayPlan::SDR
        };
        if plan.active != self.plan.active {
            tracing::info!(
                active = plan.active,
                headroom = plan.headroom,
                paper_white_nits = ?plan.paper_white_nits,
                peak_nits = ?plan.peak_nits,
                "HDR output"
            );
        }
        self.plan = plan;
        self.surface_format.filter(|_| plan.active)
    }

    /// The window can discard its intermediate layers once the surface switches back to SDR.
    pub fn release_targets(&mut self) {
        self.targets = None;
    }

    /// Query the display on demand for the settings screen.
    pub fn status(&self, surface: &wgpu::Surface<'_>, adapter: &wgpu::Adapter, active: bool) -> HdrStatus {
        let caps = surface.get_capabilities(adapter);
        let info = surface.display_hdr_info(adapter);
        let plan = self.plan;
        let luminance = info.luminance.unwrap_or_default();
        HdrStatus {
            supported: !self.rejected && hdr_surface_format(&caps).is_some(),
            display_hdr: display_shows_hdr(&info),
            active,
            headroom: if active { plan.headroom } else { 1.0 },
            paper_white_nits: plan.paper_white_nits,
            peak_nits: plan.peak_nits,
            in_nits: HDR_IN_NITS,
            display_max_nits: positive(luminance.max_nits),
            display_sdr_white_nits: positive(luminance.sdr_white_nits),
            auto_peak_nits: auto_peak(&info),
        }
    }

    pub fn presenter(&mut self, device: &wgpu::Device) -> &mut HdrPresenter {
        self.presenter.get_or_insert_with(|| HdrPresenter::new(device))
    }
}

#[cfg(test)]
mod tests;
