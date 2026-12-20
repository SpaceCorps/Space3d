//! The CC0 assets (Poly Haven, see `ASSETS.md`): the dusk HDRI and the PBR sets of the road,
//! pavement and roofs, embedded in the binary. Every loader returns `None` on a decode error
//! and the caller falls back to the procedural stand-ins.

use crate::procgen::{Facade, TextureSet};
use space3d::assets::edit::texture::decode_image;
use space3d::assets::{AssetLoader, HdrImageLoader, LoadContext};
use space3d::prelude::*;
use space3d::render::CubemapSource;

/// The sky and where its sun is.
pub struct Sky {
    pub source: CubemapSource,
    /// Azimuth (`atan2(x, -z)`) and elevation of the brightest spot, when it is a sun.
    pub sun: Option<(f32, f32)>,
}

pub fn sky(low: bool, face: u32) -> Option<Sky> {
    // (the web's Medium tier fetched the 1k sky only: take whichever came)
    let bytes = if low {
        asset!("hdri/sunset_jhbcentral_1k.hdr")
    } else {
        asset!("hdri/sunset_jhbcentral_2k.hdr").or_else(|| asset!("hdri/sunset_jhbcentral_1k.hdr"))
    }?;
    let mut hdr = HdrImageLoader
        .load(bytes, &LoadContext::new("sunset_jhbcentral.hdr"))
        .ok()?;
    // the brightest pixel, summed over a small neighbourhood so a single hot texel does not count
    let (w, h) = (hdr.width as usize, hdr.height as usize);
    let lum = |x: usize, y: usize| {
        let p = hdr.pixels[y * w + x];
        0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]
    };
    let (mut best, mut bx, mut by) = (0.0f32, 0, 0);
    for y in (2..h - 2).step_by(2) {
        for x in (2..w - 2).step_by(2) {
            let l = lum(x, y) + lum(x + 1, y) + lum(x, y + 1) + lum(x - 1, y) + lum(x, y - 1);
            if l > best {
                (best, bx, by) = (l, x, y);
            }
        }
    }
    let u = bx as f32 / w as f32;
    let v = by as f32 / h as f32;
    let az = (u - 0.5) * std::f32::consts::TAU;
    let el = (0.5 - v) * std::f32::consts::PI;
    println!(
        "city_demo: HDRI sun peak {:.0} at azimuth {:.0}°, elevation {:.1}°",
        best / 5.0,
        az.to_degrees(),
        el.to_degrees()
    );
    // Split the dusk light by radiance before baking the environment. Cool
    // clouds and warm direct light then match on glass, roofs and asphalt.
    for (y, row) in hdr.pixels.chunks_mut(w).enumerate() {
        // Push the photographed skyline into distant haze. Keep the bright
        // cloud breaks and sun, and leave the lower hemisphere for reflections.
        let altitude = (0.5 - y as f32 / h as f32) * std::f32::consts::PI;
        let haze = crate::procgen::smooth(-0.08, 0.01, altitude) * (1.0 - crate::procgen::smooth(0.22, 0.46, altitude));
        for p in row {
            let warm = crate::procgen::smooth(1.6, 6.0, p[0]);
            let tint = Vec3::new(0.46, 0.69, 0.97).lerp(Vec3::new(1.25, 0.65, 0.26), warm);
            let sky = Vec3::new(p[0], p[1], p[2]) * tint;
            let mist = Vec3::new(0.78, 1.03, 1.44);
            let radiance = sky.lerp(mist, haze * 0.86 * (1.0 - warm));
            p[..3].copy_from_slice(&radiance.to_array());
        }
    }
    Some(Sky {
        source: CubemapSource::from_equirect_hdr(&hdr).with_face_size(face),
        sun: (best / 5.0 > 8.0).then_some((az, el)),
    })
}

fn halve(img: ImageData) -> ImageData {
    let (w, h) = (img.width / 2, img.height / 2);
    let mut out = ImageData::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0u32; 4];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let p = img.get(x * 2 + dx, y * 2 + dy);
                for k in 0..4 {
                    acc[k] += u32::from(p[k]);
                }
            }
            out.set(
                x,
                y,
                [
                    (acc[0] / 4) as u8,
                    (acc[1] / 4) as u8,
                    (acc[2] / 4) as u8,
                    (acc[3] / 4) as u8,
                ],
            );
        }
    }
    out
}

/// A Poly Haven PBR set (diffuse, `arm` = AO/roughness/metal, GL normal), made wetter: the
/// albedo scaled by `base_mul` and the roughness by `rough_mul`. Halved in size on `low`.
/// `rough_min` (0..1) keeps the glossiest texels from going to a mirror: on a grainy normal map
/// those glitter in sharp highlights.
fn surface(
    diff: &[u8],
    arm: &[u8],
    nor: &[u8],
    low: bool,
    base_mul: f32,
    rough_mul: f32,
    rough_min: f32,
) -> Option<TextureSet> {
    let (mut base, mut orm, mut normal) = (
        decode_image(diff).ok()?,
        decode_image(arm).ok()?,
        decode_image(nor).ok()?,
    );
    if low && base.width > 512 {
        (base, orm, normal) = (halve(base), halve(orm), halve(normal));
    }
    for p in base.pixels.chunks_mut(4) {
        for c in &mut p[..3] {
            *c = (f32::from(*c) * base_mul).min(255.0) as u8;
        }
    }
    for p in orm.pixels.chunks_mut(4) {
        p[1] = (f32::from(p[1]) * rough_mul).clamp((rough_min * 255.0).max(4.0), 255.0) as u8;
    }
    Some(TextureSet {
        base,
        normal,
        orm,
        emissive: ImageData::filled(1, 1, [0, 0, 0, 255]),
    })
}

/// The three maps of a set, `None` while a file is missing.
macro_rules! set {
    ($name:literal) => {
        match (
            asset!(concat!("tex/", $name, "_Diffuse.jpg")),
            asset!(concat!("tex/", $name, "_arm.jpg")),
            asset!(concat!("tex/", $name, "_nor_gl.jpg")),
        ) {
            (Some(d), Some(a), Some(n)) => (d, a, n),
            _ => return None,
        }
    };
}

/// Wet asphalt (`asphalt_02`).
pub fn asphalt(low: bool) -> Option<TextureSet> {
    let (d, a, n) = set!("asphalt_02");
    let mut set = surface(
        d,
        a,
        n,
        low,
        crate::knob("CITY_ROAD_BASE", 0.29),
        crate::knob("CITY_ROAD_ROUGH", 0.13),
        crate::knob("CITY_ROAD_ROUGH_MIN", 0.12),
    )?;
    // The rain film pools in depressions. Exposed aggregate is both
    // brighter and rougher. Periodic noise keeps the four-metre tile seamless.
    let width = set.orm.width as usize;
    let (orm_pixels, _) = set.orm.pixels.as_chunks_mut::<4>();
    let (base_pixels, _) = set.base.pixels.as_chunks_mut::<4>();
    for (i, (orm, base)) in orm_pixels.iter_mut().zip(base_pixels).enumerate() {
        let u = (i % width) as f32 / width as f32;
        let v = (i / width) as f32 / width as f32;
        let height = crate::procgen::fbm_t(u * 4.0, v * 4.0, 4, 5, 934) + f32::from(base[0]) * 0.003;
        let dry = crate::procgen::smooth(0.45, 0.73, height);
        orm[1] = (f32::from(orm[1]) + dry * 76.0).min(255.0) as u8;
        for c in &mut base[..3] {
            *c = (f32::from(*c) * (0.48 + 0.52 * dry)) as u8;
        }
    }
    Some(set)
}

/// Pavement (`concrete_pavement`), damp.
pub fn paving(low: bool) -> Option<TextureSet> {
    let (d, a, n) = set!("concrete_pavement");
    surface(
        d,
        a,
        n,
        low,
        crate::knob("CITY_PAVE_BASE", 0.26),
        crate::knob("CITY_PAVE_ROUGH", 0.4),
        0.0,
    )
}

/// Roofs (`bitumen`).
pub fn roof(low: bool) -> Option<TextureSet> {
    let (d, a, n) = set!("bitumen");
    surface(d, a, n, low, 0.7, 0.85, 0.0)
}

// ----------------------------------------------------------------------------------------------
// Models (GLB)
// ----------------------------------------------------------------------------------------------

use space3d::assets::loaders::load_gltf;
use space3d::assets::render::{ModelUploadOptions, PreparedModel, prepare_model};

/// One vehicle model: size in model units (before `scale`) and how common it is.
pub struct CarModel {
    pub name: &'static str,
    pub model: PreparedModel,
    pub half_len: f32,
    pub scale: f32,
    pub weight: u32,
    /// The painted head and tail light of the right side, model units: (x centre, half width,
    /// y low, y high, z of the end face); the left side mirrors them.
    pub lights: [LightBox; 2],
}

/// (x centre, half width, y low, y high, z) of one painted car light.
pub type LightBox = (f32, f32, f32, f32, f32);

/// The cars' shared palette (Kenney's colour map) in several paint jobs, and the packed
/// occlusion/roughness/metal map that makes the paint glossy and metallic and the trim chrome or
/// rubber.
pub struct CarPalette {
    /// Paint jobs: 0 is the original colours, the rest recolour the paint swatches.
    pub variants: Vec<ImageData>,
    pub orm: ImageData,
}

pub struct Models {
    pub palette: Option<CarPalette>,
    pub cars: Vec<CarModel>,
    pub hydrant: Option<PreparedModel>,
    pub trash: Option<PreparedModel>,
    pub bench: Option<PreparedModel>,
}

fn prepared(bytes: &[u8], name: &str) -> Option<PreparedModel> {
    match load_gltf(bytes, &LoadContext::new(name), true) {
        Ok(m) => Some(prepare_model(&m, &ModelUploadOptions::default())),
        Err(e) => {
            eprintln!("city_demo: {name}: {e}");
            None
        }
    }
}

macro_rules! car {
    ($name:literal, $half_len:expr, $scale:expr, $weight:expr) => {
        (
            $name,
            asset!(concat!("models/kenney_", $name, ".glb")),
            $half_len,
            $scale,
            $weight,
        )
    };
}

/// Where each model's head and tail lights are painted (`tools/car_lights.py` prints this from
/// the models' palette texture): front, back.
const CAR_LIGHTS: [(&str, LightBox, LightBox); 10] = [
    (
        "sedan",
        (0.413, 0.138, 0.600, 0.717, 1.150),
        (0.413, 0.138, 0.600, 0.700, -1.250),
    ),
    (
        "sedan-sports",
        (0.413, 0.138, 0.600, 0.700, 1.150),
        (0.481, 0.069, 0.600, 0.700, -1.250),
    ),
    (
        "hatchback-sports",
        (0.450, 0.100, 0.500, 0.600, 1.300),
        (0.450, 0.100, 0.800, 0.900, -1.300),
    ),
    (
        "taxi",
        (0.413, 0.138, 0.500, 0.800, 1.250),
        (0.413, 0.138, 0.600, 0.700, -1.350),
    ),
    (
        "suv",
        (0.412, 0.100, 0.550, 0.750, 1.250),
        (0.450, 0.100, 0.500, 0.600, -1.150),
    ),
    (
        "suv-luxury",
        (0.378, 0.172, 0.500, 0.800, 1.300),
        (0.450, 0.100, 0.700, 0.800, -1.400),
    ),
    (
        "van",
        (0.447, 0.103, 0.600, 0.725, 1.250),
        (0.413, 0.138, 0.600, 0.700, -1.350),
    ),
    (
        "delivery",
        (0.413, 0.138, 0.600, 0.725, 1.500),
        (0.550, 0.100, 0.400, 0.500, -1.600),
    ),
    (
        "truck",
        (0.481, 0.069, 0.500, 0.708, 1.350),
        (0.413, 0.138, 0.600, 0.700, -1.450),
    ),
    (
        "police",
        (0.450, 0.100, 0.500, 0.600, 1.300),
        (0.450, 0.100, 0.650, 0.750, -1.500),
    ),
];

pub fn models() -> Models {
    let list = [
        car!("sedan", 1.3, 1.3, 4),
        car!("sedan-sports", 1.3, 1.3, 1),
        car!("hatchback-sports", 1.45, 1.3, 2),
        car!("taxi", 1.4, 1.3, 3),
        car!("suv", 1.35, 1.32, 3),
        car!("suv-luxury", 1.45, 1.32, 1),
        car!("van", 1.4, 1.38, 1),
        car!("delivery", 1.65, 1.5, 1),
        car!("truck", 1.5, 1.5, 1),
        car!("police", 1.57, 1.3, 1),
    ];
    let cars = list
        .into_iter()
        .filter_map(|(name, bytes, half_len, scale, weight)| {
            let (_, front, back) = CAR_LIGHTS.iter().find(|l| l.0 == name)?;
            Some(CarModel {
                name,
                model: prepared(bytes?, name)?,
                half_len,
                scale,
                weight,
                lights: [*front, *back],
            })
        })
        .collect();
    Models {
        palette: car_palette(),
        cars,
        hydrant: asset!("models/polyhaven_fire_hydrant.glb").and_then(|b| prepared(b, "hydrant.glb")),
        trash: asset!("models/polyhaven_metal_trash_can.glb").and_then(|b| prepared(b, "trash.glb")),
        bench: asset!("models/polyhaven_painted_wooden_bench.glb").and_then(|b| prepared(b, "bench.glb")),
    }
}

/// A real wall for a facade kind and the meters one repeat of it covers (`None` for glass:
/// curtain walls are smooth dark metal, drawn from the facade atlas alone).
pub fn wall(kind: Facade, low: bool) -> Option<(TextureSet, f32)> {
    let (set, tile) = match kind {
        Facade::Concrete => (set!("brushed_concrete_04"), 3.0),
        Facade::Brick => (set!("brick_wall_10"), 1.6),
        Facade::Stone => (set!("beige_wall_002"), 2.5),
        Facade::Glass => return None,
    };
    surface(
        set.0,
        set.1,
        set.2,
        low,
        if kind == Facade::Brick { 1.0 } else { 0.95 },
        0.95,
        0.0,
    )
    .map(|s| (s, tile))
}

fn rgb_to_hsv(c: [f32; 3]) -> [f32; 3] {
    let (mx, mn) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    let d = mx - mn;
    let h = if d < 1e-6 {
        0.0
    } else if mx == c[0] {
        ((c[1] - c[2]) / d).rem_euclid(6.0)
    } else if mx == c[1] {
        (c[2] - c[0]) / d + 2.0
    } else {
        (c[0] - c[1]) / d + 4.0
    };
    [h * 60.0, if mx > 0.0 { d / mx } else { 0.0 }, mx]
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [f32; 3] {
    let f = |n: f32| {
        let k = (n + h / 60.0).rem_euclid(6.0);
        v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)
    };
    [f(5.0), f(3.0), f(1.0)]
}

/// What a palette swatch is: paint, chrome, rubber/trim or a light.
#[derive(Clone, Copy, PartialEq)]
enum Swatch {
    Paint,
    Chrome,
    Trim,
    Light,
}

fn classify(rgb: [f32; 3]) -> Swatch {
    let [_, s, v] = rgb_to_hsv(rgb);
    let lum = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
    if s > 0.18 && v > 0.28 {
        Swatch::Paint
    } else if lum < 0.45 {
        Swatch::Trim
    } else if lum > 0.75 {
        Swatch::Light
    } else {
        Swatch::Chrome
    }
}

/// Paint jobs: (hue, saturation, value factor); a saturation of 0 is white / grey / black.
const PAINTS: [(f32, f32, f32); 8] = [
    (0.0, -1.0, 1.0), // the original
    (355.0, 0.8, 0.85),
    (218.0, 0.7, 0.75),
    (0.0, 0.0, 1.6),     // white
    (0.0, 0.0, 0.5),     // charcoal
    (210.0, 0.05, 1.15), // silver
    (150.0, 0.6, 0.6),
    (28.0, 0.8, 1.05),
];

fn car_palette() -> Option<CarPalette> {
    let bytes = asset!("tex/kenney_car_colormap.png")?;
    let base = decode_image(bytes).ok()?;
    let mut orm = ImageData::new(base.width, base.height);
    for (i, p) in base.pixels.chunks(4).enumerate() {
        let rgb = [
            f32::from(p[0]) / 255.0,
            f32::from(p[1]) / 255.0,
            f32::from(p[2]) / 255.0,
        ];
        // (roughness, metal); the occlusion channel stays open
        let (r, m) = match classify(rgb) {
            Swatch::Paint => (0.18, 0.6),
            Swatch::Chrome => (0.26, 0.9),
            Swatch::Trim => (0.55, 0.15),
            Swatch::Light => (0.3, 0.0),
        };
        let (x, y) = (i as u32 % base.width, i as u32 / base.width);
        orm.set(x, y, [255, (r * 255.0) as u8, (m * 255.0) as u8, 255]);
    }
    let variants = PAINTS
        .iter()
        .map(|&(hue, sat, val)| {
            let mut img = base.clone();
            for p in img.pixels.chunks_mut(4) {
                let rgb = [
                    f32::from(p[0]) / 255.0,
                    f32::from(p[1]) / 255.0,
                    f32::from(p[2]) / 255.0,
                ];
                let out = match classify(rgb) {
                    Swatch::Paint if sat >= 0.0 => {
                        let [_, s0, v0] = rgb_to_hsv(rgb);
                        hsv_to_rgb(hue, (sat * (0.7 + 0.5 * s0)).min(1.0), (v0 * val).min(1.0))
                    }
                    _ => rgb,
                };
                for k in 0..3 {
                    p[k] = (out[k] * 255.0).round().clamp(0.0, 255.0) as u8;
                }
            }
            img
        })
        .collect();
    Some(CarPalette { variants, orm })
}
