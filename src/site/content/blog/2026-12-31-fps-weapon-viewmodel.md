---
title: FPS weapon viewmodel in Rust: recoil and aiming
description: FPS weapon viewmodel in Rust: camera parenting, sights, sway, recoil, spread and tracers, read from the Space3d jungle shooter example.
date: 2026-12-31
slug: fps-weapon-viewmodel-in-space3d
tags: [daily, shooter, camera, animation, examples]
image: /img/blog/2026-12-31-fps-weapon-viewmodel.webp
image_width: 1920
image_height: 1080
alt: First-person rifle from the jungle_shooter example held at the hip before a stepped temple among ferns and stone pillars
---

An FPS weapon viewmodel is the rifle and hands you see in front of the camera. It has to move with the player, line up with the sights and sell every shot, without getting in the way of the aim. The frame above comes from [`jungle_shooter`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/main.rs), the OVERGROWTH example of the [Space3d](https://github.com/SpaceCorps/Space3d) engine.

The whole weapon lives in one file, [`weapon.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/weapon.rs). It builds the model from code, animates it, fires the shots, draws the tracers and throws the grenades.

## How do I attach a weapon viewmodel to the camera?

Parent it. `spawn` creates one empty entity named `rifle` as a child of the camera, then hangs the visible meshes under that entity. Moving the single parent moves the gun, the gloves and the sleeves together:

```rust
let rig = ctx.world.spawn((Name("rifle".into()), moved_to(HIP), Parent(camera)));
for (mesh, material) in [
    (dark, steel),
    (green, body),
    (black, glove),
    (cloth, sleeve),
    (red, dot),
    (cyan, strip),
] {
    let mesh = ctx.resources.expect_mut::<RenderAssets>().add_mesh(mesh.finish());
    ctx.world
        .spawn((Transform::IDENTITY, Mesh3d(mesh), material, Parent(rig)));
}
```

The parts are grouped by material, not by object, so six meshes cover the receiver, barrel, sight, hands and forearms. There is no model file. Prisms with cut corners, boxes, tubes and ellipsoids make the shapes, and a noise function tints the camouflage on the sleeves. The rifle and hands use `ShadowMode::ReceiveOnly`, so shadows fall on them but they cast none into the world. The [materials documentation](/docs/graphics/materials/) covers the shading side.

## How do I line up iron sights with the screen centre?

The file keeps the position of the sight's dot in the rifle's own space, called `SIGHT`. The aimed pose is derived from it, so the two cannot drift apart:

```rust
const HIP: Vec3 = Vec3::new(0.19, -0.19, -0.40);
/// The sight's dot in the rifle's own space.
const SIGHT: Vec3 = Vec3::new(0.0, 0.083, -0.07);
/// Aiming brings the dot onto the view's axis, where the shots go.
const AIMED: Vec3 = Vec3::new(-SIGHT.x, -SIGHT.y, -0.30);
```

A value named `aim` runs from 0 at the hip to 1 down the sights, and the rifle's position is a [linear interpolation](https://en.wikipedia.org/wiki/Linear_interpolation) between `HIP` and `AIMED`. A unit test adds `AIMED` and `SIGHT` and demands that the result sits exactly on the view axis.

Aiming changes more than the pose. The main system narrows the [field of view](https://en.wikipedia.org/wiki/Field_of_view_in_video_games) by 22 degrees and slows the mouse, and the muzzle flash is drawn smaller so it does not cover the target.

![Aiming down the round sight of the jungle_shooter rifle at a machine with red eyes among the jungle plants](/img/blog/2026-12-31-fps-weapon-viewmodel-2.webp)

Sway and bob come on top of that pose. `present` runs every frame and adds small offsets to the base pose. Sway follows the mouse in the opposite direction and eases toward its target. Bob follows the walking stride, and reloading dips the gun along half a sine wave:

```rust
let k = (dt * 12.0).min(1.0);
self.sway += (-mouse.clamp_length_max(60.0) * 0.00022 - self.sway) * k;
let phase = stride * std::f32::consts::PI;
let steady = 1.0 - self.aim * 0.94;
let bob = Vec3::new(phase.sin() * 0.008, -(phase.cos().abs()) * 0.007, 0.0) * gait * steady;
```

The `steady` factor removes almost all of the motion while aiming, which keeps the dot usable. Sprinting blends in a second offset that lowers and turns the rifle, and firing is blocked for as long as you sprint. The rotation is composed from [Euler angles](https://en.wikipedia.org/wiki/Euler_angles) into a [`Quat`](https://docs.rs/glam/latest/glam/f32/struct.Quat.html). The legs that produce `gait` and `stride` are described in the [character controller post](/blog/character-controller-in-space3d/).

## How do recoil and bullet spread work?

One shot changes several independent numbers. `kick` pushes the model back and up and fades quickly. `heat` widens the cone of fire and cools over time. `climb` lifts the view itself:

```rust
s.weapon.kick = (s.weapon.kick + 0.55).min(1.0);
s.weapon.heat = (s.weapon.heat + 0.14).min(1.0);
let climb = 0.0095 * (1.0 - s.weapon.aim * 0.45);
s.weapon.climb += climb;
s.player.yaw += s.rng.range(-0.0035, 0.0035);
```

The climb settles back afterwards, but a quarter of what settles is added to the player's pitch. Long bursts therefore creep upward and have to be pulled down by hand, which is the part of [recoil](https://en.wikipedia.org/wiki/Recoil) a player can learn.

The cone starts at 0.017 radians at the hip and 0.0016 down the sights. Heat and movement widen it, both by less when aiming. The same function drives the crosshair in the [HUD post](/blog/game-hud-egui-in-space3d/), so what you see is the cone you shoot with.

## How do hitscan shots and tracers work?

A shot is a ray, known as [hitscan](https://en.wikipedia.org/wiki/Hitscan). The direction is picked inside the cone, the ray is cast against the level for up to 160 metres, then tested against the machines up to the wall it found. A hit on an eye does 2.5 damage and a body hit does 1. The [enemy AI post](/blog/enemy-ai-in-space3d/) describes what is being shot at.

The ray starts at the eye, while the flash and the [tracer](https://en.wikipedia.org/wiki/Tracer_ammunition) start at the muzzle of the animated model. That keeps the aim honest and the picture believable. Ten thin additive spears are created once and reused. Each one is stretched along the shot, at most 9 metres long, and hidden again after 0.045 seconds.

The magazine holds 30 rounds, a shot can follow every 0.095 seconds and a reload takes 1.5 seconds. Pulling the trigger on an empty magazine clicks and starts the reload. The sounds come from the [procedural audio](/blog/procedural-game-audio-in-space3d/) code, and the flashes and impacts are [particle effects](/docs/graphics/particles/).

![The jungle_shooter rifle held at the hip in front of an overgrown stepped temple, with a wave cleared message](/img/blog/2026-12-31-fps-weapon-viewmodel-3.webp)

Grenades work differently. Each one is a real entity with a position, a velocity and a fuse of 1.7 seconds. Each fixed step applies gravity and casts a short ray along the movement. On a hit it reflects the velocity off the surface and keeps 68 percent of it, or far less in water. The blast reaches 7.5 metres and only hurts what it can see, so a wall protects both the machines and you. Grenades recharge one at a time, up to four.

## How do I run it and capture the weapon?

Run the game, or save one frame without a window:

```bash
cargo run -p jungle_shooter --release
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=900 cargo run -p jungle_shooter --release
```

The pictures here use a stand-in player and the example's [capture code](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/shots.rs), which takes frames at chosen seconds. Adding `JUNGLE_AIM=1` makes the stand-in hold the sights up all the time:

```bash
SPACE3D_HEADLESS=1920x1080 JUNGLE_AUTOPLAY=1 JUNGLE_PLAY_SHOTS=13,17,22 JUNGLE_SHOT_DIR=out cargo run -p jungle_shooter --release
```

The [headless capture post](/blog/headless-rendering-rust-render-to-png/) explains the general route from engine to PNG.

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine in motion. You can also [play the jungle shooter in your browser](/play/jungle_shooter/), and follow the game built on the engine on the [SpaceCorps blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### Should a viewmodel be rendered with its own camera?

This example does not do that. The rifle is an ordinary child of the main camera, lit and shadowed like the rest of the scene and scaled to zero when it should be hidden.

### Should bullets come from the muzzle or the camera?

Here the ray leaves the eye and only the effects leave the muzzle. What the crosshair covers is then what the shot can reach, whatever the gun model is doing.

### How do I test weapon animation code?

Test the relations that must hold, such as the sight landing on the view axis. Pose numbers can be tuned freely while that test keeps passing.

## Try it

Read [`weapon.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/weapon.rs) and the [example README](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/README.md), then follow the [getting started guide](/docs/getting-started/). The [jungle shooter overview](/blog/procedural-jungle-shooter-rust-engine-overgrowth/) shows the level around the gun. Change `HIP` and see how much of the screen the rifle takes.
