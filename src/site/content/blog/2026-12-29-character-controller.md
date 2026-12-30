---
title: Character controller in Rust: walk, jump, climb
description: Character controller in Rust: walking, wall sliding, stairs, crouching and jumping, read from the Space3d jungle shooter example.
date: 2026-12-29
slug: character-controller-in-space3d
tags: [daily, physics, collision, shooter, examples]
image: /img/blog/2026-12-29-character-controller.webp
image_width: 1920
image_height: 1080
alt: First-person view of the jungle_shooter example: a rifle, glowing mushrooms and a ruined stone gate ahead on the jungle trail
---

A character controller in Rust does not have to be a rigid body pushed around by forces. The frame above is the first-person view of [`jungle_shooter`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/main.rs), the OVERGROWTH example of the [Space3d](https://github.com/SpaceCorps/Space3d) engine, and the legs under that camera are a few hundred lines of plain arithmetic.

Two files carry it. [`player.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/player.rs) holds speed, jumping, crouching and the camera. [`collide.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle-world/src/collide.rs) answers three questions about the world: where can I stand, what blocks me and what is above my head.

## How do I write a character controller in Rust?

The controller here is kinematic: it moves the body itself and asks the world to correct the result. It does not hand the player to a physics solver. If you want bodies that bounce and stack, the [Rapier playground post](/blog/physics-engine-rust-rapier-playground/) covers that side of the engine.

The player is a point at the feet, a radius of 0.36 metres and a height of 1.82 metres standing or 1.15 crouched. Walking runs at 4.9 metres per second, sprinting at 7.8, aiming at 3.0 and crouching at 2.4. Wading through the stream multiplies the speed by 0.62.

Velocity does not jump to the wanted value. It eases toward it with a grip of 13 on the ground and 2.5 in the air:

```rust
let right = Quat::from_rotation_y(self.yaw) * Vec3::X;
let target = (self.forward() * wish.y + right * wish.x) * speed;
let grip = if self.grounded { 13.0 } else { 2.5 };
let k = (grip * dt).min(1.0);
self.velocity.x += (target.x - self.velocity.x) * k;
self.velocity.z += (target.z - self.velocity.z) * k;

if intent.jump && self.grounded && !low {
    self.velocity.y = 6.4;
    self.grounded = false;
}
self.velocity.y -= 18.0 * dt;
```

The low air grip is what makes a jump feel committed: you can nudge your landing, but you cannot turn around mid-flight. Gravity is 18 metres per second squared, stronger than on Earth. Jumping needs solid ground, and there is no coyote time.

## How do I slide along walls without getting stuck?

The level is made of three shapes: turned boxes, upright cylinders and ramps. A grid of 8 metre cells means a step only tests what is nearby. `walk` moves the body in slices no longer than half its radius, so a sprint cannot tunnel through a thin wall:

```rust
let steps = (delta.length() / (radius * 0.5)).ceil().max(1.0) as u32;
for _ in 0..steps {
    p += delta / steps as f32;
    for _ in 0..3 {
        let mut moved = false;
        for s in self.near(p, radius + 0.2).filter(|s| s.walked) {
            let Some(wall) = s.in_the_way(feet.y + STEP, feet.y + tall) else {
                continue;
            };
            if let Some(push) = wall.push_out(p, radius) {
                p += push;
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
}
```

`push_out` returns the shortest vector that stops the player's circle overlapping a footprint. Pushing straight out removes only the part of the movement that goes into the wall, so the rest remains and you slide. Up to three passes settle corners where two solids push at once.

This is collision in the flat plane, with height handled separately. It is far simpler than sweeping a capsule against triangles, and it suits a world whose walls are boxes and whose trunks are [cylinders](https://en.wikipedia.org/wiki/Cylinder).

![A view up the stepped temple of the jungle_shooter example, with stairs the character controller climbs on a hidden ramp](/img/blog/2026-12-29-character-controller-2.webp)

## Why do stairs need a hidden ramp?

`STEP` is 0.55 metres: anything lower than that above your feet does not block you, and `floor` returns it as something to stand on. A test in the file checks that a ledge at exactly that height is walkable and one a centimetre higher is not.

That alone would climb a staircase, but in a series of small jumps of the camera. So each stair has two layers in [`ruins.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/ruins.rs). The visible steps are boxes marked `unwalked()`, which bodies pass by while shots still hit them. The last one stays solid. Over them lies a `Ramp`, which only feet know about.

Climbing is also slowed. The controller keeps a smoothed rise over run and divides the speed by the length of that slope, so you go up a stair at walking pace instead of flying up it. A test drives the player up the temple stair and demands that every picture at 144 Hz sits a little higher than the last.

Going down needs the opposite help. If you were grounded, are not moving upward and the floor is less than 0.45 metres below, the feet snap to it. Without that snap a player running downhill would leave the ground on every step.

## How do I keep the camera smooth on a fixed time step?

The simulation runs on the [fixed update](https://gafferongames.com/post/fix_your_timestep/), while frames are drawn whenever the display asks. The player keeps the previous and current position, and `camera` blends between them by the frame's `alpha`. The same idea drives the machines in the [enemy AI post](/blog/enemy-ai-in-space3d/) and is what makes [deterministic tests](/blog/deterministic-simulation-and-golden-screenshot-tests/) possible.

Input is gathered every frame into an `Intent` in [`session.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/session.rs). A tap on jump is kept until a fixed step has seen it, so a short press is not lost between two ticks.

The camera adds the feel. It bobs with the walk cycle, leans when you strafe, dips after a landing faster than 5 metres per second and takes up a ledge gradually instead of snapping. All of it is drawn on top of the position and none of it moves the body.

![A tall overgrown tower in the jungle_shooter example, one of the structures whose outside stairs the player can climb](/img/blog/2026-12-29-character-controller-3.webp)

## What else does the collision world answer?

The same solids serve the rifle and the enemies. `cast` walks the grid cells along a ray, tests the shapes there and then marches the [terrain height function](/blog/procedural-terrain-in-space3d/), returning the point, normal and surface. The surface decides the dust or splash. `sees` is a cast between two points, the basic form of [ray casting](https://en.wikipedia.org/wiki/Ray_casting) for line of sight.

The [world library](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle-world/src/lib.rs) depends only on [`glam`](https://docs.rs/glam/latest/glam/), as its [manifest](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle-world/Cargo.toml) shows. That is why its tests need no window and no GPU:

```bash
cargo test -p jungle-world -p jungle_shooter
```

Run the game itself, or save one frame headless:

```bash
cargo run -p jungle_shooter --release
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=900 cargo run -p jungle_shooter --release
```

The pictures here come from the example's own [capture code](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/src/shots.rs). The top one is the player's view with a stand-in player at the controls, and the other two use fixed viewpoints:

```bash
SPACE3D_HEADLESS=1920x1080 JUNGLE_AUTOPLAY=1 JUNGLE_PLAY_SHOTS=3 JUNGLE_SHOT_DIR=out cargo run -p jungle_shooter --release
SPACE3D_HEADLESS=1920x1080 JUNGLE_SHOTS=temple,tower JUNGLE_SHOT_DIR=out cargo run -p jungle_shooter --release
```

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine in motion, and you can [walk the jungle in your browser](/play/jungle_shooter/) with a mouse and keyboard. The game built on the engine has its own [SpaceCorps blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### Should a character controller use a physics engine?

It depends on what the player must push. This example needs walking, climbing and shooting against a static level, so a kinematic controller with three shapes is enough and behaves the same every time.

### How do I stop the player sticking to walls?

Correct the position after moving, along the shortest way out, and keep the velocity along the wall. Do not stop the whole movement on contact.

### How do I handle crouching under a low ceiling?

Ask for the underside above the head before standing. Here the player stays low while the room is less than the standing height, even after the key is released.

## Try it

The code is on [GitHub](https://github.com/SpaceCorps/Space3d), with the controls listed in the [example README](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/jungle_shooter/README.md). Start a project with the [getting started guide](/docs/getting-started/) and read the [testing guide](/docs/testing/) for headless runs. The [overview of the whole shooter](/blog/procedural-jungle-shooter-rust-engine-overgrowth/) shows where these legs walk. Change `STEP` to 0.2 and try the stairs.
