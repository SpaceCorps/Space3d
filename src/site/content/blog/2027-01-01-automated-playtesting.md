---
title: Automated playtesting in Rust: an FPS bot
description: Automated playtesting in Rust: a small FPS bot fights a wave, takes screenshots on a timer and backs a headless test in the Space3d jungle shooter.
date: 2027-01-01
slug: automated-playtesting-in-space3d
tags: [daily, testing, headless, shooter, examples]
image: /img/blog/2027-01-01-automated-playtesting.webp
image_width: 1920
image_height: 1080
alt: First-person view of the Space3d jungle shooter with the bot facing two flying machines in front of the temple
---

Automated playtesting in Rust does not have to start with a clever agent. The frame above was taken while a short bot played [`jungle_shooter`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/README.md), an example of the [Space3d](https://github.com/SpaceCorps/Space3d) engine: it is facing two flying machines, with no person at the keyboard.

The bot is one function in [`autoplay.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/autoplay.rs). It is used to take pictures of real play and to check that a fight actually happens. This post shows how it plugs into the game and what it can and cannot tell you.

## How do I make a bot play my game?

Have the bot produce the same input data as the keyboard and mouse. The game keeps an `Intent` struct holding movement, fire, aim, reload and grenade. A human fills it from input events. With autoplay on, the fixed step lets the bot fill it instead:

```rust
if s.autoplay {
    autoplay::drive(&mut s, &level, time, dt);
}
let intent = s.intent;
let steps = s.player.step(dt, &intent, &level.solids);
```

Everything after that line is the normal game. The bot walks through the same collision code, fires the same weapon and is attacked by the same enemies. In [`main.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/main.rs), autoplay also skips the title screen, leaves the pointer free and does not pause when the window loses focus.

## How does the bot choose a target?

It takes the nearest enemy that is closer than 55 m and visible. Visibility is a [line of sight](https://en.wikipedia.org/wiki/Line_of_sight) test against the level, so it cannot shoot through a wall:

```rust
let target = s
    .horde
    .enemies
    .iter()
    .map(|e| (e.eye(), e.position.distance(eye)))
    .filter(|&(at, d)| d < 55.0 && level.solids.sees(eye, at))
    .min_by(|a, b| a.1.total_cmp(&b.1));
```

The direction to the target becomes a yaw and a pitch with [`atan2`](https://en.wikipedia.org/wiki/Atan2) and an arc sine. The view does not snap there. It closes a share of the remaining angle each step, and the trigger is pulled only when both angles are within 0.05 radians. Beyond 18 m it aims down the sights. While fighting it strafes with a sine wave, and now and then throws a grenade at a target between 9 m and 24 m.

With no target it looks toward the temple, walks back to a post in the plaza and reloads if the magazine holds fewer than 20 rounds.

![The bot looking down the rifle sights along a jungle path as the first wave begins](/img/blog/2027-01-01-automated-playtesting-2.webp)

A picture run that ends on the death screen is useless. When autoplay is on, damage still applies, but health is held at a floor of 35. Enemies keep attacking and the hurt effects still show. The price is clear: this bot cannot tell you whether the game is too hard. It answers narrower questions, such as whether a wave arrives, whether things can be shot down and whether rendering survives the fight.

The enemy behaviour it fights is a small state machine, covered in the [enemy AI post](/blog/enemy-ai-in-space3d/). The aiming also subtracts the rifle's climb from the pitch, which links to the recoil in the [weapon viewmodel post](/blog/fps-weapon-viewmodel-in-space3d/).

## How does automated playtesting take screenshots?

[`shots.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/shots.rs) reads [environment variables](https://doc.rust-lang.org/std/env/fn.var.html). `JUNGLE_PLAY_SHOTS` is a list of seconds counted from when the level stands. When one is due, the code asks the renderer for a capture, polls it on later frames, writes a PNG and moves to the next. After the last it prints the GPU error count and exits.

```bash
SPACE3D_HEADLESS=1920x1080 JUNGLE_AUTOPLAY=1 JUNGLE_PLAY_SHOTS=5,20,45 JUNGLE_SHOT_DIR=out cargo run -p jungle_shooter --release
```

That is the command behind the three pictures in this post. `JUNGLE_AIM=1` keeps the sights up, and `JUNGLE_REPORT=1` prints frame rate, GPU time and draw calls every two seconds. Headless rendering itself is described in the [render to PNG post](/blog/headless-rendering-rust-render-to-png/). The marks you see on screen come from the [HUD](/blog/game-hud-egui-in-space3d/).

![A bone-white crawling machine right in front of the rifle, with sparks flying and the health bar low](/img/blog/2027-01-01-automated-playtesting-3.webp)

## How do I run automated playtesting in a headless test?

The same bot backs a test in `main.rs` called `the_jungle_renders_and_plays_headless`. It builds a headless app, waits for the level to arrive and renders a frame. It checks for shader and GPU errors and for enough lit pixels. Then it turns autoplay on and steps the game until something is shot down:

```rust
for _ in 0..40 {
    app.step_ticks(60);
    if app.resources.expect::<Session>().kills > 0 {
        break;
    }
}
let s = app.resources.expect::<Session>();
assert!(s.horde.wave >= 1, "a wave came");
assert!(s.kills > 0, "something was shot down");
```

This is a [smoke test](https://en.wikipedia.org/wiki/Smoke_testing_(software)): broad and shallow, and good at catching a level that no longer loads or a weapon that no longer hits. It skips itself when there is no GPU adapter, so check the log on [CI](https://en.wikipedia.org/wiki/Continuous_integration) before counting it as run. Run it with:

```bash
cargo test -p jungle_shooter --release
```

For exact checks of positions and golden images, see the [testing guide](/docs/testing/) and the [deterministic tests post](/blog/deterministic-simulation-and-golden-screenshot-tests/). Rust's own [testing chapter](https://doc.rust-lang.org/book/ch11-00-testing.html) covers the basics.

To run the game itself, or capture a single frame:

```bash
cargo run -p jungle_shooter --release
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=900 cargo run -p jungle_shooter --release
```

Without `JUNGLE_AUTOPLAY=1` you play yourself: move with W, A, S and D, fire with the left mouse button and throw a grenade with G.

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine in motion. You can [play the jungle shooter in your browser](/play/jungle_shooter/) and compare your aim with the bot's. The game built on the engine has its own [SpaceCorps blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### Do I need machine learning for automated playtesting?

Not for checks like these. A few rules that find a target and press fire are enough to exercise movement, weapons, enemies and rendering.

### Should a test bot read the game state directly?

This one does: it reads enemy positions. That keeps it short. It still respects line of sight, so walls matter to it.

### Can a bot judge whether a level is fun?

No. It shows that the systems run together. People still have to play it.

## Try it

Read [`autoplay.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/autoplay.rs) on GitHub, then the [getting started guide](/docs/getting-started/) and the [jungle shooter overview](/blog/procedural-jungle-shooter-rust-engine-overgrowth/). Change the post the bot walks to and watch where the fight moves.
