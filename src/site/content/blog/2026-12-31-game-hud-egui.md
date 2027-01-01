---
title: Game HUD in Rust with egui: crosshair, compass
description: Game HUD in Rust with egui: a spread crosshair, compass, health, ammo and damage direction, read from the Space3d jungle shooter example.
date: 2026-12-31
slug: game-hud-egui-in-space3d
tags: [daily, ui, egui, shooter, examples]
image: /img/blog/2026-12-31-game-hud-egui.webp
image_width: 1920
image_height: 1080
alt: Jungle shooter HUD with a compass, wave counter, score, health bar, ammo count and a reload ring over a stone gate
---

A game HUD in Rust can be drawn with the same library you use for menus. The frame above shows the one in [`jungle_shooter`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/main.rs), an example of the [Space3d](https://github.com/SpaceCorps/Space3d) engine: a compass, a crosshair inside a reload ring, health, ammunition, grenades, wave and score.

All of it is in [`hud.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/hud.rs), painted with [egui](https://github.com/emilk/egui). There are no sprite sheets or image files, only lines, circles, rectangles, text and one small mesh.

## How do I draw a game HUD with egui?

`space3d-ui` runs egui inside the engine, and the game registers its HUD with one line, `app.add_ui_system(hud::hud)`. Instead of building widgets, the play HUD takes a [`Painter`](https://docs.rs/egui/latest/egui/struct.Painter.html) on the background layer and draws shapes at exact positions:

```rust
let rect = ui.content_rect();
let p = ui.layer_painter(egui::LayerId::background());
let low = (1.0 - s.player.health / 45.0).clamp(0.0, 1.0);
vignette(&p, rect, (s.feedback.hurt * 0.8).max(low * 0.8));
```

This is [immediate mode](https://en.wikipedia.org/wiki/Immediate_mode_GUI): every frame the HUD is drawn from the current game state, so there is nothing to keep in sync. When health changes, the next frame simply paints a shorter bar. The [UI documentation](/docs/ui/) explains where egui sits in the frame, and the [egui UI post](/blog/egui-ui-rust-game-engine-compact-theme-dev-tools/) covers panels and theming.

Every position is measured from an edge or the centre of `rect`, so the layout follows the window size. In a web build a constant lifts the bottom items by 40 points, clear of the page's own button and hint.

Text has to stay readable too, because a jungle has dark shade and bright sky in the same frame. The `text` helper draws each string twice, first in black offset by 1.5 points, then in its colour:

```rust
p.text(
    at + egui::vec2(1.5, 1.5),
    anchor,
    &words,
    font.clone(),
    shade((u16::from(color.a()) * 9 / 10) as u8),
);
p.text(at, anchor, &words, font, color);
```

The shadow's alpha follows the text's alpha, so fading words do not leave a dark ghost. The compass and the health bar get a dim strip behind them for the same reason. Three colours carry the meaning: a pale ink for normal values, a mint accent for good news and a warm red for warnings. Health turns red below 35, and the ammunition count turns red at a fifth of the magazine.

![The jungle_shooter HUD while aiming at a machine over a misty stream, with the wave number in the middle](/img/blog/2026-12-31-game-hud-egui-2.webp)

## How do I make a crosshair that shows bullet spread?

The crosshair gap is computed from the weapon's real cone of fire, projected onto the screen for a vertical field of view of 68 degrees:

```rust
let gap = s.weapon.spread(moving) / (34f32.to_radians().tan()) * rect.height() * 0.5 + 3.0;
let a = (1.0 - s.weapon.aim * 1.4).max(0.0) * if s.player.sprinting { 0.25 } else { 1.0 };
```

Three short lines sit left, right and below the centre, and they spread as you fire or move. The alpha `a` removes them as you aim down the sights, where the rifle's own dot takes over, and dims them while sprinting. The cone itself is explained in the [weapon viewmodel post](/blog/fps-weapon-viewmodel-in-space3d/).

Hits add four diagonal marks around the centre. A kill draws a larger red set. While reloading, an [arc](https://en.wikipedia.org/wiki/Circular_arc) of radius 26 fills clockwise to show how far along it is.

## How do I draw a compass that shows enemies?

The compass is a strip that covers 1.25 radians to each side of where you look. Each cardinal name and each enemy is turned into an angle, then into a horizontal position:

```rust
let heading = -yaw;
let place = |angle: f32| {
    let d = (angle - heading + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
    (d.abs() < 1.25).then(|| (center.x + d / 1.25 * half, 1.0 - (d.abs() / 1.25).powi(3)))
};
```

The `rem_euclid` step wraps the difference so that north stays continuous when the angle passes a full turn. The second value fades items near the ends. Enemy directions come from [`atan2`](https://en.wikipedia.org/wiki/Atan2) of their offset from the player, and appear as red dots under the strip. How those machines move is in the [enemy AI post](/blog/enemy-ai-in-space3d/).

![The jungle_shooter HUD reloading with health down to 84, facing a flying machine among tall trees](/img/blog/2026-12-31-game-hud-egui-3.webp)

## How do I show damage direction and low health?

When you are hurt, the game records where the damage came from. The HUD converts that into a screen angle with `bearing` and draws a thick red arc on that side, 110 points from the centre. A test checks the convention: facing north, east is to the right and south is behind.

The red wash at the screen edges is a custom [`Mesh`](https://docs.rs/egui/latest/egui/struct.Mesh.html) of eight vertices. The outer four are red and the inner four are transparent, so the GPU blends a soft [vignette](https://en.wikipedia.org/wiki/Vignetting) without a texture. It appears on a hit and stays as health falls below 45. For a vignette applied to the whole picture instead, see the [lens effects post](/blog/vignette-chromatic-aberration-film-grain-rust/).

The same function handles the other screens. The mode decides whether it draws the loading card, the title, the play marks, a pause window with real buttons and a mouse speed slider, or the death card. Pressing H hides the marks of play.

## How do I run it and capture the HUD?

The UI is drawn through the renderer's overlay hook, so it appears in headless screenshots:

```bash
cargo run -p jungle_shooter --release
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=900 cargo run -p jungle_shooter --release
```

For pictures of play, a stand-in player and the example's [capture code](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/shots.rs) take frames at chosen seconds:

```bash
SPACE3D_HEADLESS=1920x1080 JUNGLE_AUTOPLAY=1 JUNGLE_PLAY_SHOTS=9 JUNGLE_SHOT_DIR=out cargo run -p jungle_shooter --release
SPACE3D_HEADLESS=1920x1080 JUNGLE_AUTOPLAY=1 JUNGLE_AIM=1 JUNGLE_PLAY_SHOTS=13,22 JUNGLE_SHOT_DIR=out-aim cargo run -p jungle_shooter --release
```

Fixed viewpoint pictures leave the HUD out on purpose. See the [testing guide](/docs/testing/) and the [headless capture post](/blog/headless-rendering-rust-render-to-png/).

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine in motion. You can [play the jungle shooter in your browser](/play/jungle_shooter/) and watch the crosshair open as you fire. The game built on the engine has its own [SpaceCorps blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### Is egui suitable for an in-game HUD?

It works for this one. Painting shapes directly gives exact placement, and the pause menu in the same file uses normal egui widgets.

### How do I stop the HUD appearing in clean screenshots?

The HUD function returns early when the camera is posed for a viewpoint picture. During play the H key turns the marks off.

### How do I test HUD math?

Pull the geometry into plain functions and test those. `bearing` has a unit test that needs no window and no GPU.

## Try it

Read [`hud.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/hud.rs) on GitHub, then the [getting started guide](/docs/getting-started/) and the [jungle shooter overview](/blog/procedural-jungle-shooter-rust-engine-overgrowth/). Add a fourth line to the crosshair and see whether you like it.
