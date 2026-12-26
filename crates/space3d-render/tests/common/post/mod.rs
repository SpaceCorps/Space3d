//! Helpers and shared test bodies of the post-processing tests (graphics spec §5.2 P-POST):
//! `tests/it/post.rs` runs every case on the default backend, `tests/it/gl_post.rs` on wgpu's GL backend
//! (WebGL2 class: ANGLE on macOS). Included with `#[path = "common/post/mod.rs"]` next to `mod common`.
//!
//! Scenes are unlit, camera-facing quads under an orthographic camera 2 world units high, so
//! every radiance is exact: at `H` pixels high one world unit is `H / 2` pixels. Post settings
//! default to `Tonemapper::None` and no dither ([`post`]), so the display value of a pixel is
//! its exposed radiance clamped to 1, and a bloom halo is directly measurable in linear light.
#![allow(dead_code)]

use space3d_core::HdrImageData;
use space3d_core::prelude::*;
use space3d_render::*;

/// Builds a test app with a `w × h` headless renderer, or `None` (the test skips).
pub type MakeApp = fn(u32, u32) -> Option<App>;

/// Post without tonemapping (display = exposed radiance clamped to 1) and without dither, with
/// `bloom`.
pub fn post(bloom: Bloom) -> PostProcess {
    PostProcess {
        tonemapper: Tonemapper::None,
        dither: false,
        bloom,
        ..PostProcess::default()
    }
}

/// An unlit camera-facing quad of `size` world units (linear radiance `color`) centered at
/// `center`, in the z = 0 plane.
pub fn quad(app: &mut App, color: Vec3, center: Vec2, size: Vec2) -> Entity {
    let mesh = app
        .resources
        .expect_mut::<RenderAssets>()
        .add_mesh(MeshData::plane(1.0));
    app.world.spawn((
        Transform::from_xyz(center.x, center.y, 0.0)
            .with_rotation(Quat::from_rotation_x(std::f32::consts::FRAC_PI_2))
            .with_scale(Vec3::new(size.x, 1.0, size.y)),
        Mesh3d(mesh),
        Material::unlit(color.extend(1.0)),
    ))
}

/// Orthographic camera at (`x`, 0, 5) looking down -Z, 2 world units high, with `post` (none:
/// Direct mode).
pub fn camera(app: &mut App, x: f32, clear: Vec4, post: Option<PostProcess>) -> Entity {
    let camera = Camera3d::default()
        .with_clear_color(clear)
        .with_projection(Projection::Orthographic {
            height: 2.0,
            near: 0.1,
            far: 100.0,
        });
    let e = app.world.spawn((Transform::from_xyz(x, 0.0, 5.0), camera));
    if let Some(post) = post {
        app.world.insert_one(e, post).unwrap();
    }
    e
}

/// Render one frame and capture the primary target; no GPU errors.
pub fn render(app: &mut App) -> ImageData {
    let img = render_to_image(app).expect("capture");
    assert_eq!(app.resources.expect::<Renderer>().gpu_error_count(), 0);
    img
}

/// Replace the post settings of `camera`.
pub fn set_post(app: &mut App, camera: Entity, post: PostProcess) {
    app.world.insert_one(camera, post).unwrap();
}

pub fn frame_settings(app: &mut App) -> &mut FrameSettings {
    app.resources.expect_mut::<FrameSettings>()
}

/// Linear RGB of pixel (`x`, `y`) of an sRGB capture.
pub fn lin(img: &ImageData, x: u32, y: u32) -> Vec3 {
    let p = img.get(x, y);
    Vec3::new(
        srgb_to_linear(p[0] as f32 / 255.0),
        srgb_to_linear(p[1] as f32 / 255.0),
        srgb_to_linear(p[2] as f32 / 255.0),
    )
}

/// Mean linear RGB over the pixels `[x, y, w, h]` of an sRGB capture.
pub fn mean(img: &ImageData, [x0, y0, w, h]: [u32; 4]) -> Vec3 {
    let mut sum = Vec3::ZERO;
    for y in y0..y0 + h {
        for x in x0..x0 + w {
            sum += lin(img, x, y);
        }
    }
    sum / (w * h) as f32
}

/// Mean linear RGB of the whole capture.
pub fn mean_all(img: &ImageData) -> Vec3 {
    mean(img, [0, 0, img.width, img.height])
}

/// Largest channel difference between two captures.
pub fn max_diff(a: &ImageData, b: &ImageData) -> u8 {
    assert_eq!((a.width, a.height), (b.width, b.height));
    a.pixels
        .iter()
        .zip(&b.pixels)
        .map(|(x, y)| x.abs_diff(*y))
        .max()
        .unwrap_or(0)
}

/// Post without tonemapping, dither and bloom, with auto exposure `ae` (enabled).
pub fn post_ae(ae: AutoExposure) -> PostProcess {
    post(Bloom::glow()).without_bloom().with_auto_exposure(ae)
}

/// Whether a renderer meters with the compute histogram (else the render-pass chain, whose
/// accuracy against the exact metering is ±0.5 EV instead of ±0.1).
pub fn meters_with_compute(app: &App, settings_no_compute: bool) -> bool {
    let caps = app.resources.expect::<Renderer>().graphics_caps();
    !settings_no_compute && caps.compute_histogram && caps.exposure_format == Some(wgpu::TextureFormat::R32Float)
}

/// The exposure (stops) auto exposure should settle at for an HDR scene capture (the post
/// group's rect is the whole capture), computed exactly: every pixel whose luminance is above
/// 2⁻¹⁶ (black is not metered) weighs 1 (`Average`) or 4 at the center falling linearly to 1 at
/// the corners (`CenterWeighted`); with `trim`, the weight outside the [low, high] percentile
/// window of the sorted log2 luminances is cut; the weighted mean log2 luminance is exposed to
/// middle grey and the result clamped. An independent reimplementation of the metering rule
/// (no histogram bins).
pub fn reference_ev(scene: &HdrImageData, ae: &AutoExposure, trim: bool) -> f32 {
    let (w, h) = (scene.width, scene.height);
    let mut samples: Vec<(f64, f64)> = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let p = scene.pixels[(y * w + x) as usize];
            let lum = 0.2126 * p[0].max(0.0) + 0.7152 * p[1].max(0.0) + 0.0722 * p[2].max(0.0);
            if lum.is_nan() || lum <= (-16.0f32).exp2() {
                continue;
            }
            let weight = match ae.metering {
                Metering::Average => 1.0,
                _ => {
                    let d = Vec2::new(
                        ((x as f32 + 0.5) / w as f32 - 0.5) * 2.0,
                        ((y as f32 + 0.5) / h as f32 - 0.5) * 2.0,
                    );
                    let r = (d.length() * std::f32::consts::FRAC_1_SQRT_2).clamp(0.0, 1.0);
                    4.0 + (1.0 - 4.0) * r
                }
            };
            samples.push((lum.log2().clamp(-16.0, 16.0) as f64, weight as f64));
        }
    }
    samples.sort_by(|a, b| a.0.total_cmp(&b.0));
    let total: f64 = samples.iter().map(|s| s.1).sum();
    let (lo, hi) = if trim {
        (total * ae.low_percentile as f64, total * ae.high_percentile as f64)
    } else {
        (0.0, total)
    };
    let (mut sw, mut swl, mut incl) = (0.0, 0.0, 0.0);
    for (l, weight) in samples {
        let excl = incl;
        incl += weight;
        let portion = (incl.min(hi) - excl.max(lo)).max(0.0);
        sw += portion;
        swl += portion * l;
    }
    let mean = if sw > 0.0 { swl / sw } else { 0.18f64.log2() };
    ((0.18f64.log2() - mean) as f32).clamp(ae.min_ev, ae.max_ev)
}

/// The primary post group's scene color `S` of the last frame.
pub fn scene_hdr(app: &mut App) -> HdrImageData {
    app.resources
        .expect_mut::<Renderer>()
        .capture_scene_hdr_blocking()
        .expect("scene capture")
}

/// Log2 of a region's displayed linear value over its radiance: the exposure applied (with
/// `Tonemapper::None`, below clipping).
pub fn displayed_ev(img: &ImageData, rect: [u32; 4], radiance: f32) -> f32 {
    (mean(img, rect).x / radiance).log2()
}

/// Fills `rect` (target pixels) with the linear color `value`, at `stage`: HdrScene overlays
/// write in `OverlayScene::output`'s encoding, AfterTonemap ones the 249c874 way (manual sRGB
/// iff the target format is not sRGB).
pub struct FillOverlay {
    pub stage: OverlayStage,
    pub rect: [u32; 4],
    pub value: [f32; 4],
    scene: Option<(OutputEncoding, f32, Tonemapper)>,
    pipelines: Vec<(String, wgpu::RenderPipeline)>,
    current: Option<usize>,
}

impl FillOverlay {
    pub fn new(stage: OverlayStage, rect: [u32; 4], value: [f32; 4]) -> Self {
        Self {
            stage,
            rect,
            value,
            scene: None,
            pipelines: Vec::new(),
            current: None,
        }
    }
}

impl RenderOverlay for FillOverlay {
    fn prepare(
        &mut self,
        device: &wgpu::Device,
        _: &wgpu::Queue,
        _: &mut wgpu::CommandEncoder,
        target: &OverlayTarget,
    ) {
        let (encoding, exposure, op) = match self.scene.take() {
            Some((output, exposure, tonemapper)) => (output.id(), exposure, tonemapper.id()),
            None => (u32::from(!target.format.has_srgb_suffix()), 1.0, 0),
        };
        let [r, g, b, a] = self.value;
        let src = format!(
            "{OUTPUT_WGSL}\n{FULLSCREEN_WGSL}\n@fragment fn fs() -> @location(0) vec4<f32> {{
                 return s3d_output(vec4<f32>({r:?}, {g:?}, {b:?}, {a:?}), {encoding}u, {exposure:?}, {op}u);
             }}"
        );
        let key = format!("{:?}{src}", target.format);
        self.current = Some(match self.pipelines.iter().position(|(k, _)| *k == key) {
            Some(i) => i,
            None => {
                let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("fill overlay"),
                    source: wgpu::ShaderSource::Wgsl(src.into()),
                });
                let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("fill overlay"),
                    layout: None,
                    vertex: wgpu::VertexState {
                        module: &module,
                        entry_point: Some("vs_fullscreen"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    primitive: Default::default(),
                    depth_stencil: None,
                    multisample: Default::default(),
                    fragment: Some(wgpu::FragmentState {
                        module: &module,
                        entry_point: Some("fs"),
                        compilation_options: Default::default(),
                        targets: &[Some(target.format.into())],
                    }),
                    multiview_mask: None,
                    cache: None,
                });
                self.pipelines.push((key, pipeline));
                self.pipelines.len() - 1
            }
        });
    }

    fn render(&self, pass: &mut wgpu::RenderPass<'static>, _: &OverlayTarget) {
        let Some(i) = self.current else { return };
        let [x, y, w, h] = self.rect;
        pass.set_scissor_rect(x, y, w, h);
        pass.set_pipeline(&self.pipelines[i].1);
        pass.draw(0..3, 0..1);
    }

    fn stage(&self) -> OverlayStage {
        self.stage
    }

    fn prepare_scene(&mut self, scene: &OverlayScene<'_>) {
        self.scene = Some((scene.output, scene.exposure, scene.tonemapper));
    }
}

pub mod bloom;
pub mod distortion;
pub mod exposure;
pub mod grading;
pub mod hardening;
pub mod lens;

const W: u32 = 128;
const H: u32 = 64;
const BLACK: Vec4 = Vec4::new(0.0, 0.0, 0.0, 1.0);

fn stats(app: &App) -> RenderStats {
    app.resources.expect::<RenderStats>().clone()
}

fn set_path(app: &mut App, path: DrawPath) {
    app.resources.expect_mut::<RenderSettings>().draw_path = Some(path);
}
