---
title: Physics Engine in Rust: Rapier Rigid Bodies Demo
description: Rigid-body physics in Rust with Space3d and rapier: a box pyramid, ramps and raining bodies stepped on a fixed tick, with raycast clicks and a 1,500-body cap.
date: 2026-12-05
slug: physics-engine-rust-rapier-playground
tags: [daily, physics, examples]
image: /img/blog/2026-12-05-physics-playground.webp
image_width: 1920
image_height: 1080
alt: Colorful cubes and spheres of different sizes rain onto a grey table with two ramps and a stack of orange and yellow boxes shaped like a pyramid in the Space3d physics_playground example
---

If you need a physics engine in Rust that stays deterministic, the `physics_playground` example shows how Space3d wires up rapier. The picture above is frame 600 of the example run with `--rain`, rendered headless by the engine: the simulation holds 152 rigid bodies, and the colored cubes and spheres are tumbling onto a grey table, two ramps and a five-layer pyramid of boxes.

This post walks through the setup code, the rules that make the simulation reproducible, the click-to-drop raycast and the controls, and then shows how to capture the same frames.

## How do you add rigid-body physics in Rust?

Add the physics feature (it is part of `DefaultPlugins`), then give an entity a `Transform`, a `RigidBody` and a `Collider`. The example builds its table and ramps as `RigidBody::Fixed` bodies, and the transform scale is baked into the collider:

```rust
for (pos, size, rot) in statics {
    ctx.world.spawn((
        Transform::from_xyz(pos.x, pos.y, pos.z)
            .with_rotation(rot)
            .with_scale(size),
        Mesh3d(cube),
        slab.clone(),
        RigidBody::Fixed,
        Collider::cuboid(Vec3::ONE),
    ));
}
```

The three static pieces are a 24 by 1 by 24 slab and two tilted ramps. The play pieces are `RigidBody::Dynamic`. The whole example is one file: [`src/examples/physics_playground/src/main.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/physics_playground/src/main.rs). The physics crate is built on [rapier](https://rapier.rs), and the crate docs describe the model: bodies, colliders and raycasts stepped on the fixed tick.

## What does the starting scene contain?

A pyramid of 55 boxes (five layers of 5 by 5, 4 by 4, down to 1) and one ball that is meant to knock it over:

```rust
ctx.world.spawn((
    Transform::from_xyz(-6.0, 8.0, 0.0),
    Mesh3d(ball),
    Material::srgb(0.2, 0.6, 0.95).with_metallic_roughness(0.8, 0.2),
    RigidBody::Dynamic,
    Collider::ball(0.5),
    Restitution(0.4),
));
```

`Restitution` sets the bounce. The camera orbits a point just above the table: its position comes from an angle and a distance, and the wheel zooms between 8 and 60 units.

![Physics engine in Rust: the Space3d physics_playground at rest, a pyramid of orange and yellow boxes and a blue ball between two ramps on a grey table](/img/blog/2026-12-05-physics-playground-2.webp)

The picture above is the scene at frame 240 without rain: the pyramid stands and the blue ball has come to rest beside it.

## Why is the simulation deterministic?

Because physics only advances on the fixed tick. The physics crate's docs list what each `Stage::FixedUpdate` tick does: it removes bodies of despawned entities, creates bodies for new ones, steps rapier by exactly `Time::fixed_delta`, writes dynamic poses back into `Transform` and emits `CollisionEvent`s. The result depends on the number of ticks, never on the frame-time pattern.

The example adds the rest of its determinism itself. Randomness comes from a tiny generator with a fixed seed, so a rain of bodies is the same every run:

```rust
/// xorshift64*: deterministic, dependency-free.
fn rand(&mut self) -> f32 {
    self.rng ^= self.rng >> 12;
    self.rng ^= self.rng << 25;
    self.rng ^= self.rng >> 27;
    (self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40) as f32 / (1u64 << 24) as f32
}
```

That is why the picture in this post can be regenerated from the same tick and why the engine's tests can compare worlds tick by tick: see [deterministic simulation and golden screenshot tests](/blog/deterministic-simulation-and-golden-screenshot-tests/) and the [testing guide](/docs/testing/), which describes `assert_deterministic`.

## How does the rain work?

A fixed-tick system drops one body every 6th tick, which is 10 per second at 60 Hz, at a random spot 14 units up:

```rust
fn rain_system(ctx: &mut SystemCtx) {
    let tick = ctx.time().tick;
    let pg = ctx.resources.expect_mut::<Playground>();
    if pg.rain && tick.is_multiple_of(6) {
        let pos = Vec3::new(pg.rand() * 18.0 - 9.0, 14.0, pg.rand() * 18.0 - 9.0);
        drop_body(ctx, pos);
    }
}
```

`drop_body` picks a cube or a ball at random, a random color and a scale between 0.6 and 1.4, and spawns it with `RigidBody::Dynamic` and the matching `Collider::cuboid` or `Collider::ball`, plus a `Restitution` of 0.5 for the balls. A culling system keeps the count bounded: bodies that fall below y = -30 are despawned, and above `MAX_BODIES` (1,500) the oldest go first.

![Physics playground at frame 900 with rain: hundreds of colored cubes and spheres piled around the orange pyramid and falling from above](/img/blog/2026-12-05-physics-playground-3.webp)

The picture above is a later frame (900) of the rain run: the pile has grown around the pyramid and new bodies are still falling. The window title of a live run, and the console in headless mode, report body and contact counts (bodies include the pyramid and the table): the headless log printed `frame 600: 152 bodies, 1275 contacts`.

## How does a click find the surface to drop on?

A left click casts a physics ray from the camera through the cursor and drops a body 8 units above the hit point. The example unprojects the cursor into a world ray, then calls the physics world:

```rust
let target = ctx
    .resources
    .expect::<Physics>()
    .raycast(origin, dir, 500.0)
    .map_or(origin + dir * 20.0, |hit| hit.point);
drop_body(ctx, target + Vec3::Y * 8.0);
```

If the ray hits nothing, the body is dropped 20 units along the ray. `raycast(origin, dir, max_distance)` returns a hit with a `point`. Background on the technique: [ray casting on Wikipedia](https://en.wikipedia.org/wiki/Ray_casting).

## How do you run it and capture a frame?

```text
cargo run -p physics_playground --release
cargo run -p physics_playground --release -- --rain
```

The controls: left click drops a body, `Space` drops one at a random spot, `R` toggles rain, `A`/`D` or the arrow keys orbit the camera, the wheel zooms, `Backspace` clears and `Esc` quits. For a picture with no window, the screenshot plugin works the same as in every other example:

```text
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=physics.png SPACE3D_SCREENSHOT_AT_FRAME=600 \
  cargo run -p physics_playground --release --features space3d/test -- --rain
```

## Watch it

[Rapier: First Steps in Distributed Physics Simulation](https://www.youtube.com/watch?v=F5QkDWFgVKk) is a talk by rapier's author, Sébastien Crozet, at GOSIM, and the [Rapier physics engine showcase](https://www.youtube.com/watch?v=GwlZ5EPu8l0) shows rapier driving a Bevy scene. The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows this engine, and the [SpaceCorps blog](https://play.spacecorps.tech/blog/) follows the game made with it.

## Questions developers ask

### Which physics library does Space3d use?

[Rapier](https://rapier.rs), through `space3d-physics`, which re-exports `rapier3d` so you can reach the underlying API. The overview of the library is on [Wikipedia's physics engine page](https://en.wikipedia.org/wiki/Physics_engine) and the [rigid body dynamics](https://en.wikipedia.org/wiki/Rigid_body_dynamics) it simulates.

### Does physics depend on the frame rate?

No. The fixed tick steps rapier by exactly `Time::fixed_delta`, so 60 fps and 144 fps give the same bodies after the same number of ticks. A project template with a rolling ball and crates is described in the [getting started guide](/docs/getting-started/).

### Can I turn physics off?

Yes: `DefaultPlugins` has `.without_physics()`, and the [graphics showcase](/blog/graphics-showcase-300-ships-100k-particles-rust/) uses it because a battle scene with no rigid bodies does not need the world.

## Try it

Space3d is open source. Read [`src/examples/physics_playground`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/physics_playground/src/main.rs), start with the [getting started guide](/docs/getting-started/), see how the same scene looks with materials in the [PBR post](/blog/pbr-materials-shadows-rust-game-engine/), and open an issue on [GitHub](https://github.com/SpaceCorps/Space3d) if a body misbehaves.
