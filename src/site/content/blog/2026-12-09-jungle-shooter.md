---
title: Rust FPS built with Claude Code: Space3d OVERGROWTH
description: Gameplay video of OVERGROWTH, a Rust first-person shooter built with Claude Code on the Space3d engine: play it in your browser and read how it works.
date: 2026-12-09
updated: 2026-12-14
updated: 2027-01-01
slug: procedural-jungle-shooter-rust-engine-overgrowth
tags: [daily, rendering, procedural, shooter, examples, claude-code]
video: /video/overgrowth-gameplay.mp4
video_name: OVERGROWTH gameplay: a Rust jungle shooter running in a browser
video_description: 73 seconds of OVERGROWTH, a first-person shooter built with Claude Code on the Space3d engine in Rust, recorded while playing it in a desktop browser.
video_poster: /video/overgrowth-gameplay-poster.webp
video_width: 1260
video_height: 628
video_duration: 73
video_date: 2026-12-14
image: /img/blog/2026-12-09-jungle-shooter.webp
image_width: 1920
image_height: 1080
alt: A sunlit stone plaza with broken pillars and a stepped temple at the end, a tall overgrown tower behind it, shafts of sunlight through jungle haze, rendered by the Space3d jungle_shooter example
---

The video above is a procedural jungle shooter written in Rust, built with [Claude Code](/claude-code.html) on the [Space3d](https://github.com/SpaceCorps/Space3d) engine and recorded while playing it in a browser. [Play it here](/play/jungle_shooter/) with a mouse and keyboard.

A procedural jungle shooter is a good stress test for a Rust game engine, because it needs almost every feature at once: terrain, tens of thousands of plants, custom shaders, volumetric light, particles, sound and enemies. `jungle_shooter`, called OVERGROWTH, is Space3d's own example of that. It is a first-person shooter in a jungle that has swallowed a city, with trees of 50 m, overgrown towers up to 120 m and a stepped temple, and almost nothing in it comes from a file. This post covers how it was built with Claude Code and how to try it, how the world is generated, how sixteen thousand plants stay cheap, how the light shafts are a custom render node, what the enemies do, and how to produce the pictures yourself.

## How was it built with Claude Code?

In one shot, as the engine's author put it when [posting the video on LinkedIn](https://www.linkedin.com/feed/update/urn:li:activity:7536144064224583680/): "I one-shotted a Rust cross-platform first-person shooter game and ran it in my browser." The point of the post was what Claude can do when it has the right tools.

The repository shows what that looked like. The game arrived in [pull request #111](https://github.com/SpaceCorps/Space3d/pull/111): seven commits and about 8,400 added lines across the example, a small `ShaderGlobals` resource in the renderer and the site's play page. The first draft commit says it was not yet compiled; the next one is what the first builds and runs showed. So one-shot does not mean written correctly on the first try. It means the agent could compile, test, run the game headless, look at its own screenshots and fix what it saw. Playing the web build then turned up problems that screenshots do not show, fixed in two follow-ups: a loading screen and raw mouse movement ([#113](https://github.com/SpaceCorps/Space3d/pull/113)), then smoother stairs and camera jumps in the browser ([#114](https://github.com/SpaceCorps/Space3d/pull/114)).

The tools that make this work are part of the engine: deterministic fixed ticks, simulated input, [headless rendering](/blog/headless-rendering-rust-render-to-png/) and golden screenshots. The [Claude Code setup page](/claude-code.html) has the plugin, the skill and the `AGENTS.md` template, and the [testing guide](/docs/testing/) explains the loop.

## How do you try it?

- **In a browser:** open [/play/jungle_shooter/](/play/jungle_shooter/) and click to deploy. It needs WebGPU or WebGL2, a mouse and a keyboard.
- **On your machine:** clone the [source on GitHub](https://github.com/SpaceCorps/Space3d) (Apache-2.0) and run `cargo run -p jungle_shooter --release`. The [getting started guide](/docs/getting-started/) lists what to install.
- **Your own game:** install the CLI with `cargo install --git https://github.com/SpaceCorps/Space3d space3d-cli`, run `space3d new`, and describe the game to Claude Code.

## What is generated, and what is not?

Everything except one set of textures. Terrain, plants, ruins, textures, sky and sounds are generated at start-up, in the background. The only files used are three concrete textures from the `city_demo` example, a CC0 scan of Brushed Concrete 04 from [Poly Haven](https://polyhaven.com) by Amal Kumar, embedded with `include_bytes!`, with moss, stains and tint added in code. The licence record is in the [example's ASSETS.md](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/ASSETS.md).

The ground is one height function, `terrain.rs`, used for meshes, planting and collisions: rolling forest floor, a plaza at the temple, a stream and a rim of hills, with the play area limited to a 104 m radius. The ruins module builds a temple of seven tiers, five towers the forest has half swallowed, a plaza with pillars, a bridge over the stream and the supplies at the landing site. Bark, leaf litter, stone, water ripples and cut-out leaves are painted in code in `textures.rs`. Generation runs off the frame on the compute pool, as the [async loading post](/blog/async-asset-loading-rust-game-engine/) describes, so a window or a loading card can stay alive meanwhile.

## How do sixteen thousand plants stay cheap?

Instancing, with a grid. Every plant is a handful of meshes built once; the forest is instances of them, placed by jittered grids that keep out of the plaza, the stream, the ruins and each other's trunks. At the High tier the run logged `16559 plants, 3693 solids`. The instances are then grouped into 56 m cells, with one static `InstanceBuffer` per cell and one `InstancedMesh` entity per part, so each cell is culled on its own:

```rust
for list in cells.into_values() {
    let buffer = ctx
        .resources
        .expect_mut::<InstanceBuffers>()
        .insert(InstanceBuffer::from_vec(list, BufferUsage::Static));
    for (mesh, material) in &parts {
        ctx.world.spawn((
            Name(kind.name.into()),
            InstancedMesh {
                mesh: *mesh,
                material: material.clone(),
                instances: buffer,
            },
        ));
    }
}
```

That is the same mechanism the [million cubes post](/blog/instancing-million-cubes-rust-wgpu/) pushes to its limit, used here with many small buffers instead of one large one. The source is [`src/examples/jungle_shooter/src/world.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/world.rs) and [`flora.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/flora.rs).

![A forest floor of leaf litter in dappled sunlight beside a mossy boulder, with a tree trunk, ferns and a stone arch in the haze, rendered by the Space3d jungle_shooter example at the stream viewpoint](/img/blog/2026-12-09-jungle-shooter-2.webp)

## How do the leaves move and glow?

With a vertex hook and a fragment hook written in WGSL, wired into the engine's forward shader. The wind sway is worked out from where a vertex sits in its plant, so the farther from the root, the more it bends, with slow gusts rolling across the forest. The fragment hook adds a warm scatter when you look toward the sun through a leaf. The shader reads the game's clock from `view.globals`, which the game writes each frame into the `ShaderGlobals` resource:

```rust
let steps = game.quality.map_or(0.0, |q| scale_of(q).3);
let globals = Vec4::new(game.time, knob("JUNGLE_WIND", 1.0), knob("JUNGLE_SHAFTS", 1.0), steps);
ctx.resources.insert(ShaderGlobals(globals));
```

The components are seconds, wind strength, strength of the light shafts and steps per ray. The [PBR post](/blog/pbr-materials-shadows-rust-game-engine/) covers the stock material system these hooks extend.

## How are the light shafts made?

By a custom render node that marches every pixel's ray through the humid air and, at each step, asks the sun's shadow map whether the light gets there. Beyond the shadow map's reach a procedural canopy, with gaps 32 m up, takes over. The node is registered once, in the transparent phase at slot 50, reading scene depth, and adds its light with additive blending:

```rust
if let Some(nodes) = ctx.resources.get_mut::<RenderNodes>() {
    nodes.insert("jungle/shafts", volumetric::Shafts::default());
}
```

It is a larger sibling of the depth-tint node in the [custom render nodes post](/blog/custom-render-nodes-rust-wgpu-depth-tint/), and it is the reason the plaza picture shows beams across the pillars. The march length depends on the quality tier: 0 steps at Low (no shafts), 20 at Medium, 36 at High and 56 at Ultra. The same function also sets plant density (0.35, 0.65, 1.0 and 1.15), so the tiers described in the [quality tiers post](/blog/graphics-quality-tiers-rust-low-medium-high-ultra/) change what the jungle contains, not only how it is drawn. `Q` cycles the tier in the game, `SPACE3D_QUALITY=low|medium|high|ultra` forces one, and changing tier while playing keeps the plants and textures of the start.

![Looking up through the jungle canopy from the forest floor in the Space3d jungle_shooter example: a large green leaf, palm fronds, tall tree trunks and the concrete frame of a tower against a bright sky](/img/blog/2026-12-09-jungle-shooter-4.webp)

## What do the enemies and the weapon do?

Two machine species guard the place. Sentinels hover and shoot; stalkers, from wave 2, are four-legged and walk you down and bite. An enemy's eye swells just before it fires (0.55 s of warning in the code) and shots to the eye do 2.5 times the damage. Bolts fly at 27 m/s. The rifle holds a magazine of 30 rounds, fires every 0.095 s and reloads in 1.5 s, and you start with 4 grenades, thrown one at a time. Health comes back after five seconds without a hit. Controls are `WASD`, `Shift` to sprint, `C` or left `Ctrl` to crouch, `Space` to jump, the mouse to fire and aim, `R` to reload, `G` for a grenade and `Esc` to pause.

All sound is synthesized at start-up, at 32 kHz: the rifle, impacts, machines, footsteps and a loop of insects, birds and wind. That keeps the example asset-free, at the cost of a few seconds of generation, and it uses the engine's `space3d::audio` crate.

## How do you take pictures without a player?

The example has its own capture modes, listed in its README. `JUNGLE_SHOTS=all` places the camera at eight named viewpoints (spawn, plaza, temple, stream, jungle, tower, up, above), lets each settle and writes a PNG, then exits; `JUNGLE_PLAY_SHOTS=5,12,20` takes the player's own view at those seconds; `JUNGLE_AUTOPLAY=1` lets a stand-in player fight and `JUNGLE_REPORT=1` prints frame rate, GPU time and draw calls. Every picture in this post came from the first mode:

```text
cargo run -p jungle_shooter --release
JUNGLE_SHOTS=all JUNGLE_SHOT_DIR=shots SPACE3D_QUALITY=high SPACE3D_HEADLESS=1920x1080 \
  cargo run -p jungle_shooter --release
```

The run ended with `gpu errors: 0`. The example also has a test, `the_jungle_renders_and_plays_headless`: at Medium it waits for the level, renders a 480 by 270 frame, checks there are no GPU errors and enough lit pixels, then lets the stand-in player fight until the first wave is under way and something is shot down. That is the [golden-screenshot and determinism approach](/blog/deterministic-simulation-and-golden-screenshot-tests/) applied to a game.

![The tops of the jungle seen from above, with the steel frames of tall overgrown towers rising out of a green canopy, in the Space3d jungle_shooter example](/img/blog/2026-12-09-jungle-shooter-3.webp)

## How can a coding agent check what it rendered?

1. Run the command above on a clean checkout with `JUNGLE_SHOT_DIR=before`. Keep the GPU, resolution, quality and camera list fixed.
2. Ask the agent to change just one visible detail, such as the glow on the leaves. Capture the eight views again with `JUNGLE_SHOT_DIR=after`.
3. Compare matching views side by side. Zoom in on the leaves in the jungle view, then check the tower view for unintended changes to the sky or terrain. Have the agent name the files it inspected and describe any differences.
4. Undo the trial change and capture again. If the scene varies between identical runs, isolate that movement before setting a pixel tolerance.

These PNGs are for inspection. For an automated pass or fail, run the [sample game's golden screenshot test](/docs/testing/#golden-screenshots) and use the same pattern for a fixed scene in your game. Review the diff before replacing a reference image.

## Does it run in a browser?

Yes, from the site's [examples page](/examples.html), with a mouse and keyboard. On the web the `C` key alone crouches, and growing the jungle holds the page still for a few seconds because there are no threads, so the game shows a card first. The [wasm post](/blog/rust-game-in-the-browser-wasm-webgpu-webgl2/) explains the web build, and the engine falls back to Low on WebGL2.

## Where else is Space3d used?

[SpaceCorps](https://spacecorps.tech), the company behind the engine, builds its [space MMO](https://play.spacecorps.tech) on Space3d; its [how to play guide](https://play.spacecorps.tech/blog/2026-12-14-how-to-play/) is the place to start. The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine at work. For the lighting idea, [volumetric lighting on Wikipedia](https://en.wikipedia.org/wiki/Volumetric_lighting) covers light shafts, and the [WGSL specification](https://www.w3.org/TR/WGSL/) is the shader language the hooks are written in. The [SpaceCorps game blog](https://play.spacecorps.tech/blog/) follows the game.

## Questions developers ask

### Can I use the jungle code in my own game?

It is open source, so read it and take what you need: the plant placement, the shader hooks and the light shaft node are separate modules. Check the licence file in the repository and the asset record for the concrete textures.

### How many plants can the engine draw?

At High this example drew 16,559 instanced plants in per-cell buffers, plus meshes for ruins. For the engine's upper range see the one million cubes post; the numbers depend on the GPU and the meshes.

### Why generate everything instead of loading assets?

It keeps the repository small and makes every tier's density, texture size and sky resolution a parameter. The trade-off is start-up time, which is why generation runs off the frame.

## Try it

Space3d is open source. Read [`jungle_shooter`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/main.rs), the [graphics guide](/docs/graphics/) and the [performance guide](/docs/performance/), see [wgpu](https://wgpu.rs) for the renderer, and open an issue on [GitHub](https://github.com/SpaceCorps/Space3d) if the jungle looks different on your GPU.
