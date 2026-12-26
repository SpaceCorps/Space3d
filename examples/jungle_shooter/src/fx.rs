//! Particle effects, all sized in metres: gun smoke and sparks, what a bullet throws off each
//! surface, explosions, enemy plasma, and the air itself (motes, fireflies, falling leaves,
//! mist over the stream).

use crate::collide::Surface;
use crate::terrain;
use space3d::particles::prelude::*;
use space3d::prelude::*;

const MUZZLE: &str = r#"ParticleEffect(
    name: "jungle/muzzle",
    duration: 0.04,
    light: Some((duration: 0.07, color: (1.0, 0.72, 0.38), peak: 14.0, range: 9.0, intensity: Preset(Flash))),
    layers: [
        (name: "flash", lod: false, spawn: (bursts: [(count: 2)]), lifetime: 0.05, size: (0.09, 0.17),
         rotation: (0.0, 6.283), color_over_life: (keys: [(0.0, (16.0, 9.0, 3.2, 1.0))]),
         alpha_over_life: Preset(Flash), render: (shape: Glow(core: 0.8, hardness: 0.1))),
        (name: "sparks", spawn: (bursts: [(count: (3, 6))]), direction: Fixed((0.0, 0.0, -1.0)), spread: 0.35,
         lifetime: (0.05, 0.14), speed: (6.0, 16.0), size: 0.012,
         color_over_life: (keys: [(0.0, (14.0, 8.0, 2.5, 1.0))]), alpha_over_life: Preset(Linear),
         render: (shape: Streak(core: 0.5, taper: 1.0), facing: VelocityStretched(scale: 0.02, min: 1.0, max: 10.0))),
        (name: "smoke", spawn: (bursts: [(count: 1)]), direction: Fixed((0.0, 0.2, -1.0)), spread: 0.3,
         lifetime: (0.5, 0.9), speed: (0.4, 1.0), drag: 2.0, gravity: (0.0, 0.3, 0.0), size: 0.08,
         size_over_life: Linear(1.0, 4.0), rotation: (0.0, 6.283), color_over_life: (keys: [(0.0, (0.18, 0.18, 0.17, 1.0))]),
         alpha_over_life: Preset(InOut), coverage: 0.12,
         render: (shape: Smoke(breakup: 0.6, hot_core: 0.0), blend: Premultiplied, soft_distance: 0.2)),
    ],
)"#;

/// An impact: `flash` brightness of sparks, then chips and a puff in the surface's colors.
fn impact(name: &str, sparks: u32, spark: [f32; 3], chip: [f32; 3], dust: [f32; 3]) -> String {
    format!(
        r#"ParticleEffect(
    name: "jungle/{name}",
    duration: 0.05,
    layers: [
        (name: "sparks", spawn: (bursts: [(count: {sparks})]), direction: Fixed((0.0, 0.0, -1.0)), spread: 0.9,
         lifetime: (0.12, 0.35), speed: (3.0, 11.0), drag: 3.0, gravity: (0.0, -9.0, 0.0), size: 0.016,
         color_over_life: (keys: [(0.0, ({:?}, {:?}, {:?}, 1.0))]), alpha_over_life: Preset(Linear),
         render: (shape: Streak(core: 0.5, taper: 1.0), facing: VelocityStretched(scale: 0.025, min: 1.0, max: 12.0))),
        (name: "chips", spawn: (bursts: [(count: (7, 12))]), direction: Fixed((0.0, 0.0, -1.0)), spread: 0.8,
         lifetime: (0.35, 0.8), speed: (1.5, 5.0), drag: 1.2, gravity: (0.0, -9.8, 0.0), size: (0.015, 0.045),
         aspect: 0.6, rotation: (0.0, 6.283), angular_velocity: (-9.0, 9.0),
         color_over_life: (keys: [(0.0, ({:?}, {:?}, {:?}, 1.0))]), alpha_over_life: Preset(Out),
         render: (shape: Glow(core: 1.0, hardness: 1.0), blend: Alpha)),
        (name: "dust", spawn: (bursts: [(count: 4)]), direction: Fixed((0.0, 0.0, -1.0)), spread: 0.8,
         lifetime: (0.5, 1.1), speed: (0.5, 1.8), drag: 3.0, size: 0.14, size_over_life: Linear(1.0, 3.6),
         rotation: (0.0, 6.283), color_over_life: (keys: [(0.0, ({:?}, {:?}, {:?}, 1.0))]),
         alpha_over_life: Preset(InOut), coverage: 0.35,
         render: (shape: Smoke(breakup: 0.65, hot_core: 0.0), blend: Premultiplied, soft_distance: 0.3)),
    ],
)"#,
        spark[0], spark[1], spark[2], chip[0], chip[1], chip[2], dust[0], dust[1], dust[2]
    )
}

const SPLASH: &str = r#"ParticleEffect(
    name: "jungle/splash",
    duration: 0.05,
    layers: [
        (name: "drops", spawn: (bursts: [(count: (18, 26))]), direction: Fixed((0.0, 1.0, 0.0)), spread: 0.55,
         lifetime: (0.3, 0.7), speed: (1.5, 5.0), gravity: (0.0, -9.8, 0.0), size: (0.012, 0.035),
         color_over_life: (keys: [(0.0, (0.55, 0.75, 0.7, 1.0))]), alpha_over_life: Preset(Out),
         render: (shape: Streak(core: 0.5, taper: 0.5), facing: VelocityStretched(scale: 0.03, min: 1.0, max: 6.0))),
        (name: "ripple", spawn: (bursts: [(count: 1)]), lifetime: 0.7, size: 0.25, size_over_life: Linear(1.0, 6.0),
         color_over_life: (keys: [(0.0, (0.4, 0.55, 0.5, 1.0))]), alpha_over_life: Preset(Out),
         render: (shape: Ring(thickness: 0.18, focus: 0.0, fill: 0.0), facing: EmitterPlane)),
    ],
)"#;

const BLAST: &str = r#"ParticleEffect(
    name: "jungle/blast",
    duration: 0.1,
    priority: High,
    light: Some((duration: 0.55, color: (1.0, 0.55, 0.22), peak: 260.0, range: 30.0, intensity: Preset(Flash), offset: (0.0, 1.0, 0.0))),
    layers: [
        (name: "flash", lod: false, spawn: (bursts: [(count: 1)]), lifetime: 0.14, size: 2.6,
         size_over_life: Linear(1.0, 2.4), color_over_life: (keys: [(0.0, (9.0, 7.0, 4.0, 1.0))]),
         alpha_over_life: Preset(Flash), render: (shape: Glow(core: 0.9, hardness: 0.0), soft_distance: 0.8)),
        (name: "fire", spawn: (bursts: [(count: 22)]), shape: Sphere(radius: 0.5, inner: 0.0), direction: Shape,
         lifetime: (0.35, 0.75), speed: (2.0, 7.0), drag: 3.5, gravity: (0.0, 1.5, 0.0), size: (0.6, 1.3),
         size_over_life: Linear(1.0, 2.0), rotation: (0.0, 6.283),
         color_over_life: (keys: [(0.0, (11.0, 6.0, 1.6, 1.0)), (0.45, (3.6, 1.0, 0.15, 1.0)), (1.0, (0.4, 0.07, 0.02, 1.0))]),
         alpha_over_life: Preset(Out), render: (shape: Smoke(breakup: 0.55, hot_core: 0.6), soft_distance: 0.8)),
        (name: "smoke", spawn: (bursts: [(count: 14)]), shape: Sphere(radius: 0.9, inner: 0.2), direction: Shape,
         particle_delay: (0.08, 0.25), lifetime: (1.8, 3.2), speed: (0.8, 3.0), drag: 1.6, gravity: (0.0, 0.7, 0.0),
         size: (1.0, 1.8), size_over_life: Linear(1.0, 2.6), rotation: (0.0, 6.283),
         color_over_life: (keys: [(0.0, (0.035, 0.032, 0.028, 1.0))]), alpha_over_life: Preset(InOut), coverage: 0.55,
         tinted: false, render: (shape: Smoke(breakup: 0.6, hot_core: 0.0), blend: Premultiplied, soft_distance: 1.0, order: -1)),
        (name: "embers", spawn: (bursts: [(count: 60)]), direction: Random, lifetime: (0.5, 1.5), speed: (4.0, 17.0),
         drag: 1.8, gravity: (0.0, -9.0, 0.0), size: (0.025, 0.06),
         color_over_life: (keys: [(0.0, (16.0, 9.0, 2.5, 1.0)), (1.0, (3.0, 0.6, 0.1, 1.0))]), alpha_over_life: Preset(Out),
         render: (shape: Streak(core: 0.5, taper: 1.0), facing: VelocityStretched(scale: 0.03, min: 1.0, max: 12.0))),
        (name: "dirt", spawn: (bursts: [(count: 40)]), direction: Fixed((0.0, 1.0, 0.0)), spread: 1.2,
         lifetime: (0.7, 1.6), speed: (3.0, 10.0), gravity: (0.0, -9.8, 0.0), size: (0.04, 0.12), aspect: 0.6,
         rotation: (0.0, 6.283), angular_velocity: (-8.0, 8.0), color_over_life: (keys: [(0.0, (0.07, 0.05, 0.03, 1.0))]),
         alpha_over_life: Preset(Out), tinted: false, render: (shape: Glow(core: 1.0, hardness: 1.0), blend: Alpha)),
        (name: "shock", lod: false, spawn: (bursts: [(count: 1)]), lifetime: 0.35, size: 1.0,
         size_over_life: Linear(1.0, 13.0), color_over_life: (keys: [(0.0, (2.2, 1.6, 1.0, 1.0))]),
         alpha_over_life: Preset(Out), render: (shape: Ring(thickness: 0.1, focus: 0.5, fill: 0.0))),
    ],
)"#;

const PLASMA: &str = r#"ParticleEffect(
    name: "jungle/plasma",
    duration: 1.0,
    looping: true,
    light: None,
    layers: [
        (name: "core", lod: false, space: Local, spawn: (rate: 40.0), lifetime: 0.09, size: (0.28, 0.42),
         color_over_life: (keys: [(0.0, (9.0, 1.4, 0.6, 1.0))]), alpha_over_life: Preset(Out),
         render: (shape: Glow(core: 0.85, hardness: 0.0))),
        (name: "trail", spawn: (rate: 30.0, rate_per_distance: 5.0), lifetime: (0.18, 0.32), speed: (0.1, 0.6),
         direction: Random, size: 0.13, size_over_life: Linear(1.0, 0.2),
         color_over_life: (keys: [(0.0, (5.0, 0.7, 0.4, 1.0)), (1.0, (1.5, 0.1, 0.3, 1.0))]),
         alpha_over_life: Preset(Out), render: (shape: Glow(core: 0.5, hardness: 0.0))),
    ],
)"#;

const FIREFLIES: &str = r#"ParticleEffect(
    name: "jungle/fireflies",
    duration: 6.0,
    looping: true,
    priority: Low,
    layers: [
        (name: "flies", spawn: (rate: 22.0), shape: Box(half_extents: (26.0, 2.2, 26.0)), direction: Random,
         lifetime: (4.0, 8.0), speed: (0.1, 0.5), forces: [Curl(strength: 0.6, frequency: 0.35, speed: 0.25)],
         drag: 0.6, size: (0.025, 0.05), color_over_life: (keys: [(0.0, (5.0, 7.0, 1.2, 1.0))]),
         alpha_over_life: Preset(InOut), flicker: Some((amplitude: 0.7, frequency: 2.5)),
         render: (shape: Glow(core: 0.7, hardness: 0.0))),
    ],
)"#;

const MOTES: &str = r#"ParticleEffect(
    name: "jungle/motes",
    duration: 5.0,
    looping: true,
    priority: Low,
    layers: [
        (name: "pollen", spawn: (rate: 130.0), shape: Box(half_extents: (11.0, 5.0, 11.0)), direction: Random,
         lifetime: (3.0, 6.0), speed: (0.03, 0.18), forces: [Curl(strength: 0.25, frequency: 0.5, speed: 0.2)],
         gravity: (0.03, -0.02, 0.02), drag: 0.4, size: (0.006, 0.016),
         color_over_life: (keys: [(0.0, (1.6, 1.5, 0.9, 1.0))]), alpha_over_life: Preset(InOut),
         render: (shape: Glow(core: 0.6, hardness: 0.0), near_fade: (0.3, 1.2))),
    ],
)"#;

const LEAVES: &str = r#"ParticleEffect(
    name: "jungle/leaves",
    duration: 5.0,
    looping: true,
    priority: Low,
    layers: [
        (name: "falling", spawn: (rate: 7.0), shape: Box(half_extents: (18.0, 2.0, 18.0)), offset: (0.0, 9.0, 0.0),
         direction: Fixed((0.3, -1.0, 0.15)), spread: 0.4, lifetime: (7.0, 11.0), speed: (0.6, 1.1),
         forces: [Curl(strength: 1.3, frequency: 0.3, speed: 0.3)], drag: 0.5, gravity: (0.0, -0.35, 0.0),
         size: (0.07, 0.15), aspect: 0.5, rotation: (0.0, 6.283), angular_velocity: (-3.0, 3.0),
         color_over_life: (keys: [(0.0, (0.11, 0.17, 0.03, 1.0))]),
         start_color: (a: (1.0, 1.0, 1.0, 1.0), b: (2.4, 1.5, 0.6, 1.0)),
         alpha_over_life: Keys([(0.0, 0.0), (0.1, 1.0), (0.85, 1.0), (1.0, 0.0)]),
         render: (shape: Glow(core: 1.0, hardness: 0.9), blend: Alpha, near_fade: (0.2, 0.8))),
    ],
)"#;

const MIST: &str = r#"ParticleEffect(
    name: "jungle/mist",
    duration: 8.0,
    looping: true,
    priority: Low,
    layers: [
        (name: "banks", lod: false, spawn: (rate: 1.6), shape: Box(half_extents: (7.0, 0.15, 3.0)), direction: Random,
         flatten: 1.0, lifetime: (9.0, 14.0), speed: (0.08, 0.3), size: (3.0, 5.5), size_over_life: Linear(0.8, 1.5),
         rotation: (0.0, 6.283), angular_velocity: (-0.08, 0.08),
         color_over_life: (keys: [(0.0, (0.28, 0.40, 0.33, 1.0))]), alpha_over_life: Preset(InOut), coverage: 0.14,
         render: (shape: Smoke(breakup: 0.45, hot_core: 0.0), blend: Premultiplied, soft_distance: 1.2, near_fade: (0.5, 3.0))),
    ],
)"#;

/// The registered effects.
#[derive(Clone, Copy)]
pub struct Fx {
    pub muzzle: EffectHandle,
    stone: EffectHandle,
    wood: EffectHandle,
    ground: EffectHandle,
    metal: EffectHandle,
    splash: EffectHandle,
    pub blast: EffectHandle,
    pub plasma: EffectHandle,
    fireflies: EffectHandle,
    motes: EffectHandle,
    leaves: EffectHandle,
    mist: EffectHandle,
}

impl Fx {
    pub fn register(effects: &mut ParticleEffects) -> Self {
        let mut add = |src: &str| {
            let effect = ParticleEffect::from_ron(src).expect("a built-in jungle effect parses");
            effects.add(effect).expect("a built-in jungle effect is valid")
        };
        Self {
            muzzle: add(MUZZLE),
            stone: add(&impact(
                "stone",
                8,
                [9.0, 6.0, 3.0],
                [0.16, 0.15, 0.12],
                [0.22, 0.21, 0.17],
            )),
            wood: add(&impact(
                "wood",
                3,
                [4.0, 2.0, 0.8],
                [0.22, 0.12, 0.045],
                [0.14, 0.09, 0.05],
            )),
            ground: add(&impact(
                "ground",
                1,
                [2.0, 1.2, 0.5],
                [0.07, 0.05, 0.025],
                [0.09, 0.07, 0.04],
            )),
            metal: add(&impact(
                "metal",
                26,
                [16.0, 10.0, 3.5],
                [0.2, 0.2, 0.2],
                [0.1, 0.1, 0.1],
            )),
            splash: add(SPLASH),
            blast: add(BLAST),
            plasma: add(PLASMA),
            fireflies: add(FIREFLIES),
            motes: add(MOTES),
            leaves: add(LEAVES),
            mist: add(MIST),
        }
    }

    pub fn impact(&self, surface: Surface) -> EffectHandle {
        match surface {
            Surface::Stone => self.stone,
            Surface::Wood => self.wood,
            Surface::Ground => self.ground,
            Surface::Metal => self.metal,
            Surface::Water => self.splash,
        }
    }

    /// The air of the place. Returns the emitters that travel with the viewer.
    pub fn ambience(&self, ctx: &mut SystemCtx) -> [Entity; 2] {
        for (x, z) in [(-14.0, 30.0), (16.0, -4.0), (-30.0, -6.0), (24.0, 34.0)] {
            let y = terrain::height(x, z) + 1.8;
            ctx.spawn_effect(self.fireflies, EffectSpawn::at(Vec3::new(x, y, z)).prewarm(6.0));
        }
        for i in -6..=6 {
            let x = i as f32 * 13.0;
            let at = Vec3::new(x, terrain::WATER + 0.5, terrain::stream_z(x));
            ctx.spawn_effect(self.mist, EffectSpawn::at(at).prewarm(10.0));
        }
        [
            ctx.spawn_effect(self.motes, EffectSpawn::at(Vec3::new(0.0, 3.0, 50.0)).prewarm(4.0)),
            ctx.spawn_effect(self.leaves, EffectSpawn::at(Vec3::new(0.0, 3.0, 50.0)).prewarm(8.0)),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_effect_parses_and_validates() {
        let mut effects = ParticleEffects::default();
        Fx::register(&mut effects);
    }
}
