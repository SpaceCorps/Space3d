---
title: Procedural game audio in Rust: synthesize every sound
description: How the Space3d jungle_shooter example synthesizes every sound at start-up: 32 kHz cues, a seamless 12 s ambience, kira buses, pitch variation and distance panning.
date: 2026-12-19
slug: procedural-game-audio-in-space3d
tags: [daily, audio, procedural, jungle, examples]
image: /img/blog/2026-12-19-procedural-game-audio.webp
image_width: 1920
image_height: 1080
alt: A sunlit jungle clearing with a stream bank, fallen leaves, a mossy boulder, tree trunks and a ruined stone beam in the mist
---

Procedural game audio in Rust means the sounds are not files: they are arrays of samples computed by code. The picture above is a frame of the jungle from [`jungle_shooter`](https://github.com/SpaceCorps/Space3d/tree/main/src/examples/jungle_shooter), Space3d's own first-person example, rendered headless by the engine. Everything you would hear in that clearing, the wind, the insects, the birds and the rifle, is synthesized when the game starts.

This post covers how [`sound.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/sound.rs) builds a cue, how it makes a 12-second loop with no seam, how the sounds reach the speakers through the engine's [`space3d-audio` crate](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-audio/src/lib.rs), and how it fakes distance and direction. Every fact is from that source.

## Why synthesize sounds at all?

In this example the whole world is generated at start-up, and sound is part of it. The [jungle shooter post](/blog/procedural-jungle-shooter-rust-engine-overgrowth/) says it keeps the example asset-free at the cost of a few seconds of generation. That cost is hidden: `sound::generate()` runs inside `spawn_compute`, together with the world generation, so the frame loop keeps drawing while the samples are computed.

There is no claim here that synthesis beats recorded audio. For an example that must ship with no downloads and no licences to track, it is the simplest way to have sound at all, and it makes a good small demonstration of the audio API.

## How is one cue built?

Every cue is a function of time and noise. The helper `render(secs, seed, f)` calls `f(t, noise)` once per sample at a rate of 32,000 Hz, clamps the result to the range minus one to one, and feeds it a seeded random generator so the same cue is identical on every run. A one-pole low-pass filter called `Low` and a sine `tone` closure whose pitch may move are the only other tools. The rifle shot, copied from the source:

```rust
Cue::Shot => render(0.34, 1, |t, n| {
    let crack = n * (-t * 55.0).exp();
    let body = low.run(n, 1400.0) * (-t * 18.0).exp() * 1.6;
    let thump = tone(110.0 - 200.0 * t.min(0.3)) * (-t * 22.0).exp();
    (crack * 0.8 + body + thump * 0.9) * 0.8
}),
```

Three layers add up over 0.34 seconds. The crack is raw noise with a fast exponential decay, the body is noise low-passed at 1,400 Hz with a slower decay, and the thump is a sine that drops in pitch from 110 Hz. The other nine cues in the `Cue` enum, empty click, reload, tick, kill, enemy fire, blast, step, hurt and wave, use the same pieces with other envelopes. The reload is four decaying clicks at fixed times and the wave cue steps through three pitches, 220, 262 and 330 Hz.

![A dense jungle view with tree trunks, broad leaves in the foreground and mist between the trees](/img/blog/2026-12-19-procedural-game-audio-2.webp)

## How do you make a loop with no seam?

The ambience is `jungle()`, twelve seconds of wind, insects, water and birds. Wind is noise low-passed at 320 Hz with a slow gust, water is noise at 1,800 Hz kept very quiet, and the cicadas are sine bands at 4,300, 5,900 and 2,600 Hz whose loudness pulses. Sixteen bird calls are scattered at random times in the clip, each with a pitch, a sweep, one to five notes and a loudness, drawn from a seeded generator.

The trick for the loop is in the last lines. The function renders one extra second past the twelve, then folds that tail into the beginning with a crossfade:

```rust
let n = (secs * RATE as f32) as usize;
let fade = out.len() - n;
for i in 0..fade {
    let k = i as f32 / fade as f32;
    out[i] = out[i] * k + out[n + i] * (1.0 - k);
}
out.truncate(n);
```

At the start of the clip the first sample fades in from what the clip's own ending would have played, so when playback wraps from the last sample to the first there is no jump.

## How do the samples reach the speakers?

Each sample array becomes a sound with `sound_from_samples(RATE, &samples)`, which returns a kira `StaticSoundData`. The engine's audio crate is built on [kira](https://docs.rs/kira). The crate documentation lists what it adds: master, music and sfx buses, fades, and spatial emitters synced from the ECS. The ambience starts once, when the level is deployed:

```rust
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
```

It plays on the music bus, loops, and fades in over two seconds. `PlayParams` also carries `volume`, `pan` from minus one to one and `pitch`, where 1 is normal and 2 is an octave up. Because buses have their own volumes, a settings screen can lower the music without touching the weapon.

## How do the sounds get distance and direction?

The example does not use `AudioEmitter` components. Its `Sounds::at` method computes the mix by hand, and it is short enough to read in full:

```rust
let to = position - self.ear.0;
let distance = to.length();
let level = volume / (1.0 + (distance / 11.0).powi(2));
if level > 0.01 {
    let pan = to.normalize_or_zero().dot(self.ear.1) * 0.8;
    self.start(audio, cue, level, pan);
}
```

The level falls with the square of the distance over 11 units, a sound below 0.01 is not started at all, and the pan is the dot product of the direction to the sound with the listener's right ear vector, scaled by 0.8. Every shot also gets a random pitch between 0.93 and 1.07, so ten rifle shots in a row do not sound like one sample repeated.

For scenes where you would rather let the engine do it, the crate has `AudioListener` and `AudioEmitter` components and a `spatial_mix` function; its `EmitterSettings` default to full volume within 1 unit and silence at 100 units. Read the [performance guide](/docs/performance/) for why work like generation belongs off the frame, and the [testing guide](/docs/testing/) for how the engine's headless modes are used.

## What happens without a sound card?

The crate's rule is that with no output device, `Audio` falls back to a disabled mode where every call is a cheap no-op and one warning is logged. `SPACE3D_AUDIO=off` forces it and `SPACE3D_AUDIO=mock` uses a deviceless kira backend. That is why the capture commands below, which run on a machine with no speakers, still work: the daily pipeline sets `SPACE3D_AUDIO=off`. In a browser, sound starts with the first click, key or touch, because browsers allow none before it.

## Run it and capture the frame

```bash
cargo run -p jungle_shooter --release
SPACE3D_HEADLESS=1920x1080 SPACE3D_AUDIO=off JUNGLE_SHOTS=stream,jungle,temple JUNGLE_SHOT_DIR=shots cargo run -p jungle_shooter --release
```

The first command plays the game. The second places the camera at the named viewpoints, writes a PNG for each into `shots/` and exits; the three images in this post are those views. The [headless rendering post](/blog/headless-rendering-rust-render-to-png/) explains the capture modes, and the [async loading post](/blog/async-asset-loading-rust-game-engine/) the background tasks that keep generation off the frame.

![A mossy stone pyramid with a glowing top in a jungle, overgrown pillars in front and a ruined tower behind](/img/blog/2026-12-19-procedural-game-audio-3.webp)

## Watch it

[Lessons Learned from a Decade of Audio Programming](https://www.youtube.com/watch?v=Vjm--AqG04Y) is a GDC talk on the engineering side of game audio. The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine running, and the game it grew out of is on the [SpaceCorps blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### Can I use sound files instead?

Yes. The crate's `Audio` plays `StaticSoundData` or encoded bytes, so a file and a synthesized array are played the same way.

### How big is the generated audio?

The ambience is 12 seconds at 32,000 samples per second, 384,000 `f32` samples, about 1.5 MB in memory before kira takes it. The cues are shorter than two seconds each.

### Does it work on the web?

The crate has a web module for the browser, and sound begins with the first user gesture. See the [platforms guide](/docs/platforms/).

## Try it

The source is in the [Space3d repository](https://github.com/SpaceCorps/Space3d). Start with the [getting started guide](/docs/getting-started/) and the [documentation index](/docs/).
