//! How the renderer's components are written in scenes, and their registration.

use crate::names;
use choices::{ANTI_ALIASING, HDR_MODES, SHADOW_FILTERS, TONEMAPPERS};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use space3d_render::{
    Aabb, AutoExposure, BlendMode, Bloom, BloomComposite, Camera3d, CameraFrame, ChromaticAberration, ColorGrading,
    DirectionalLight, DirectionalShadow, Distortion, DistortionResolution, EnvironmentLight, FilmGrain, Material,
    Metering, PointLight, PostProcess, Projection, RenderTarget, ShadowFit, ShadowMode, Skybox, Vignette, Visibility,
};
use space3d_scene::ComponentRegistry;

/// The names scenes give the values of some renderer enums: `(value, name)` pairs.
pub mod choices {
    use space3d_render::{AntiAliasing, FxaaQuality, HdrMode, ShadowFilter, Tonemapper};

    /// `HdrMode` names.
    pub const HDR_MODES: [(HdrMode, &str); 3] = [
        (HdrMode::Auto, "Auto"),
        (HdrMode::Ldr, "Ldr"),
        (HdrMode::Compact, "Compact"),
    ];

    /// `Tonemapper` names.
    pub const TONEMAPPERS: [(Tonemapper, &str); 7] = [
        (Tonemapper::AgX, "AgX"),
        (Tonemapper::AgXPunchy, "AgXPunchy"),
        (Tonemapper::AcesFitted, "AcesFitted"),
        (Tonemapper::KhronosPbrNeutral, "KhronosPbrNeutral"),
        (Tonemapper::KhronosPbrNeutralNoToe, "KhronosPbrNeutralNoToe"),
        (Tonemapper::Reinhard, "Reinhard"),
        (Tonemapper::None, "None"),
    ];

    /// `AntiAliasing` names.
    pub const ANTI_ALIASING: [(AntiAliasing, &str); 5] = [
        (AntiAliasing::None, "None"),
        (AntiAliasing::Fxaa(FxaaQuality::Low), "FxaaLow"),
        (AntiAliasing::Fxaa(FxaaQuality::Medium), "FxaaMedium"),
        (AntiAliasing::Fxaa(FxaaQuality::High), "FxaaHigh"),
        (AntiAliasing::Fxaa(FxaaQuality::Ultra), "FxaaUltra"),
    ];

    /// `ShadowFilter` names.
    pub const SHADOW_FILTERS: [(ShadowFilter, &str); 4] = [
        (ShadowFilter::Pcf9, "Pcf9"),
        (ShadowFilter::Hard, "Hard"),
        (ShadowFilter::Pcf4, "Pcf4"),
        (ShadowFilter::Pcf16, "Pcf16"),
    ];
}

#[derive(Default, Serialize, Deserialize)]
#[serde(remote = "space3d_render::CharacterShading")]
enum CharacterRepr {
    #[default]
    Standard,
    Skin,
    Hair,
    Eye,
}

#[derive(Serialize, Deserialize)]
struct MaterialRepr {
    base_color: [f32; 4],
    metallic: f32,
    roughness: f32,
    // Keep existing scenes byte-stable when the new material controls are unused.
    #[serde(default = "half", skip_serializing_if = "is_half")]
    reflectance: f32,
    #[serde(default, with = "CharacterRepr", skip_serializing_if = "is_standard")]
    character_shading: space3d_render::CharacterShading,
    emissive: [f32; 3],
    #[serde(default)]
    unlit: bool,
    #[serde(default)]
    double_sided: bool,
    #[serde(default)]
    alpha_blend: bool,
    // Graphics upgrade (scalars only: texture and shader handles are session-local).
    #[serde(default)]
    blend: BlendRepr,
    #[serde(default = "half")]
    alpha_cutoff: f32,
    #[serde(default = "one")]
    normal_scale: f32,
    #[serde(default = "one")]
    occlusion_strength: f32,
    #[serde(default)]
    shadows: ShadowModeRepr,
    #[serde(default)]
    render_order: i16,
}

/// `"Visible"` or `"Hidden"`. Older scenes have `true` or `false`, which are still read.
struct VisibilityRepr(Visibility);

impl Serialize for VisibilityRepr {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(match self.0 {
            Visibility::Visible => "Visible",
            Visibility::Hidden => "Hidden",
        })
    }
}

impl<'de> Deserialize<'de> for VisibilityRepr {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged, expecting = "expected \"Visible\" or \"Hidden\"")]
        enum Written {
            Named(Named),
            Older(bool),
        }
        #[derive(Deserialize)]
        enum Named {
            Visible,
            Hidden,
        }
        Ok(Self(match Written::deserialize(deserializer)? {
            Written::Named(Named::Visible) | Written::Older(true) => Visibility::Visible,
            Written::Named(Named::Hidden) | Written::Older(false) => Visibility::Hidden,
        }))
    }
}

/// An angle in degrees as a person would write it (`60`, not `60.000004`) when that is the same.
fn degrees(radians: f32) -> f32 {
    let exact = radians.to_degrees();
    let short = (exact * 1e4).round() / 1e4;
    if short.to_radians() == radians { short } else { exact }
}

fn half() -> f32 {
    0.5
}

fn is_half(value: &f32) -> bool {
    *value == half()
}

fn is_standard(mode: &space3d_render::CharacterShading) -> bool {
    *mode == space3d_render::CharacterShading::Standard
}

fn one() -> f32 {
    1.0
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
enum BlendRepr {
    #[default]
    Opaque,
    AlphaMask,
    AlphaBlend,
    Premultiplied,
    Additive,
}

impl BlendRepr {
    fn of(b: BlendMode) -> Self {
        match b {
            BlendMode::AlphaMask => Self::AlphaMask,
            BlendMode::AlphaBlend => Self::AlphaBlend,
            BlendMode::Premultiplied => Self::Premultiplied,
            BlendMode::Additive => Self::Additive,
            _ => Self::Opaque,
        }
    }
    fn mode(self) -> BlendMode {
        match self {
            Self::Opaque => BlendMode::Opaque,
            Self::AlphaMask => BlendMode::AlphaMask,
            Self::AlphaBlend => BlendMode::AlphaBlend,
            Self::Premultiplied => BlendMode::Premultiplied,
            Self::Additive => BlendMode::Additive,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
enum ShadowModeRepr {
    #[default]
    Auto,
    CastAndReceive,
    CastOnly,
    ReceiveOnly,
    Off,
}

impl ShadowModeRepr {
    fn of(m: ShadowMode) -> Self {
        match m {
            ShadowMode::CastAndReceive => Self::CastAndReceive,
            ShadowMode::CastOnly => Self::CastOnly,
            ShadowMode::ReceiveOnly => Self::ReceiveOnly,
            ShadowMode::None => Self::Off,
            _ => Self::Auto,
        }
    }
    fn mode(self) -> ShadowMode {
        match self {
            Self::Auto => ShadowMode::Auto,
            Self::CastAndReceive => ShadowMode::CastAndReceive,
            Self::CastOnly => ShadowMode::CastOnly,
            Self::ReceiveOnly => ShadowMode::ReceiveOnly,
            Self::Off => ShadowMode::None,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct DirectionalLightRepr {
    color: [f32; 3],
    intensity: f32,
}

#[derive(Serialize, Deserialize)]
struct PointLightRepr {
    color: [f32; 3],
    intensity: f32,
    range: f32,
}

#[derive(Serialize, Deserialize)]
enum ProjectionRepr {
    Perspective { fov_y_degrees: f32, near: f32, far: f32 },
    Orthographic { height: f32, near: f32, far: f32 },
}

#[derive(Serialize, Deserialize)]
struct CameraRepr {
    projection: ProjectionRepr,
    clear_color: Option<[f32; 4]>,
    #[serde(default)]
    order: i32,
    #[serde(default)]
    viewport: Option<[f32; 4]>,
    active: bool,
}

/// A string name for each variant of a `#[non_exhaustive]` render enum: `(value, name)` pairs
/// searched both ways; unknown variants (added later) save as the first entry.
fn name_of<T: PartialEq + Copy>(table: &[(T, &'static str)], v: T) -> String {
    table.iter().find(|(t, _)| *t == v).unwrap_or(&table[0]).1.to_owned()
}

fn value_of<T: Copy>(table: &[(T, &'static str)], name: &str) -> T {
    table.iter().find(|(_, n)| *n == name).unwrap_or(&table[0]).0
}

const METERING: [(Metering, &str); 2] = [
    (Metering::CenterWeighted, "CenterWeighted"),
    (Metering::Average, "Average"),
];

const BLOOM_COMPOSITE: [(BloomComposite, &str); 2] = [
    (BloomComposite::Additive, "Additive"),
    (BloomComposite::EnergyConserving, "EnergyConserving"),
];

const DISTORTION_RESOLUTION: [(DistortionResolution, &str); 2] = [
    (DistortionResolution::Half, "Half"),
    (DistortionResolution::Full, "Full"),
];

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct CameraFrameRepr {
    hdr: String,
    render_scale: Option<f32>,
}

impl Default for CameraFrameRepr {
    fn default() -> Self {
        Self::of(&CameraFrame::default())
    }
}

impl CameraFrameRepr {
    fn of(c: &CameraFrame) -> Self {
        Self {
            hdr: name_of(&HDR_MODES, c.hdr),
            render_scale: c.render_scale,
        }
    }
    fn frame(&self) -> CameraFrame {
        CameraFrame {
            hdr: value_of(&HDR_MODES, &self.hdr),
            render_scale: self.render_scale,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct AutoExposureRepr {
    enabled: bool,
    min_ev: f32,
    max_ev: f32,
    adapt_to_bright: f32,
    adapt_to_dark: f32,
    low_percentile: f32,
    high_percentile: f32,
    metering: String,
}

impl Default for AutoExposureRepr {
    fn default() -> Self {
        Self::of(&AutoExposure::default())
    }
}

impl AutoExposureRepr {
    fn of(a: &AutoExposure) -> Self {
        Self {
            enabled: a.enabled,
            min_ev: a.min_ev,
            max_ev: a.max_ev,
            adapt_to_bright: a.adapt_to_bright,
            adapt_to_dark: a.adapt_to_dark,
            low_percentile: a.low_percentile,
            high_percentile: a.high_percentile,
            metering: name_of(&METERING, a.metering),
        }
    }
    fn value(&self) -> AutoExposure {
        AutoExposure {
            enabled: self.enabled,
            min_ev: self.min_ev,
            max_ev: self.max_ev,
            adapt_to_bright: self.adapt_to_bright,
            adapt_to_dark: self.adapt_to_dark,
            low_percentile: self.low_percentile,
            high_percentile: self.high_percentile,
            metering: value_of(&METERING, &self.metering),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct BloomRepr {
    enabled: bool,
    intensity: f32,
    threshold: f32,
    soft_knee: f32,
    scatter: f32,
    composite: String,
    mip_count: u32,
    max_mip_height: u32,
    min_rect_height: u32,
    fast: bool,
}

impl Default for BloomRepr {
    fn default() -> Self {
        Self::of(&Bloom::default())
    }
}

impl BloomRepr {
    fn of(b: &Bloom) -> Self {
        Self {
            enabled: b.enabled,
            intensity: b.intensity,
            threshold: b.threshold,
            soft_knee: b.soft_knee,
            scatter: b.scatter,
            composite: name_of(&BLOOM_COMPOSITE, b.composite),
            mip_count: b.mip_count,
            max_mip_height: b.max_mip_height,
            min_rect_height: b.min_rect_height,
            fast: b.fast,
        }
    }
    fn value(&self) -> Bloom {
        Bloom {
            enabled: self.enabled,
            intensity: self.intensity,
            threshold: self.threshold,
            soft_knee: self.soft_knee,
            scatter: self.scatter,
            composite: value_of(&BLOOM_COMPOSITE, &self.composite),
            mip_count: self.mip_count,
            max_mip_height: self.max_mip_height,
            min_rect_height: self.min_rect_height,
            fast: self.fast,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct VignetteRepr {
    enabled: bool,
    intensity: f32,
    smoothness: f32,
    roundness: f32,
    center: [f32; 2],
    color: [f32; 3],
}

impl Default for VignetteRepr {
    fn default() -> Self {
        Self::of(&Vignette::default())
    }
}

impl VignetteRepr {
    fn of(v: &Vignette) -> Self {
        Self {
            enabled: v.enabled,
            intensity: v.intensity,
            smoothness: v.smoothness,
            roundness: v.roundness,
            center: v.center.to_array(),
            color: v.color.to_array(),
        }
    }
    fn value(&self) -> Vignette {
        Vignette {
            enabled: self.enabled,
            intensity: self.intensity,
            smoothness: self.smoothness,
            roundness: self.roundness,
            center: self.center.into(),
            color: self.color.into(),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct FilmGrainRepr {
    enabled: bool,
    intensity: f32,
    size: f32,
    luminance_response: f32,
    animated: bool,
    seed: u32,
}

impl Default for FilmGrainRepr {
    fn default() -> Self {
        Self::of(&FilmGrain::default())
    }
}

impl FilmGrainRepr {
    fn of(g: &FilmGrain) -> Self {
        Self {
            enabled: g.enabled,
            intensity: g.intensity,
            size: g.size,
            luminance_response: g.luminance_response,
            animated: g.animated,
            seed: g.seed,
        }
    }
    fn value(&self) -> FilmGrain {
        FilmGrain {
            enabled: self.enabled,
            intensity: self.intensity,
            size: self.size,
            luminance_response: self.luminance_response,
            animated: self.animated,
            seed: self.seed,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct DistortionRepr {
    enabled: bool,
    strength: f32,
    chromatic: f32,
    resolution: String,
}

impl Default for DistortionRepr {
    fn default() -> Self {
        Self::of(&Distortion::default())
    }
}

impl DistortionRepr {
    fn of(d: &Distortion) -> Self {
        Self {
            enabled: d.enabled,
            strength: d.strength,
            chromatic: d.chromatic,
            resolution: name_of(&DISTORTION_RESOLUTION, d.resolution),
        }
    }
    fn value(&self) -> Distortion {
        Distortion {
            enabled: self.enabled,
            strength: self.strength,
            chromatic: self.chromatic,
            resolution: value_of(&DISTORTION_RESOLUTION, &self.resolution),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct ColorGradingRepr {
    temperature: f32,
    tint: f32,
    saturation: f32,
    contrast: f32,
    lift: [f32; 3],
    gamma: [f32; 3],
    gain: [f32; 3],
}

impl Default for ColorGradingRepr {
    fn default() -> Self {
        Self::of(&ColorGrading::default())
    }
}

impl ColorGradingRepr {
    fn of(g: &ColorGrading) -> Self {
        Self {
            temperature: g.temperature,
            tint: g.tint,
            saturation: g.saturation,
            contrast: g.contrast,
            lift: g.lift.to_array(),
            gamma: g.gamma.to_array(),
            gain: g.gain.to_array(),
        }
    }
    fn value(&self) -> ColorGrading {
        ColorGrading {
            temperature: self.temperature,
            tint: self.tint,
            saturation: self.saturation,
            contrast: self.contrast,
            lift: self.lift.into(),
            gamma: self.gamma.into(),
            gain: self.gain.into(),
            ..ColorGrading::default()
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct PostProcessRepr {
    enabled: bool,
    exposure: f32,
    auto_exposure: AutoExposureRepr,
    tonemapper: String,
    bloom: BloomRepr,
    anti_aliasing: String,
    vignette: VignetteRepr,
    chromatic_aberration: f32,
    film_grain: FilmGrainRepr,
    distortion: DistortionRepr,
    color_grading: ColorGradingRepr,
    dither: bool,
    display_gamma: f32,
}

impl Default for PostProcessRepr {
    fn default() -> Self {
        Self::of(&PostProcess::default()).expect("no handles")
    }
}

impl PostProcessRepr {
    /// `None` for settings with session-local handles (a LUT, a grading shader).
    fn of(p: &PostProcess) -> Option<Self> {
        if p.color_grading.lut.is_some() || p.color_grading.shader.is_some() {
            return None;
        }
        Some(Self {
            enabled: p.enabled,
            exposure: p.exposure,
            auto_exposure: AutoExposureRepr::of(&p.auto_exposure),
            tonemapper: name_of(&TONEMAPPERS, p.tonemapper),
            bloom: BloomRepr::of(&p.bloom),
            anti_aliasing: name_of(&ANTI_ALIASING, p.anti_aliasing),
            vignette: VignetteRepr::of(&p.vignette),
            chromatic_aberration: if p.chromatic_aberration.enabled {
                p.chromatic_aberration.intensity
            } else {
                0.0
            },
            film_grain: FilmGrainRepr::of(&p.film_grain),
            distortion: DistortionRepr::of(&p.distortion),
            color_grading: ColorGradingRepr::of(&p.color_grading),
            dither: p.dither,
            display_gamma: p.display_gamma,
        })
    }
    fn post(&self) -> PostProcess {
        PostProcess {
            enabled: self.enabled,
            exposure: self.exposure,
            auto_exposure: self.auto_exposure.value(),
            tonemapper: value_of(&TONEMAPPERS, &self.tonemapper),
            bloom: self.bloom.value(),
            anti_aliasing: value_of(&ANTI_ALIASING, &self.anti_aliasing),
            vignette: self.vignette.value(),
            chromatic_aberration: ChromaticAberration {
                enabled: self.chromatic_aberration > 0.0,
                intensity: self.chromatic_aberration,
            },
            film_grain: self.film_grain.value(),
            distortion: self.distortion.value(),
            color_grading: self.color_grading.value(),
            dither: self.dither,
            display_gamma: self.display_gamma,
            // Fog, SSAO and SSR are not editable here yet (city effects): they keep their defaults.
            ..PostProcess::default()
        }
    }
}

/// What a shadow map covers: `Camera` (the first active Primary camera) or a fixed box.
#[derive(Serialize, Deserialize)]
enum ShadowFitRepr {
    Camera {
        max_distance: f32,
        #[serde(default)]
        receivers: Option<[[f32; 3]; 2]>,
    },
    Bounds([[f32; 3]; 2]),
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct DirectionalShadowRepr {
    map_size: u32,
    fit: ShadowFitRepr,
    filter: String,
    depth_bias: f32,
    normal_bias: f32,
    slope_bias: f32,
    strength: f32,
    caster_depth: f32,
    min_caster_pixels: f32,
}

impl Default for DirectionalShadowRepr {
    fn default() -> Self {
        Self::of(&DirectionalShadow::default()).expect("default fit")
    }
}

impl DirectionalShadowRepr {
    /// `None` for fits naming a camera entity (not representable across sessions).
    fn of(s: &DirectionalShadow) -> Option<Self> {
        let aabb = |b: &Aabb| [b.min.to_array(), b.max.to_array()];
        let fit = match &s.fit {
            ShadowFit::Camera {
                camera: None,
                max_distance,
                receivers,
            } => ShadowFitRepr::Camera {
                max_distance: *max_distance,
                receivers: receivers.as_ref().map(aabb),
            },
            ShadowFit::Bounds(b) => ShadowFitRepr::Bounds(aabb(b)),
            _ => return None,
        };
        Some(Self {
            map_size: s.map_size,
            fit,
            filter: name_of(&SHADOW_FILTERS, s.filter),
            depth_bias: s.depth_bias,
            normal_bias: s.normal_bias,
            slope_bias: s.slope_bias,
            strength: s.strength,
            caster_depth: s.caster_depth,
            min_caster_pixels: s.min_caster_pixels,
        })
    }
    fn shadow(&self) -> DirectionalShadow {
        let aabb = |b: &[[f32; 3]; 2]| Aabb::new(b[0].into(), b[1].into());
        DirectionalShadow {
            map_size: self.map_size,
            fit: match &self.fit {
                ShadowFitRepr::Camera {
                    max_distance,
                    receivers,
                } => ShadowFit::Camera {
                    camera: None,
                    max_distance: *max_distance,
                    receivers: receivers.as_ref().map(aabb),
                },
                ShadowFitRepr::Bounds(b) => ShadowFit::Bounds(aabb(b)),
            },
            filter: value_of(&SHADOW_FILTERS, &self.filter),
            depth_bias: self.depth_bias,
            normal_bias: self.normal_bias,
            slope_bias: self.slope_bias,
            strength: self.strength,
            caster_depth: self.caster_depth,
            min_caster_pixels: self.min_caster_pixels,
        }
    }
}

/// Register the render components of a level. Types that are already registered are left alone.
pub(crate) fn register(r: &mut ComponentRegistry) {
    if !r.is_registered::<Material>() {
        r.register_mapped::<Material, MaterialRepr>(
            names::MATERIAL,
            |m, _| {
                Some(MaterialRepr {
                    base_color: m.base_color.to_array(),
                    metallic: m.metallic,
                    roughness: m.roughness,
                    reflectance: m.reflectance,
                    character_shading: m.character_shading,
                    emissive: m.emissive.to_array(),
                    unlit: m.unlit,
                    double_sided: m.double_sided,
                    alpha_blend: m.alpha_blend,
                    blend: BlendRepr::of(m.blend),
                    alpha_cutoff: m.alpha_cutoff,
                    normal_scale: m.normal_scale,
                    occlusion_strength: m.occlusion_strength,
                    shadows: ShadowModeRepr::of(m.shadows),
                    render_order: m.render_order,
                })
            },
            |r, _| {
                Some(Material {
                    base_color: r.base_color.into(),
                    metallic: r.metallic,
                    roughness: r.roughness,
                    reflectance: r.reflectance,
                    character_shading: r.character_shading,
                    emissive: r.emissive.into(),
                    unlit: r.unlit,
                    double_sided: r.double_sided,
                    alpha_blend: r.alpha_blend,
                    blend: r.blend.mode(),
                    alpha_cutoff: r.alpha_cutoff,
                    normal_scale: r.normal_scale,
                    occlusion_strength: r.occlusion_strength,
                    shadows: r.shadows.mode(),
                    render_order: r.render_order,
                    // Session-local GPU handles (textures, maps, custom shader) are not
                    // serialized.
                    ..Default::default()
                })
            },
        );
    }
    if !r.is_registered::<DirectionalLight>() {
        r.register_mapped::<DirectionalLight, DirectionalLightRepr>(
            names::DIRECTIONAL_LIGHT,
            |l, _| {
                Some(DirectionalLightRepr {
                    color: l.color.to_array(),
                    intensity: l.intensity,
                })
            },
            |r, _| {
                Some(DirectionalLight {
                    color: r.color.into(),
                    intensity: r.intensity,
                })
            },
        );
    }
    if !r.is_registered::<PointLight>() {
        r.register_mapped::<PointLight, PointLightRepr>(
            names::POINT_LIGHT,
            |l, _| {
                Some(PointLightRepr {
                    color: l.color.to_array(),
                    intensity: l.intensity,
                    range: l.range,
                })
            },
            |r, _| {
                Some(PointLight {
                    color: r.color.into(),
                    intensity: r.intensity,
                    range: r.range,
                })
            },
        );
    }
    if !r.is_registered::<Camera3d>() {
        r.register_mapped::<Camera3d, CameraRepr>(
            names::CAMERA,
            |c, _| {
                if c.target != RenderTarget::Primary {
                    return None;
                }
                Some(CameraRepr {
                    projection: match c.projection {
                        Projection::Perspective { fov_y, near, far } => ProjectionRepr::Perspective {
                            fov_y_degrees: degrees(fov_y),
                            near,
                            far,
                        },
                        Projection::Orthographic { height, near, far } => {
                            ProjectionRepr::Orthographic { height, near, far }
                        }
                        // XR eye cameras (set per frame by the runtime): saved as the symmetric
                        // perspective of the same vertical field of view.
                        p @ Projection::Asymmetric { near, far, .. } => ProjectionRepr::Perspective {
                            fov_y_degrees: degrees(p.fov_y().unwrap_or(1.0)),
                            near,
                            far,
                        },
                    },
                    clear_color: c.clear_color.map(|c| c.to_array()),
                    order: c.order,
                    viewport: c.viewport,
                    active: c.active,
                })
            },
            |r, _| {
                Some(Camera3d {
                    projection: match r.projection {
                        ProjectionRepr::Perspective {
                            fov_y_degrees,
                            near,
                            far,
                        } => Projection::Perspective {
                            fov_y: fov_y_degrees.to_radians(),
                            near,
                            far,
                        },
                        ProjectionRepr::Orthographic { height, near, far } => {
                            Projection::Orthographic { height, near, far }
                        }
                    },
                    clear_color: r.clear_color.map(Into::into),
                    target: RenderTarget::Primary,
                    order: r.order,
                    viewport: r.viewport,
                    active: r.active,
                })
            },
        );
    }
    if !r.is_registered::<Visibility>() {
        r.register_mapped::<Visibility, VisibilityRepr>(
            names::VISIBILITY,
            |v, _| Some(VisibilityRepr(*v)),
            |v, _| Some(v.0),
        );
    }
    if !r.is_registered::<CameraFrame>() {
        r.register_mapped::<CameraFrame, CameraFrameRepr>(
            names::CAMERA_FRAME,
            |c, _| Some(CameraFrameRepr::of(c)),
            |r, _| Some(r.frame()),
        );
    }
    if !r.is_registered::<PostProcess>() {
        r.register_mapped::<PostProcess, PostProcessRepr>(
            names::POST_PROCESS,
            |p, _| PostProcessRepr::of(p),
            |r, _| Some(r.post()),
        );
    }
    if !r.is_registered::<DirectionalShadow>() {
        r.register_mapped::<DirectionalShadow, DirectionalShadowRepr>(
            names::DIRECTIONAL_SHADOW,
            |s, _| DirectionalShadowRepr::of(s),
            |r, _| Some(r.shadow()),
        );
    }
    if !r.is_registered::<Skybox>() {
        r.register_snapshot_only::<Skybox>(names::SKYBOX);
    }
    if !r.is_registered::<EnvironmentLight>() {
        r.register_snapshot_only::<EnvironmentLight>(names::ENVIRONMENT_LIGHT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use space3d_core::hecs::World;
    use space3d_render::CharacterShading;
    use space3d_scene::{Scene, save_world};

    #[test]
    fn old_material_defaults_and_character_round_trip() {
        let old: MaterialRepr = space3d_scene::serde_json::from_str(
            r#"{"base_color":[1,1,1,1],"metallic":0,"roughness":0.5,"emissive":[0,0,0]}"#,
        )
        .unwrap();
        assert_eq!(old.reflectance, 0.5);
        assert_eq!(old.character_shading, CharacterShading::Standard);
        let saved = space3d_scene::serde_json::to_value(&old).unwrap();
        assert!(saved.get("reflectance").is_none());
        assert!(saved.get("character_shading").is_none());
        let mut registry = ComponentRegistry::default();
        register(&mut registry);
        for mode in [CharacterShading::Skin, CharacterShading::Eye, CharacterShading::Hair] {
            let mut world = World::new();
            let mat = Material::default().with_reflectance(0.23).with_character_shading(mode);
            world.spawn((mat.clone(),));
            let saved = save_world(&world, &registry).unwrap().to_ron().unwrap();
            let mut next = World::new();
            let ids = Scene::from_ron(&saved)
                .unwrap()
                .spawn_into(&mut next, &registry)
                .unwrap();
            assert_eq!(*next.get::<&Material>(ids[0]).unwrap(), mat);
        }
    }
}
