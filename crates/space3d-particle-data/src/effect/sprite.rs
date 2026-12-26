//! Sprite appearance, texture animation, orientation and compositing.

use serde::{Deserialize, Serialize};
use space3d_core::glam::Vec3;
use space3d_render_data::{handles::TextureHandle, material::BlendMode};

/// How a sprite layer is drawn.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpriteRender {
    /// Analytic shape or texture. Default `Glow { core: 0, hardness: 0 }`.
    pub shape: SpriteShape,
    /// Flipbook animation of a texture.
    pub flipbook: Option<Flipbook>,
    /// Blend. Default `Additive`.
    pub blend: ParticleBlend,
    /// Orientation. Default `Camera`.
    pub facing: Facing,
    /// World units; 0 = hard depth test.
    pub soft_distance: f32,
    /// Camera distance: invisible at `.0`, full at `.1` (`(0, 0)` = off).
    pub near_fade: (f32, f32),
    /// Sorting. Default `Auto`.
    pub sort: SortMode,
    /// Draw layer within the particles node (lower first). Independent of
    /// `Material::render_order`, which orders meshes only.
    pub order: i16,
    /// Color or distortion. Default `Color`.
    pub target: SpriteTarget,
    /// Largest on-screen size of a sprite, as a fraction of the viewport height; 0 (the
    /// default) uses `ParticleSettings::max_screen_size`. For intentionally huge sprites (a
    /// warp vortex) whose size and timing must not depend on the camera's zoom.
    pub max_screen_size: f32,
}

impl Default for SpriteRender {
    fn default() -> Self {
        Self {
            shape: SpriteShape::Glow {
                core: 0.0,
                hardness: 0.0,
            },
            flipbook: None,
            blend: ParticleBlend::Additive,
            facing: Facing::Camera,
            soft_distance: 0.0,
            near_fade: (0.0, 0.0),
            sort: SortMode::Auto,
            order: 0,
            target: SpriteTarget::Color,
            max_screen_size: 0.0,
        }
    }
}

impl SpriteRender {
    /// Additive sprites of `shape`.
    pub fn additive(shape: SpriteShape) -> Self {
        Self {
            shape,
            blend: ParticleBlend::Additive,
            ..Self::default()
        }
    }
    /// Velocity-stretched sprites (`scale` seconds of velocity, clamped 1..8 × the size).
    pub fn stretched(mut self, scale: f32) -> Self {
        self.facing = Facing::VelocityStretched {
            scale,
            min: 1.0,
            max: 8.0,
        };
        self
    }
    /// Draw into the post distortion buffer instead of color.
    pub fn distortion(mut self, strength: f32) -> Self {
        self.target = SpriteTarget::Distortion { strength };
        self
    }
}

/// Where sprites draw.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum SpriteTarget {
    /// Scene color.
    #[default]
    Color,
    /// The post group's distortion buffer (post's writer API, `DISTORTION_WGSL`): the layer
    /// bends the image behind it instead of drawing light, seen only by cameras whose
    /// `PostProcess` enables distortion. The shape gives the direction: `Ring` pushes the image
    /// under its band outward (a shockwave), `Vortex` swirls it, a texture offsets it by its RG
    /// channels (0.5 = none), the other shapes shimmer it like heat; the weight is the shape ×
    /// the opacity over life × the near fade, faded against scene depth by `soft_distance`.
    Distortion {
        /// Offset at full weight, in view heights (0.01 = 1 % of the view's height), at most
        /// 0.12 × the sprite's on-screen radius for heat haze (`Glow`, `Streak`, `Smoke`) and
        /// 0.5 × for `Ring`, `Vortex` and textures: a sprite never bends the image by more than
        /// a fraction of its own size, so small, distant or top-down writers shimmer instead of
        /// shifting what they cover (an engine plume under its own haze) by their width.
        strength: f32,
    },
}

/// Analytic sprite shapes and textures.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum SpriteShape {
    /// A texture.
    Texture(SpriteTexture),
    /// A soft round glow.
    Glow {
        /// Solid core fraction.
        core: f32,
        /// Edge hardness.
        hardness: f32,
    },
    /// A capsule (pair with `Facing::VelocityStretched`).
    Streak {
        /// Solid core fraction.
        core: f32,
        /// Tail taper.
        taper: f32,
    },
    /// A ring; `focus` sharpens it toward local +X (rotation).
    Ring {
        /// Thickness.
        thickness: f32,
        /// Focus.
        focus: f32,
        /// Inner fill.
        fill: f32,
    },
    /// A noisy puff with a per-particle phase.
    Smoke {
        /// Breakup.
        breakup: f32,
        /// Hot core.
        hot_core: f32,
    },
    /// A spiral.
    Vortex {
        /// Arms.
        arms: f32,
        /// Twist.
        twist: f32,
    },
}

/// A sprite texture.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum SpriteTexture {
    /// A procedural built-in.
    Builtin(BuiltinTexture),
    /// An asset path (the asset server's root, or `source://path`): with the `assets` feature
    /// and an `AssetServer`, `ParticlesPlugin` loads the image, uploads it (sRGB; linear for a
    /// distortion layer) and swaps it into the effect as [`Self::Handle`]; the layer draws
    /// untextured until then. Without them the path is warned about once and never drawn.
    Path(String),
    /// A registered texture (not serialized).
    #[serde(skip)]
    Handle(TextureHandle),
}

/// Procedural textures generated at startup.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum BuiltinTexture {
    /// 16-frame fireball flipbook.
    Fireball16,
    /// 16-frame smoke flipbook.
    Smoke16,
    /// A sparkle.
    Sparkle,
    /// A soft dot.
    SoftDot,
}

/// Flipbook animation.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Flipbook {
    /// Frames (≤ `MAX_FLIPBOOK_FRAMES`).
    pub frames: u32,
    /// Atlas columns.
    pub columns: u32,
    /// Atlas rows.
    pub rows: u32,
    /// Frame selection.
    pub mode: FlipbookMode,
    /// Blend between frames.
    pub blend: bool,
}

impl Default for Flipbook {
    fn default() -> Self {
        Self {
            frames: 1,
            columns: 1,
            rows: 1,
            mode: FlipbookMode::OverLife { cycles: 1.0 },
            blend: false,
        }
    }
}

/// Flipbook frame selection.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum FlipbookMode {
    /// `cycles` loops over the life.
    OverLife {
        /// Loops.
        cycles: f32,
    },
    /// Frames per second.
    Fps(f32),
    /// A random frame per particle.
    Random,
    /// A random start frame, then frames per second.
    RandomStartFps(f32),
}

/// Particle blend (the equations match `BlendMode`'s, tested for parity).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum ParticleBlend {
    /// `dst + src × alpha`.
    #[default]
    Additive,
    /// Alpha blending.
    Alpha,
    /// Premultiplied alpha (alpha 0 adds light).
    Premultiplied,
}

impl ParticleBlend {
    /// The particle blend of a material blend mode (`None` for opaque modes).
    pub fn from_blend_mode(mode: BlendMode) -> Option<Self> {
        match mode {
            BlendMode::Additive => Some(Self::Additive),
            BlendMode::AlphaBlend => Some(Self::Alpha),
            BlendMode::Premultiplied => Some(Self::Premultiplied),
            _ => None,
        }
    }
}

/// Sprite orientation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum Facing {
    /// Screen-aligned, rotated in the screen plane.
    #[default]
    Camera,
    /// Stretched along the velocity.
    VelocityStretched {
        /// Seconds of velocity.
        scale: f32,
        /// Minimum stretch.
        min: f32,
        /// Maximum stretch.
        max: f32,
    },
    /// In a plane of `space` (top-down rings: +Y).
    Plane {
        /// Plane normal.
        normal: Vec3,
    },
    /// The emitter's local XZ plane at spawn.
    EmitterPlane,
}

/// Sorting of a layer's particles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum SortMode {
    /// `None` for additive, `ByEmitter` otherwise.
    #[default]
    Auto,
    /// Spawn order.
    None,
    /// Emitters back to front.
    ByEmitter,
    /// Particles back to front in every view: the layer's emitters draw as one group whose
    /// particles are sorted by view depth (ties by instance order: deterministic) — on the CPU
    /// for direct draws, with a bitonic sort on the GPU backend (groups of at most 65 536).
    ByDistance,
}
