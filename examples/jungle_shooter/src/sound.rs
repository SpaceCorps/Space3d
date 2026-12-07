//! Every sound, synthesized at start: the rifle, impacts, the machines, footsteps and a loop
//! of insects, birds and wind.

use crate::math::Rng;
use space3d::audio::{Audio, Bus, PlayParams, StaticSoundData, sound_from_samples};
use space3d::prelude::*;
use std::f32::consts::TAU;

const RATE: u32 = 32_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cue {
    Shot,
    Empty,
    Reload,
    Tick,
    Kill,
    EnemyFire,
    Blast,
    Step,
    Hurt,
    Wave,
}

/// `secs` of sound from `f(t, noise)`, kept inside -1..1.
fn render(secs: f32, seed: u64, mut f: impl FnMut(f32, f32) -> f32) -> Vec<f32> {
    let mut rng = Rng::new(seed);
    (0..(secs * RATE as f32) as usize)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            f(t, rng.range(-1.0, 1.0)).clamp(-1.0, 1.0)
        })
        .collect()
}

/// A one-pole low pass.
struct Low(f32);

impl Low {
    fn run(&mut self, x: f32, cutoff: f32) -> f32 {
        let k = 1.0 - (-TAU * cutoff / RATE as f32).exp();
        self.0 += (x - self.0) * k;
        self.0
    }
}

fn synth(cue: Cue) -> Vec<f32> {
    let mut low = Low(0.0);
    let mut phase = 0.0f32;
    // A sine whose pitch may move.
    let mut tone = move |hz: f32| {
        phase = (phase + hz / RATE as f32).fract();
        (phase * TAU).sin()
    };
    match cue {
        Cue::Shot => render(0.34, 1, |t, n| {
            let crack = n * (-t * 55.0).exp();
            let body = low.run(n, 1400.0) * (-t * 18.0).exp() * 1.6;
            let thump = tone(110.0 - 200.0 * t.min(0.3)) * (-t * 22.0).exp();
            (crack * 0.8 + body + thump * 0.9) * 0.8
        }),
        Cue::Empty => render(0.06, 2, |t, n| low.run(n, 3500.0) * (-t * 90.0).exp()),
        Cue::Reload => render(1.4, 3, |t, n| {
            let click = |at: f32| if t > at { (-(t - at) * 70.0).exp() } else { 0.0 };
            low.run(n, 2800.0) * (click(0.05) + click(0.52) * 0.8 + click(1.12) + click(1.24)) * 0.9
        }),
        Cue::Tick => render(0.05, 4, |t, _| tone(1900.0) * (-t * 90.0).exp() * 0.6),
        Cue::Kill => render(0.28, 5, |t, _| {
            tone(if t < 0.1 { 880.0 } else { 1320.0 }) * (-(t % 0.1) * 22.0).exp() * 0.5
        }),
        Cue::EnemyFire => render(0.32, 6, |t, n| {
            let sweep = tone(1100.0 * (-t * 7.0).exp() + 130.0 + 90.0 * (t * 220.0).sin());
            (sweep * 0.7 + low.run(n, 900.0) * 0.4) * (-t * 9.0).exp()
        }),
        Cue::Blast => render(1.7, 7, |t, n| {
            let rumble = low.run(n, 700.0 * (-t * 2.0).exp() + 90.0) * 3.2 * (-t * 3.0).exp();
            let sub = tone(62.0 - 22.0 * t.min(1.0)) * (-t * 3.5).exp();
            rumble + sub * 0.8 + n * (-t * 30.0).exp() * 0.5
        }),
        Cue::Step => render(0.13, 8, |t, n| {
            low.run(n, 650.0) * (-t * 38.0).exp() * 1.8 + n * (-(t - 0.02).abs() * 160.0).exp() * 0.12
        }),
        Cue::Hurt => render(0.3, 9, |t, n| {
            (tone(150.0 - 150.0 * t) + low.run(n, 500.0)) * (-t * 11.0).exp() * 0.7
        }),
        Cue::Wave => render(1.6, 10, |t, _| {
            let hz = if t < 0.35 {
                220.0
            } else if t < 0.7 {
                262.0
            } else {
                330.0
            };
            let env = (t * 8.0).min(1.0) * (-(t - 0.7).max(0.0) * 3.0).exp();
            (tone(hz) * 0.5 + (t * hz * 2.01 * TAU).sin() * 0.2) * env * 0.5
        }),
    }
}

/// Twelve seconds of jungle that loop without a seam.
fn jungle() -> Vec<f32> {
    let secs = 12.0;
    let tail = 1.0;
    let mut rng = Rng::new(77);
    // Bird calls: when, pitch, sweep, how many notes, loudness.
    let calls: Vec<(f32, f32, f32, u32, f32)> = (0..16)
        .map(|_| {
            (
                rng.range(0.2, secs - 1.0),
                rng.range(900.0, 3200.0),
                rng.range(-900.0, 1100.0),
                1 + rng.int(5),
                rng.range(0.02, 0.09),
            )
        })
        .collect();
    let mut wind = Low(0.0);
    let mut water = Low(0.0);
    let mut out = render(secs + tail, 78, |t, n| {
        let gust = 0.6 + 0.4 * (t * TAU / secs * 2.0).sin();
        let mut s = wind.run(n, 320.0) * 0.32 * gust;
        s += water.run(n, 1800.0) * 0.025;
        // Cicadas: two shimmering bands.
        let pulse = |hz: f32| (0.5 + 0.5 * (t * TAU * hz).sin()).powi(4);
        s += (t * TAU * 4300.0).sin() * pulse(31.0) * 0.022 * (0.6 + 0.4 * (t * TAU / secs * 3.0).sin());
        s += (t * TAU * 5900.0).sin() * pulse(47.0) * 0.012;
        s += (t * TAU * 2600.0).sin() * pulse(9.0) * pulse(0.75) * 0.03;
        for &(at, hz, sweep, notes, loud) in &calls {
            let u = t - at;
            if u >= 0.0 && u < notes as f32 * 0.17 {
                let v = (u % 0.17) / 0.17;
                let env = (v * std::f32::consts::PI).sin().powi(2);
                s += ((u % 0.17) * TAU * (hz + sweep * v * 0.5)).sin() * env * loud;
            }
        }
        s
    });
    // Fold the extra second into the beginning.
    let n = (secs * RATE as f32) as usize;
    let fade = out.len() - n;
    for i in 0..fade {
        let k = i as f32 / fade as f32;
        out[i] = out[i] * k + out[n + i] * (1.0 - k);
    }
    out.truncate(n);
    out
}

const CUES: [Cue; 10] = [
    Cue::Shot,
    Cue::Empty,
    Cue::Reload,
    Cue::Tick,
    Cue::Kill,
    Cue::EnemyFire,
    Cue::Blast,
    Cue::Step,
    Cue::Hurt,
    Cue::Wave,
];

pub struct Sounds {
    cues: Vec<(Cue, StaticSoundData)>,
    ambience: StaticSoundData,
    /// Where the listener is, and the direction of its right ear.
    pub ear: (Vec3, Vec3),
    rng: Rng,
}

/// The raw sounds, made off the frame.
pub fn generate() -> Sounds {
    Sounds {
        cues: CUES.iter().map(|&c| (c, sound_from_samples(RATE, &synth(c)))).collect(),
        ambience: sound_from_samples(RATE, &jungle()),
        ear: (Vec3::ZERO, Vec3::X),
        rng: Rng::new(5150),
    }
}

impl Sounds {
    pub fn start_ambience(&self, audio: &mut Audio) {
        audio.play(
            &self.ambience,
            PlayParams {
                bus: Bus::Music,
                volume: 0.85,
                looping: true,
                fade_in: Some(std::time::Duration::from_secs(2)),
                ..PlayParams::default()
            },
        );
    }

    fn start(&mut self, audio: &mut Audio, cue: Cue, volume: f32, pan: f32) {
        let pitch = f64::from(self.rng.range(0.93, 1.07));
        if let Some((_, sound)) = self.cues.iter().find(|(c, _)| *c == cue) {
            audio.play(
                sound,
                PlayParams {
                    volume,
                    pan: pan.clamp(-1.0, 1.0),
                    pitch,
                    ..PlayParams::default()
                },
            );
        }
    }

    /// At the listener (own weapon, own steps).
    pub fn play(&mut self, audio: &mut Audio, cue: Cue, volume: f32) {
        self.start(audio, cue, volume, 0.0);
    }

    /// From somewhere in the world: quieter with distance, panned by side.
    pub fn at(&mut self, audio: &mut Audio, cue: Cue, volume: f32, position: Vec3) {
        let to = position - self.ear.0;
        let distance = to.length();
        let level = volume / (1.0 + (distance / 11.0).powi(2));
        if level > 0.01 {
            let pan = to.normalize_or_zero().dot(self.ear.1) * 0.8;
            self.start(audio, cue, level, pan);
        }
    }
}
