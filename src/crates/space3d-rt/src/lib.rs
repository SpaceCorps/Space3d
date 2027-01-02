//! Settings of the hardware ray-traced effects (shadows, reflections, ambient occlusion): plain
//! `Copy` structs with `Default` (disabled), the `rt` field of `space3d_render::PostProcess`.
//! The scene (BLAS/TLAS) is in `space3d_render::rt`, the passes in `screenfx.rs` / `rt.wgsl`;
//! src/docs/graphics/ray-tracing.md.

use bytemuck::{Pod, Zeroable};

pub const RT_WGSL: &str = include_str!("rt.wgsl");

/// Instance mask of opaque instances (shadow rays use it alone).
pub const MASK_OPAQUE: u8 = 1;
/// Instance mask of blended / additive instances (seen by reflection rays only).
pub const MASK_BLENDED: u8 = 2;
/// Instance mask of alpha-masked instances (foliage cards, fences): the acceleration structure
/// has no texture to test, so no ray sees them (they are solid quads to it, which would shade
/// and occlude as walls).
pub const MASK_MASKED: u8 = 4;

/// Matches `RtInstance` in rt.wgsl: where the instance's mesh lives in the arena and its material.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct GpuRtInstance {
    /// Arena vertex index of the mesh's first vertex.
    pub vertex_base: u32,
    /// Arena index-buffer position of the mesh's first index.
    pub first_index: u32,
    /// Index into the material table.
    pub material: u32,
    pub flags: u32,
}

/// Matches `RtMaterial` in rt.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct GpuRtMaterial {
    /// Linear base color (rgb) and normalized dielectric reflectance (w).
    pub base: [f32; 4],
    /// Emissive radiance (rgb), w: 1 for unlit.
    pub emissive: [f32; 4],
    /// x metallic, y roughness, z 1 for blended, w 1 for alpha-masked.
    pub params: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<GpuRtInstance>() == 16);
const _: () = assert!(std::mem::size_of::<GpuRtMaterial>() == 48);

fn finite(v: f32, default: f32) -> f32 {
    if v.is_finite() { v } else { default }
}

/// Hardware ray tracing of the HDR scene: sun shadows, reflections, ambient occlusion.
///
/// Opt-in per camera and never required: on a device without ray queries
/// (`GraphicsCaps::ray_tracing`), in the Ldr fallback or in Direct mode the settings are
/// ignored and the screen-space effects (`Ssr`, `Ssao`) and the shadow map run as authored. A
/// camera whose `RayTracing` is at its default renders as without it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayTracing {
    /// Master switch. Default false.
    pub enabled: bool,
    /// Ray-traced sun shadow.
    pub shadows: RtShadows,
    /// Ray-traced reflections (replace `Ssr`).
    pub reflections: RtReflections,
    /// Ray-traced ambient occlusion (replaces `Ssao`).
    pub ao: RtAo,
    /// More ECS instances than this skip ray tracing (warned once). Default 262144.
    pub max_instances: u32,
}

impl Default for RayTracing {
    fn default() -> Self {
        Self {
            enabled: false,
            shadows: RtShadows::default(),
            reflections: RtReflections::default(),
            ao: RtAo::default(),
            max_instances: 262_144,
        }
    }
}

impl RayTracing {
    /// Enabled with shadows, reflections and AO on, defaults otherwise.
    pub fn on() -> Self {
        Self {
            enabled: true,
            shadows: RtShadows::on(),
            reflections: RtReflections::on(),
            ao: RtAo::on(),
            ..Self::default()
        }
    }
    /// Set [`Self::shadows`].
    pub fn with_shadows(mut self, s: RtShadows) -> Self {
        self.shadows = s;
        self
    }
    /// Set [`Self::reflections`].
    pub fn with_reflections(mut self, r: RtReflections) -> Self {
        self.reflections = r;
        self
    }
    /// Set [`Self::ao`].
    pub fn with_ao(mut self, a: RtAo) -> Self {
        self.ao = a;
        self
    }
    /// Enabled and at least one effect enabled.
    pub fn any(&self) -> bool {
        self.enabled && (self.shadows.enabled || self.reflections.enabled || self.ao.enabled)
    }
    /// Sun shadows requested (master and effect switch).
    pub fn shadows_on(&self) -> bool {
        self.enabled && self.shadows.enabled && self.shadows.strength > 0.0
    }
    /// Reflections requested.
    pub fn reflections_on(&self) -> bool {
        self.enabled && self.reflections.enabled && self.reflections.intensity > 0.0
    }
    /// AO requested.
    pub fn ao_on(&self) -> bool {
        self.enabled && self.ao.enabled && self.ao.intensity > 0.0
    }
}

/// Ray-traced sun shadow: `rays` shadow rays per pixel toward a random point of the sun disc
/// (a cone of `sun_angle` degrees around the light direction), so the penumbra widens with the
/// distance between occluder and receiver. The result replaces the shadow-map term of the
/// view's shadow-casting directional light for opaque surfaces; a depth-aware blur removes the
/// ray noise.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RtShadows {
    /// Default false.
    pub enabled: bool,
    /// Shadow rays per pixel, 1..=8. Default 4.
    pub rays: u32,
    /// Angular diameter of the sun disc in degrees (0 = hard shadows; the real sun is 0.53, the
    /// default is a softer, art-directed 2). Default 2.0.
    pub sun_angle: f32,
    /// Ray length in world units. Default 2000.
    pub max_distance: f32,
    /// How dark full shadow gets, 0..=1. Default 1.
    pub strength: f32,
    /// The traced shadow fades back to the shadow map's between 0.7x and 1x of this view
    /// distance (far geometry is not worth rays; the map covers it). Default 600.
    pub range: f32,
    /// A traced shadow never removes more than `1 - min_light` of a pixel's colour: the
    /// ambient and image-based light the sun term leaves must not go black. Default 0.12.
    pub min_light: f32,
}

impl Default for RtShadows {
    fn default() -> Self {
        Self {
            enabled: false,
            rays: 4,
            sun_angle: 2.0,
            max_distance: 2000.0,
            strength: 1.0,
            range: 600.0,
            min_light: 0.12,
        }
    }
}

impl RtShadows {
    /// Enabled with the defaults.
    pub fn on() -> Self {
        Self {
            enabled: true,
            ..Self::default()
        }
    }
    /// Set [`Self::rays`].
    pub fn with_rays(mut self, n: u32) -> Self {
        self.rays = n;
        self
    }
    /// Set [`Self::min_light`].
    pub fn with_min_light(mut self, m: f32) -> Self {
        self.min_light = m;
        self
    }
    /// Set [`Self::sun_angle`].
    pub fn with_sun_angle(mut self, degrees: f32) -> Self {
        self.sun_angle = degrees;
        self
    }
}

/// Ray-traced reflections: a ray from each smooth opaque pixel in the (GGX-spread) mirror
/// direction; a hit is shaded with the sun (optionally with a shadow ray), the point lights,
/// the environment (diffuse and specular) and the emissive colour of the hit surface; a miss
/// leaves the pixel's image-based specular. Replaces `space3d_render::Ssr` where active.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RtReflections {
    /// Default false.
    pub enabled: bool,
    /// Rays per pixel, 1..=4. Default 2.
    pub samples: u32,
    /// Ray length in world units. Default 400.
    pub max_distance: f32,
    /// No reflection from surfaces rougher than this; it fades in from 0.6x of it. Default 0.6.
    pub max_roughness: f32,
    /// 0..=2. Default 1.
    pub intensity: f32,
    /// Extra gain of reflected radiance above display white (lamps, neon, headlights), up to
    /// `1 + hdr_boost` at 4x white. Default 1.
    pub hdr_boost: f32,
    /// Shadow rays from the hit toward the sun and contributing point lights. Default true.
    pub hit_shadows: bool,
    /// Depth-aware blur taps each side of the reflection, 0..=4. Default 4.
    pub denoise: u32,
}

impl Default for RtReflections {
    fn default() -> Self {
        Self {
            enabled: false,
            samples: 2,
            max_distance: 400.0,
            max_roughness: 0.6,
            intensity: 1.0,
            hdr_boost: 1.0,
            hit_shadows: true,
            denoise: 4,
        }
    }
}

impl RtReflections {
    /// Enabled with the defaults.
    pub fn on() -> Self {
        Self {
            enabled: true,
            ..Self::default()
        }
    }
    /// Set [`Self::samples`].
    pub fn with_samples(mut self, n: u32) -> Self {
        self.samples = n;
        self
    }
    /// Set [`Self::max_roughness`].
    pub fn with_max_roughness(mut self, r: f32) -> Self {
        self.max_roughness = r;
        self
    }
    /// Set [`Self::hdr_boost`].
    pub fn with_hdr_boost(mut self, b: f32) -> Self {
        self.hdr_boost = b;
        self
    }
    /// Set [`Self::max_distance`].
    pub fn with_distance(mut self, d: f32) -> Self {
        self.max_distance = d;
        self
    }
}

/// Ray-traced ambient occlusion: `rays` cosine-weighted rays of length `radius` per pixel, the
/// visible fraction (with a distance falloff) attenuates indirect lighting like `space3d_render::Ssao`
/// (same blur and apply pass). Replaces `Ssao` where active.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RtAo {
    /// Default false.
    pub enabled: bool,
    /// Rays per pixel, 1..=8. Default 2.
    pub rays: u32,
    /// World units. Default 2.
    pub radius: f32,
    /// 0..=2. Default 1.
    pub intensity: f32,
    /// Contrast exponent. Default 1.5.
    pub power: f32,
    /// Bilateral blur taps each side, 0..=8. Default 3.
    pub blur_radius: u32,
}

impl Default for RtAo {
    fn default() -> Self {
        Self {
            enabled: false,
            rays: 2,
            radius: 2.0,
            intensity: 1.0,
            power: 1.5,
            blur_radius: 3,
        }
    }
}

impl RtAo {
    /// Enabled with the defaults.
    pub fn on() -> Self {
        Self {
            enabled: true,
            ..Self::default()
        }
    }
    /// Set [`Self::rays`].
    pub fn with_rays(mut self, n: u32) -> Self {
        self.rays = n;
        self
    }
    /// Set [`Self::radius`].
    pub fn with_radius(mut self, r: f32) -> Self {
        self.radius = r;
        self
    }
    /// Set [`Self::intensity`].
    pub fn with_intensity(mut self, i: f32) -> Self {
        self.intensity = i;
        self
    }
}

/// The settings packed for the shader (`rt_*` of `Fx` in screenfx.wgsl): three vec4s.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RtParams {
    /// Shadows: rays, tan(half sun angle), max distance, strength.
    pub shadow: [f32; 4],
    /// Reflections: samples, max distance, max roughness, intensity.
    pub refl: [f32; 4],
    /// Reflections (2) and AO: hdr boost, hit shadows (0/1), denoise taps, -; AO below.
    pub refl2: [f32; 4],
    /// AO: rays, radius, intensity, power.
    pub ao: [f32; 4],
    /// Shadows (2): range, minimum light kept, -, -.
    pub shadow2: [f32; 4],
}

impl RtParams {
    pub fn new(rt: &RayTracing) -> Self {
        let s = &rt.shadows;
        let r = &rt.reflections;
        let a = &rt.ao;
        let half = finite(s.sun_angle, 2.0).clamp(0.0, 20.0).to_radians() * 0.5;
        Self {
            shadow: [
                s.rays.clamp(1, 8) as f32,
                half.tan(),
                finite(s.max_distance, 2000.0).max(1.0),
                finite(s.strength, 1.0).clamp(0.0, 1.0),
            ],
            refl: [
                r.samples.clamp(1, 4) as f32,
                finite(r.max_distance, 400.0).max(0.1),
                finite(r.max_roughness, 0.6).clamp(0.01, 1.0),
                finite(r.intensity, 1.0).clamp(0.0, 2.0),
            ],
            refl2: [
                finite(r.hdr_boost, 1.0).clamp(0.0, 8.0),
                if r.hit_shadows { 1.0 } else { 0.0 },
                r.denoise.min(4) as f32,
                0.0,
            ],
            shadow2: [
                finite(s.range, 600.0).max(1.0),
                finite(s.min_light, 0.12).clamp(0.0, 1.0),
                0.0,
                0.0,
            ],
            ao: [
                a.rays.clamp(1, 8) as f32,
                finite(a.radius, 2.0).max(0.01),
                finite(a.intensity, 1.0).clamp(0.0, 2.0),
                finite(a.power, 1.5).clamp(0.1, 8.0),
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_disabled() {
        let d = RayTracing::default();
        assert!(!d.enabled && !d.any());
        assert!(!d.shadows.enabled && !d.reflections.enabled && !d.ao.enabled);
        let on = RayTracing::on();
        assert!(on.any() && on.shadows_on() && on.reflections_on() && on.ao_on());
    }

    #[test]
    fn master_switch_gates_the_effects() {
        let mut rt = RayTracing::on();
        rt.enabled = false;
        assert!(!rt.any() && !rt.shadows_on() && !rt.reflections_on() && !rt.ao_on());
        let only_ao = RayTracing::default().with_ao(RtAo::on());
        assert!(!only_ao.any(), "master is off");
        let only_ao = RayTracing {
            enabled: true,
            ..only_ao
        };
        assert!(only_ao.any() && only_ao.ao_on() && !only_ao.shadows_on());
        let zero = RayTracing::on().with_ao(RtAo::on().with_intensity(0.0));
        assert!(!zero.ao_on() && zero.reflections_on());
    }

    #[test]
    fn params_are_clamped_and_finite() {
        let rt = RayTracing::on()
            .with_shadows(RtShadows::on().with_rays(99).with_sun_angle(f32::NAN))
            .with_reflections(RtReflections::on().with_samples(0).with_max_roughness(7.0))
            .with_ao(RtAo::on().with_rays(0).with_radius(-1.0));
        let p = RtParams::new(&rt);
        assert_eq!(p.shadow[0], 8.0);
        assert!(
            (p.shadow[1] - (1.0f32.to_radians()).tan()).abs() < 1e-6,
            "NaN falls back to 2 degrees"
        );
        assert_eq!((p.refl[0], p.refl[2]), (1.0, 1.0));
        assert_eq!(p.ao[0], 1.0);
        assert!(p.ao[1] > 0.0);
        for v in p
            .shadow
            .iter()
            .chain(&p.refl)
            .chain(&p.refl2)
            .chain(&p.ao)
            .chain(&p.shadow2)
        {
            assert!(v.is_finite());
        }
    }

    #[test]
    fn sun_angle_zero_is_a_hard_shadow() {
        let rt = RayTracing::on().with_shadows(RtShadows::on().with_sun_angle(0.0));
        assert_eq!(RtParams::new(&rt).shadow[1], 0.0);
    }
}
