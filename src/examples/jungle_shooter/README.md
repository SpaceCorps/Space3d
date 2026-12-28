# OVERGROWTH (`jungle_shooter`)

A first-person shooter in a jungle that has swallowed a city: trees of 50 m, overgrown towers up
to 120 m, a stepped temple, and the machines that still guard them.

```
cargo run -p jungle_shooter --release
```

It also runs in a browser, from the site's examples page (mouse and keyboard needed). There `C`
alone crouches, and growing the jungle holds the page still for a few seconds.

Terrain, plants, ruins, sky and sounds are generated at start-up. The materials combine
[scanned surfaces](ASSETS.md) with procedural leaves, masonry and ripples.

## Testing the world

Run `cargo test -p jungle-world` to iterate on movement, line of sight, ray hits
and the stream bed. The [world library](../jungle-world/src/lib.rs) uses only
`glam`. Terrain meshes, plants and player movement all use its height function.
The game adds obstacles as it builds the level and owns drawing and sound.
Run `cargo test -p jungle-world -p jungle_shooter` to test both layers together.

## Playing

Fight the waves. Sentinels hover and shoot; stalkers (from wave 2) walk you down and bite. An
enemy's eye swells just before it fires, and shots to the eye do 2.5x damage. Health comes back
after five seconds without a hit, grenades one at a time.

| input | does |
|---|---|
| `W` `A` `S` `D` | move |
| `Shift` | sprint |
| `C` / left `Ctrl` | crouch |
| `Space` | jump |
| left / right mouse | fire / aim |
| `R` | reload (after death: deploy again) |
| `G` | grenade |
| `Q` | next graphics tier |
| `H` | hide the marks of play |
| `Esc` | pause (graphics tier, mouse speed, restart) |

The temple's stair and the outside stairs of the two nearest towers can be climbed.

## What it shows off

- **Instanced vegetation**: scanned and modeled ferns, shrubs, calatheas and grass, in per-square instance
  buffers, so each square is culled on its own.
- **Custom shaders**: wind, leaves lit from behind, mossy ground, flowing water.
- **Volumetric light shafts**: a render node that marches each pixel's ray against the sun's
  shadow map (`src/volumetric.rs`).
- **The post stack**: AgX, bloom, height fog, SSAO, screen-space reflections, ray-traced
  reflections where the device has ray queries, colour grading.
- **Particles**: muzzle flash, impacts by surface, explosions, fireflies, falling leaves, mist.
- **No assets for sound**: shots, blasts, footsteps and the jungle itself are synthesized.

The wind and light shafts use `ShaderGlobals`, a small engine resource that reaches shaders as
`view.globals`.

## Quality

The tier is chosen for the device; `SPACE3D_QUALITY=low|medium|high|ultra` forces it. Besides the
renderer's own settings it sets the plant density, texture size, sky resolution and the steps of
the light shafts. Changing tier while playing keeps the plants and textures of the start.

## Without a player

Native only. With `SPACE3D_HEADLESS=1920x1080` no window opens.

| variable | does |
|---|---|
| `JUNGLE_SHOTS=all` or `spawn,temple,…` | pictures from fixed viewpoints, then exit |
| `JUNGLE_AUTOPLAY=1` | a stand-in player fights (it cannot die) |
| `JUNGLE_AIM=1` | the stand-in player keeps the sights up |
| `JUNGLE_PLAY_SHOTS=5,12,20` | pictures of the player's view at those seconds, then exit |
| `JUNGLE_SHOT_DIR=dir` | where the pictures go |
| `JUNGLE_REPORT=1` | frame rate, GPU time and draw calls every two seconds |

The look can be tuned the same way: `JUNGLE_SUN`, `JUNGLE_EXPOSURE`, `JUNGLE_FOG`,
`JUNGLE_SHAFTS`, `JUNGLE_WIND`, `JUNGLE_BLOOM`, `JUNGLE_RT=0` and others in `src/world.rs`.
