//! The fountain show: where the jets stand and how high each one shoots at a given moment.
//! Pure functions of the simulation time, so the show is the same on every machine.

use crate::city::{LAKE, WATER};
use space3d::prelude::*;
use std::f32::consts::TAU;

/// The show repeats after this many seconds.
pub const SHOW: f32 = 48.0;

/// Which part of the fountain a jet belongs to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Group {
    /// The long arc; 0..1 along it.
    Arc(f32),
    /// One of the circles, and 0..1 around it.
    Circle(u32, f32),
    /// The high shooters in the middle.
    Centre,
}

#[derive(Clone, Copy, Debug)]
pub struct Jet {
    pub at: Vec3,
    pub group: Group,
}

/// Every nozzle of the fountain.
pub fn jets() -> Vec<Jet> {
    let mut jets = Vec::new();
    let mut add = |x: f32, z: f32, group| {
        let at = Vec3::new(LAKE.x + x, WATER, LAKE.y + z);
        jets.push(Jet { at, group });
    };
    for i in 0..44 {
        let t = i as f32 / 43.0;
        let x = (t - 0.5) * 250.0;
        add(x, -38.0 + (x / 125.0).powi(2) * 42.0, Group::Arc(t));
    }
    for (c, (x, z, r)) in [(-88.0, 28.0, 17.0), (0.0, 22.0, 24.0), (88.0, 28.0, 17.0)]
        .into_iter()
        .enumerate()
    {
        for i in 0..18 {
            let t = i as f32 / 18.0;
            let (s, k) = (t * TAU).sin_cos();
            add(x + k * r, z + s * r, Group::Circle(c as u32, t));
        }
    }
    for i in 0..5 {
        add((i as f32 - 2.0) * 5.0, 22.0, Group::Centre);
    }
    jets
}

/// 0 → 1 → 0 between `from` and `to`, with soft ends of `ease` seconds.
fn window(t: f32, from: f32, to: f32, ease: f32) -> f32 {
    let s = |x: f32| {
        let x = x.clamp(0.0, 1.0);
        x * x * (3.0 - 2.0 * x)
    };
    s((t - from) / ease) * s((to - t) / ease)
}

/// The height of a jet in metres at `time` seconds.
pub fn height(group: Group, time: f32) -> f32 {
    let t = time.rem_euclid(SHOW);
    // Four parts: a wave along the arc, the circles answering each other, everything breathing
    // together, and the finale.
    let wave = window(t, 0.0, 17.0, 2.0);
    let answer = window(t, 12.0, 28.0, 2.0);
    let together = window(t, 25.0, 38.0, 2.0);
    let finale = window(t, 36.0, 47.0, 1.2);
    let h = match group {
        Group::Arc(u) => {
            wave * (9.0 + 26.0 * (0.5 + 0.5 * (u * TAU * 2.0 - t * 1.7).sin()).powi(3))
                + answer * 6.0
                + together * (16.0 + 14.0 * (t * 1.6 + (u - 0.5).abs() * 5.0).sin())
                + finale * (34.0 + 26.0 * (1.0 - (u * 2.0 - 1.0).abs()))
        }
        Group::Circle(c, u) => {
            let turn = (0.5 + 0.5 * (t * 2.1 - c as f32 * TAU / 3.0).sin()).powi(2);
            wave * 5.0
                + answer * (6.0 + 34.0 * turn * (0.75 + 0.25 * (u * TAU * 3.0 + t * 2.0).sin()))
                + together * (22.0 - 9.0 * (t * 1.6).sin())
                + finale * 48.0
        }
        Group::Centre => {
            answer * 12.0 + together * 42.0 * (0.5 + 0.5 * (t * 0.8).sin()) + finale * (105.0 + 20.0 * (t * 1.1).sin())
        }
    };
    h.max(0.0)
}

/// The jet's lean from upright: the circles open and close like flowers, the arc sways.
pub fn lean(jet: &Jet, time: f32) -> Quat {
    let t = time.rem_euclid(SHOW);
    match jet.group {
        Group::Arc(u) => Quat::from_rotation_z(0.16 * (t * 0.9 + u * TAU).sin()),
        Group::Circle(_, u) => {
            let (s, c) = (u * TAU).sin_cos();
            // Around the axis along the circle: outward for positive angles.
            Quat::from_axis_angle(Vec3::new(s, 0.0, -c), 0.22 * (t * 0.7).sin())
        }
        Group::Centre => Quat::IDENTITY,
    }
}

/// How strong the show is right now, 0..1 (mist, glow on the water).
pub fn strength(time: f32) -> f32 {
    let sum = height(Group::Arc(0.5), time) + height(Group::Circle(1, 0.0), time) + height(Group::Centre, time);
    (sum / 130.0).min(1.0)
}

/// Fine spray drifting off the jets (units are metres).
pub const MIST: &str = r#"
ParticleEffect(
    name: "dubai/mist",
    looping: true,
    layers: [(
        name: "spray",
        spawn: (rate: 11.0, max_rate_scale: 1.0),
        shape: Box(half_extents: (95.0, 2.0, 24.0)),
        offset: (0.0, 6.0, 0.0),
        direction: Fixed((0.5, 1.0, 0.1)),
        spread: 0.5,
        speed: (1.5, 4.0),
        drag: 0.3,
        lifetime: (4.0, 6.5),
        size: (12.0, 20.0),
        size_over_life: Linear(0.6, 2.0),
        rotation: (0.0, 6.28),
        angular_velocity: (-0.1, 0.1),
        color_over_life: (keys: [(0.0, (0.95, 0.82, 0.62, 1.0)), (1.0, (0.42, 0.45, 0.55, 1.0))]),
        alpha_over_life: Keys([(0.0, 0.0), (0.2, 0.05), (0.6, 0.03), (1.0, 0.0)]),
        render: (shape: Smoke(breakup: 0.6, hot_core: 0.0), blend: Alpha, soft_distance: 6.0),
    )],
)
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::city::on_lake;

    #[test]
    fn every_jet_stands_in_the_lake() {
        let jets = jets();
        assert!(jets.len() > 90);
        for j in &jets {
            assert!(on_lake(Vec2::new(j.at.x, j.at.z)), "{j:?}");
        }
    }

    #[test]
    fn the_show_loops_without_a_jump_and_stays_below_the_real_fountains_height() {
        for j in jets() {
            let mut last = height(j.group, 0.0);
            for tick in 1..=(SHOW as u32 * 60) {
                let h = height(j.group, tick as f32 / 60.0);
                assert!((0.0..=150.0).contains(&h), "{h} m at tick {tick}");
                assert!((h - last).abs() < 3.0, "{last} → {h} m at tick {tick}");
                last = h;
            }
        }
    }

    #[test]
    fn the_mist_effect_parses() {
        let fx = space3d::particles::prelude::ParticleEffect::from_ron(MIST).expect("valid RON");
        fx.validate().expect("valid effect");
    }
}
